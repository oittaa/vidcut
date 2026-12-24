use std::sync::{Arc, Mutex};

use vidcut_base::error::{Error, ErrorCode, Result};
use vidcut_base::lru::ByBytes;
use vidcut_commands::history::WriteSlice;
use vidcut_commands::project_diff::{ProjectDiff, ground_changed};
use vidcut_commands::steps::{Mark, Step, Steps};
use vidcut_commands::{
    Answer, Changes, ColorCommand, Envelope, ExportCommand, GradeSet, ProjectCommand, Request,
    Response, SoundCommand, SubtitlesCommand, TimelineCommand, TrackNames,
};
use vidcut_project::edited::EditedClips;
use vidcut_project::model::{PowerGradesDelta, Project};
use vidcut_project::shared::Shared;

use crate::ops::{self};
use crate::validate;

use super::diff::label_of;
use super::edit::{Pass, run};
#[cfg(debug_assertions)]
use super::masks::unnamed;
use super::query::query;
use super::resolve::{drop_unused_removed, need_timeline, uses_powergrades};
use super::*;

fn powergrades_moved(
    deltas: &[(PowerGradesDelta, bool)],
    apply_pg: impl FnOnce(&[(PowerGradesDelta, bool)]) -> Result<()>,
) -> Result<()> {
    match deltas.is_empty() {
        true => Ok(()),
        false => apply_pg(deltas),
    }
}

pub struct Editor {
    project: Arc<Project>,
    history: History,
    moved: Vec<Moved>,
    pending_writes: Vec<WriteSlice>,
    db: Option<Arc<dyn HistoryStore>>,
    base_counts: (usize, usize),
    db_generation: u64,
    next_step: u64,
    steps: Option<Arc<Steps>>,
    entry_cache: EntryCache,
    opened: Option<u64>,
}

pub(super) type PgDeltaOp = (vidcut_project::model::PowerGradesDelta, bool);
pub(super) type Stepped = (Project, History, Vec<Shared<Step>>, Vec<PgDeltaOp>);

impl Editor {
    pub fn new(project: impl Into<Arc<Project>>, mut history: History) -> Self {
        history.undo.drain(..over(history.undo.len()));
        let steps = history.undo.iter().chain(&history.redo);
        let last = steps.filter_map(|e| e.step.id).max().unwrap_or(0);
        Self {
            project: finished(project.into()),
            history,
            moved: Vec::new(),
            pending_writes: Vec::new(),
            db: None,
            base_counts: (0, 0),
            db_generation: 0,
            next_step: last + 1,
            steps: None,
            entry_cache: Mutex::new(ByBytes::new()),
            opened: None,
        }
    }

    pub fn opened_at(&mut self, ms: u64) {
        self.opened = Some(ms);
    }

    pub fn on_db(
        project: impl Into<Arc<Project>>,
        db: Arc<dyn HistoryStore>,
        meta: &HistoryMeta,
    ) -> Self {
        let loaded = project.into();
        let mut editor = Self {
            db: Some(db),
            base_counts: (meta.undo, meta.redo),
            db_generation: meta.generation,
            next_step: meta.next,
            ..Self::new(loaded.clone(), History::default())
        };
        if !Arc::ptr_eq(&loaded, &editor.project) {
            let now = &editor.project;
            let diff = vidcut_commands::project_diff::compare(&loaded, now);
            editor.record_write(diff, 0);
        }
        editor
    }

    pub fn close_db(&self) {
        if let Some(db) = &self.db {
            db.close();
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn shared_project(&self) -> &Arc<Project> {
        &self.project
    }

    pub fn take_writes(&mut self) -> Vec<WriteSlice> {
        std::mem::take(&mut self.pending_writes)
    }

    fn record_write(&mut self, diff: ProjectDiff, from_moved: usize) {
        if self.db.is_none() {
            return;
        }
        self.pending_writes.push(WriteSlice {
            project: self.project.clone(),
            diff: Some(diff),
            moves: self.moved[from_moved..].to_vec(),
            generation: self.db_generation,
        });
    }

    pub fn saved(&mut self, moves: usize, meta: &HistoryMeta, added: Vec<Added>) {
        self.moved.drain(..moves);
        self.base_counts = (meta.undo, meta.redo);
        self.db_generation = meta.generation;
        let mut cache = self.entry_cache.lock().unwrap_or_else(|e| e.into_inner());
        for (seq, entry, bytes) in added {
            cache.insert((meta.generation, seq), entry, bytes);
        }
        cache.fit(HISTORY_ENTRIES_BYTES);
    }

    fn go(&mut self, mut moved: Moved) {
        if let Moved::Step(e) = &mut moved
            && e.step.id.is_none()
        {
            e.step.id = Some(self.next_step);
            self.next_step += 1;
        }
        if let Some(steps) = &mut self.steps {
            moved.follow(Arc::make_mut(steps), |e| e.step.clone());
        }
        self.moved.push(moved);
    }

    pub fn history_counts(&self) -> (usize, usize) {
        let Some(_) = &self.db else {
            return (self.history.undo.len(), self.history.redo.len());
        };
        let (mut u, mut r) = self.base_counts;
        for m in &self.moved {
            match m {
                Moved::Step(_) => (u, r) = (u + 1, 0),
                Moved::Undo(n) => {
                    let n = (*n as usize).min(u);
                    (u, r) = (u - n, r + n);
                }
                Moved::Redo(n) => {
                    let n = (*n as usize).min(r);
                    (u, r) = (u + n, r - n);
                }
                Moved::Join(_) | Moved::Mark(_) | Moved::Unmark(_) => {}
            }
        }
        (u, r)
    }

    pub fn unsaved(&self) -> (u64, usize) {
        (self.project.rev, self.moved.len())
    }

    pub fn history_view(&self, n: usize) -> Result<(Entries, Entries)> {
        let newest = |v: &[Shared<Entry>]| v[v.len().saturating_sub(n)..].to_vec();
        let Some(db) = &self.db else {
            return Ok((newest(&self.history.undo), newest(&self.history.redo)));
        };
        let (mut back, mut forward) = (n, n);
        for m in &self.moved {
            match m {
                Moved::Undo(n) => back += *n as usize,
                Moved::Redo(n) => forward += *n as usize,
                Moved::Step(_) | Moved::Join(_) | Moved::Mark(_) | Moved::Unmark(_) => {}
            }
        }
        let (mut undo, mut redo) = db.top(back, forward, Some(&self.entry_cache))?;
        undo.reverse();
        redo.reverse();
        for m in &self.moved {
            match m {
                Moved::Step(e) => {
                    undo.push(e.clone());
                    redo.clear();
                }
                Moved::Join(e) => {
                    undo.pop();
                    undo.push(e.clone());
                }
                Moved::Undo(n) => shift(*n, &mut undo, &mut redo),
                Moved::Redo(n) => shift(*n, &mut redo, &mut undo),
                Moved::Mark(_) | Moved::Unmark(_) => {}
            }
        }
        Ok((newest(&undo), newest(&redo)))
    }

    pub fn known_steps(&self) -> Option<Arc<Steps>> {
        self.steps.clone()
    }

    pub fn history_steps(&mut self) -> Result<Arc<Steps>> {
        if let Some(steps) = self.known_steps() {
            return Ok(steps);
        }
        let Some(db) = &self.db else {
            let mut steps = Steps::default();
            for e in &self.history.undo {
                steps.place(e.step.clone());
            }
            let done = steps.done;
            for e in self.history.redo.iter().rev() {
                steps.place(e.step.clone());
            }
            steps.done = done;
            for m in &self.history.marks {
                steps.mark(m.clone());
            }
            return Ok(steps.into());
        };
        let mut steps = db.steps()?;
        for m in &self.moved {
            m.follow(&mut steps, |e| e.step.clone());
        }
        let steps = Arc::new(steps);
        self.steps = Some(steps.clone());
        Ok(steps)
    }

    pub fn project_at(&self, step: usize) -> Result<Project> {
        let (u, _) = self.history_counts();
        self.project_between((*self.project).clone(), u, step)
    }

    pub(crate) fn project_between(
        &self,
        start: Project,
        from: usize,
        to: usize,
    ) -> Result<Project> {
        let (u, r) = self.history_counts();
        if from.max(to) > u + r {
            return Err(Error::invalid(format!(
                "no step {}: the undo history has {}",
                from.max(to),
                u + r
            )));
        }
        let (lo, hi) = (from.min(to), from.max(to));
        if lo < u && hi > u {
            return Err(Error::internal(
                "a step on the other side of the current one",
            ));
        }
        let entries = self.entries_between(lo, hi, u)?;
        let fits = |e: String| Error::internal(format!("the undo history doesn't fit: {e}"));
        let mut project = start;
        if to < from {
            for e in entries.iter().rev() {
                e.change.apply(&mut project, false).map_err(fits)?;
            }
        } else {
            for e in &entries {
                e.change.apply(&mut project, true).map_err(fits)?;
            }
        }
        Ok(project)
    }

    fn entries_between(&self, lo: usize, hi: usize, u: usize) -> Result<Vec<Shared<Entry>>> {
        if lo == hi {
            return Ok(Vec::new());
        }
        if let Some(db) = &self.db
            && self.moved.is_empty()
        {
            return db.between(lo, hi, Some(&self.entry_cache));
        }
        if hi <= u {
            let (undo, _) = self.history_view(u - lo)?;
            return Ok(undo.into_iter().take(hi - lo).collect());
        }
        let (_, mut redo) = self.history_view(hi - u)?;
        redo.reverse();
        Ok(redo.into_iter().skip(lo - u).collect())
    }

    fn push(&mut self, entry: Entry) {
        self.go(Moved::Step(entry.into()));
        if self.db.is_none()
            && let Some(Moved::Step(entry)) = self.moved.last()
        {
            self.history.undo.push(entry.clone());
            self.history.redo.clear();
            let over = over(self.history.undo.len());
            self.history.undo.drain(..over);
        }
    }

    fn joined(
        &mut self,
        step: &Step,
        after: &Project,
        pg: Option<&PowerGradesDelta>,
    ) -> Result<Option<Entry>> {
        let Some(Request::Color(ColorCommand::GradeSet(now))) = step.request.as_ref().map(|c| &c.0)
        else {
            return Ok(None);
        };
        if !now.join || pg.is_some() || self.history_counts().1 > 0 {
            return Ok(None);
        }
        let Some(last) = self.history_view(1)?.0.pop() else {
            return Ok(None);
        };
        let Some(Request::Color(ColorCommand::GradeSet(first))) =
            last.step.request.as_ref().map(|c| &c.0)
        else {
            return Ok(None);
        };
        let fits = last.step.by == step.by
            && last.step.restored.is_none()
            && last.powergrades.is_none()
            && now.is_fixed()
            && (&first.target, first.node, &first.at) == (&now.target, now.node, &now.at)
            && now.change.gives_only(&first.change)
            && now.node_change.gives_only(&first.node_change);
        let named = match last.step.id {
            Some(id) => self.history_steps()?.named(id).is_some(),
            None => false,
        };
        if !fits || named {
            return Ok(None);
        }
        let mut before = (*self.project).clone();
        (last.change.apply(&mut before, false))
            .map_err(|e| Error::internal(format!("the undo history doesn't fit: {e}")))?;
        let diff = vidcut_commands::project_diff::compare(&before, after);
        let Some(change) = ProjectChange::from_diff(&before, after, &diff) else {
            return Ok(None);
        };
        let set = |g: &GradeSet| {
            Request::Color(ColorCommand::GradeSet(GradeSet {
                join: false,
                ..g.clone()
            }))
        };
        let both = Request::Project(ProjectCommand::Apply {
            commands: vec![set(first), set(now)],
            label: Some(step.label.clone()),
        });
        let (clips, spans) = diff.places;
        Ok(Some(Entry {
            step: Step {
                id: last.step.id,
                clips,
                spans,
                request: Some(vidcut_commands::steps::Call(both)),
                ..step.clone()
            }
            .into(),
            change,
            powergrades: None,
        }))
    }

    fn join(&mut self, entry: Entry) {
        let entry = Shared::new(entry);
        if self.db.is_none() {
            self.history.undo.pop();
            self.history.undo.push(entry.clone());
        }
        self.go(Moved::Join(entry));
    }

    pub fn apply(
        &mut self,
        envelope: Envelope,
        settings: &EditSettings,
        playhead: Option<i64>,
        now_ms: u64,
        apply_pg: impl FnOnce(&[(PowerGradesDelta, bool)]) -> Result<()>,
    ) -> Result<Response> {
        let known = KnownValues::default();
        match &envelope.request {
            Request::Project(ProjectCommand::HistoryUndo(p)) => {
                let mut e = envelope.clone();
                e.request.check_and_normalize()?;
                e.check_rev(self.project.rev)?;
                return super::project::history_undo(self, p.clone(), e.dry_run, now_ms, apply_pg);
            }
            Request::Project(ProjectCommand::HistoryRedo(p)) => {
                let mut e = envelope.clone();
                e.request.check_and_normalize()?;
                e.check_rev(self.project.rev)?;
                return super::project::history_redo(self, p.clone(), e.dry_run, now_ms, apply_pg);
            }
            Request::Project(ProjectCommand::HistoryGo { step }) => {
                let mut e = envelope.clone();
                e.request.check_and_normalize()?;
                e.check_rev(self.project.rev)?;
                return super::project::history_go(self, *step, e.dry_run, now_ms, apply_pg);
            }
            Request::Project(ProjectCommand::HistoryMark { step, name }) => {
                let mut e = envelope.clone();
                e.request.check_and_normalize()?;
                e.check_rev(self.project.rev)?;
                return super::project::history_mark(self, *step, name.clone(), e.dry_run, now_ms);
            }
            Request::Project(ProjectCommand::HistoryUnmark { step }) => {
                let mut e = envelope.clone();
                e.request.check_and_normalize()?;
                e.check_rev(self.project.rev)?;
                return super::project::history_unmark(self, *step, e.dry_run, now_ms);
            }
            Request::Project(ProjectCommand::HistoryRestore { branch }) => {
                let mut e = envelope.clone();
                e.request.check_and_normalize()?;
                e.check_rev(self.project.rev)?;
                return super::project::history_restore(self, *branch, e.dry_run, now_ms, apply_pg);
            }
            Request::Project(ProjectCommand::HistoryGet {
                from,
                limit,
                since,
                branch,
            }) => {
                let mut e = envelope.clone();
                e.request.check_and_normalize()?;
                e.check_rev(self.project.rev)?;
                return super::project::history_get(self, *from, *limit, *since, *branch);
            }
            Request::Export(ExportCommand::RenderEnded { .. }) => {
                let mut e = envelope.clone();
                e.request.check_and_normalize()?;
                e.check_rev(self.project.rev)?;
                return self.recorded(&e.request, e.dry_run);
            }
            _ => {}
        }
        match self.calculate(envelope, now_ms, settings, &known, playhead)? {
            EditOutcome::Done(out) => self.commit_with(*out, |pg| match pg {
                Some(delta) => apply_pg(&[(delta.clone(), true)]),
                None => Ok(()),
            }),
            EditOutcome::Need(need) => Err(Error::usage(need.conflict_message())),
        }
    }

    pub fn calculate(
        &self,
        mut envelope: Envelope,
        now_ms: u64,
        settings: &EditSettings,
        known: &KnownValues,
        playhead: Option<i64>,
    ) -> Result<EditOutcome> {
        envelope.request.check_and_normalize()?;
        envelope.check_rev(self.project.rev)?;
        let Envelope {
            request,
            dry_run,
            client,
            ..
        } = envelope;
        let mut used = Vec::new();
        let mut file_writes = Vec::new();
        let mut render_stills = Vec::new();
        let mut import_stills = Vec::new();
        let mut copy_stills = Vec::new();
        let mut export_stills = Vec::new();
        let mut write_sidecars = Vec::new();
        let mut remove_transcripts = Vec::new();
        let mut mask_puts = Vec::new();
        let mut remove_proxies = Vec::new();
        let mut save_voices = Vec::new();
        let mut calc = CalcCtx {
            settings,
            known,
            used: &mut used,
            file_writes: &mut file_writes,
            render_stills: &mut render_stills,
            import_stills: &mut import_stills,
            copy_stills: &mut copy_stills,
            export_stills: &mut export_stills,
            write_sidecars: &mut write_sidecars,
            remove_transcripts: &mut remove_transcripts,
            mask_puts: &mut mask_puts,
            remove_proxies: &mut remove_proxies,
            save_voices: &mut save_voices,
            now_ms,
            step: 0,
        };
        if matches!(request, Request::Project(ProjectCommand::HistoryGet { .. })) {
            return Err(Error::internal("history.get reads editor history"));
        }
        if !request.is_mutation() {
            let (result, track_names) = match query(
                &self.project,
                &Labels::default(),
                &request,
                &mut calc,
                playhead,
                dry_run,
            ) {
                Ok(v) => v,
                Err(Missing::Need(need)) => return Ok(EditOutcome::Need(*need)),
                Err(Missing::Err(e)) => return Err(e),
            };
            let response = Response {
                rev: self.project.rev,
                changes: Changes::default(),
                result,
                track_names,
                dry_run: dry_run
                    && matches!(
                        request,
                        Request::Subtitles(SubtitlesCommand::SubtitlesExport(_))
                            | Request::Timeline(
                                TimelineCommand::TimelineIndex(vidcut_commands::TimelineIndex {
                                    out: Some(_),
                                    ..
                                }) | TimelineCommand::MarkersExport(_)
                            )
                            | Request::Sound(SoundCommand::DynamicsPresetsSave { .. })
                    ),
                via: String::new(),
                warnings: Vec::new(),
                saved: None,
            };
            return Ok(EditOutcome::Done(Box::new(EditOutput {
                base_rev: self.project.rev,
                project: self.project.clone(),
                response,
                step: None,
                effects: EditEffects {
                    used_transcripts: used,
                    pg: None,
                    file_writes,
                    render_stills,
                    import_stills,
                    copy_stills,
                    export_stills,
                    write_sidecars,
                    remove_transcripts,
                    mask_puts,
                    remove_proxies,
                    save_voices,
                },
                diff: Default::default(),
                change: None,
                dry_run,
                no_op: true,
            })));
        }
        let use_pg = uses_powergrades(&request);
        let pg_before = if use_pg {
            match calc.powergrades() {
                Ok(Ok(pg)) => pg,
                Ok(Err(e)) => return Err(e),
                Err(Missing::Need(need)) => return Ok(EditOutcome::Need(*need)),
                Err(Missing::Err(e)) => return Err(e),
            }
        } else {
            vidcut_project::model::PowerGrades::default()
        };
        let mut working_pg = pg_before.clone();
        let mut working = (*self.project).clone();
        let mut parts = Vec::new();
        let (result, track_names) = match run(
            &mut working,
            &mut working_pg,
            &request,
            &mut calc,
            playhead,
            Pass::edit(dry_run),
            Some(&mut parts),
        ) {
            Ok(v) => v,
            Err(Missing::Need(need)) => return Ok(EditOutcome::Need(*need)),
            Err(Missing::Err(e)) => return Err(e),
        };
        let sheet_id = &working.open_sheet();
        ops::linked::end_lone(&mut working, sheet_id);
        let mut edited = EditedClips::since(&self.project);
        ops::shared::after_edit(&mut edited, &mut working);
        ops::grade_versions::linked(&mut edited, &mut working);
        let sheet_id = &need_timeline(&mut working, sheet_id)?;
        let label = match (&request, parts.as_slice()) {
            (Request::Project(ProjectCommand::Apply { label: None, .. }), [one]) => one.clone(),
            (Request::Project(ProjectCommand::Apply { label: None, .. }), [first, rest @ ..]) => {
                format!("{first} and {} more", rest.len())
            }
            _ => label_of(
                &request,
                &self.project,
                &self.project.open_sheet(),
                playhead,
            ),
        };
        let moved = playhead
            .filter(|_| settings.follows_edits)
            .zip(moved_to(&request, &result, &working, sheet_id));
        let step = Step {
            label,
            kind: Some(request.method()),
            by: client,
            request: Some(vidcut_commands::steps::Call(request.clone())),
            parts,
            playhead: moved.map(|(before, after)| [before, after]),
            ..Step::default()
        };
        let mut warnings = Vec::new();
        let dropped = match ground_changed(&self.project, sheet_id, &working) {
            true => vidcut_project::transitions::prune(&mut working, sheet_id),
            false => {
                vidcut_project::transitions::prune_touched(&mut working, sheet_id, &mut edited)
            }
        };
        debug_assert!(
            vidcut_project::transitions::prune(&mut working.clone(), sheet_id) == 0
                || vidcut_project::transitions::prune(
                    &mut (*self.project).clone(),
                    &self.project.open_sheet()
                ) > 0,
            "an edit left a transition that doesn't fit"
        );
        if dropped > 0 {
            warnings.push(vidcut_project::transitions::dropped(dropped));
        }
        ops::nested::ends_kept(
            &mut working,
            &vidcut_project::nesting::lengths(&self.project),
        );
        ops::layers::settle(&mut working, sheet_id);
        drop_unused_removed(&mut working);
        working.rev = self.project.rev + 1;
        working.edited = Some(now_ms);
        let mut working = finished(working.into());
        ops::clip_filter::after_edit(&mut edited, Arc::make_mut(&mut working), now_ms);
        let pg_pending = (use_pg && !dry_run)
            .then(|| PowerGradesDelta::between(&pg_before, &working_pg))
            .flatten();
        let edits = edited.now(&working);
        let mut p_diff = vidcut_commands::project_diff::compare_on(edits, sheet_id);
        p_diff.powergrades_changed = pg_pending.is_some();
        validate::check_after_edit(edits, sheet_id, &p_diff, &request.method())?;
        let changes = p_diff.changes.clone();
        if dry_run {
            let response = Response {
                rev: self.project.rev,
                changes,
                result,
                track_names,
                dry_run: true,
                via: String::new(),
                warnings,
                saved: None,
            };
            return Ok(EditOutcome::Done(Box::new(EditOutput {
                base_rev: self.project.rev,
                project: self.project.clone(),
                response,
                step: None,
                effects: EditEffects {
                    used_transcripts: used,
                    pg: None,
                    file_writes: Vec::new(),
                    render_stills: Vec::new(),
                    import_stills: Vec::new(),
                    copy_stills: Vec::new(),
                    export_stills: Vec::new(),
                    write_sidecars: Vec::new(),
                    remove_transcripts: Vec::new(),
                    mask_puts: Vec::new(),
                    remove_proxies: Vec::new(),
                    save_voices: Vec::new(),
                },
                diff: p_diff,
                change: None,
                dry_run: true,
                no_op: true,
            })));
        }
        let same = p_diff.is_empty;
        debug_assert_eq!(same, same_content(&self.project, &working));
        if same && pg_pending.is_none() {
            let response = Response {
                rev: self.project.rev,
                changes,
                result,
                track_names,
                ..Response::default()
            };
            return Ok(EditOutcome::Done(Box::new(EditOutput {
                base_rev: self.project.rev,
                project: self.project.clone(),
                response,
                step: None,
                effects: EditEffects {
                    used_transcripts: used,
                    pg: None,
                    file_writes,
                    render_stills,
                    import_stills,
                    copy_stills,
                    export_stills,
                    write_sidecars,
                    remove_transcripts,
                    mask_puts,
                    remove_proxies,
                    save_voices,
                },
                diff: p_diff,
                change: None,
                dry_run: false,
                no_op: true,
            })));
        }
        let (clips, spans) = p_diff.places.clone();
        let change = ProjectChange::from_diff(&self.project, &working, &p_diff).unwrap_or_default();
        let step = Step {
            time: Some(now_ms),
            opened: self.opened,
            clips,
            spans,
            ..step
        };
        let response = Response {
            rev: working.rev,
            changes,
            result,
            track_names,
            dry_run: false,
            via: String::new(),
            warnings,
            saved: None,
        };
        Ok(EditOutcome::Done(Box::new(EditOutput {
            base_rev: self.project.rev,
            project: working,
            response,
            step: Some(step),
            effects: EditEffects {
                used_transcripts: used,
                pg: pg_pending,
                file_writes,
                render_stills,
                import_stills,
                copy_stills,
                export_stills,
                write_sidecars,
                remove_transcripts,
                mask_puts,
                remove_proxies,
                save_voices,
            },
            diff: p_diff,
            change: Some(change),
            dry_run: false,
            no_op: false,
        })))
    }

    pub fn commit_with(
        &mut self,
        output: EditOutput,
        after_pg: impl FnOnce(Option<&PowerGradesDelta>) -> Result<()>,
    ) -> Result<Response> {
        if output.dry_run || output.no_op {
            return Ok(output.response);
        }
        let Some(step) = output.step else {
            return Ok(output.response);
        };
        let Some(change) = output.change else {
            return Ok(output.response);
        };
        if self.project.rev != output.base_rev {
            return Err(Error::conflict(
                "the project changed while computing the edit; run it again",
            ));
        }
        let joined = self.joined(&step, &output.project, output.effects.pg.as_ref())?;
        after_pg(output.effects.pg.as_ref())?;
        let powergrades = output.effects.pg.map(Box::new);
        let from_moved = self.moved.len();
        self.project = output.project;
        match joined {
            Some(entry) => self.join(entry),
            None => self.push(Entry {
                step: step.into(),
                change,
                powergrades,
            }),
        }
        self.record_write(output.diff, from_moved);
        Ok(output.response)
    }

    fn step_id(steps: &Steps, at: usize) -> Result<u64> {
        if at == 0 {
            return Ok(0);
        }
        let s = steps.line.get(at - 1).ok_or_else(|| {
            Error::invalid(format!(
                "no step {at}: the undo history has {}",
                steps.line.len()
            ))
        })?;
        s.id.ok_or_else(|| {
            Error::invalid(format!(
                "step {at} was made before steps could be named; name a later one"
            ))
        })
    }

    pub(super) fn mark(
        &mut self,
        step: Option<usize>,
        name: Option<String>,
        dry_run: bool,
        now_ms: u64,
    ) -> Result<Response> {
        let steps = self.history_steps()?;
        let at = step.unwrap_or(steps.done);
        let id = Self::step_id(&steps, at)?;
        let name = name.map(|n| n.trim().to_string());
        if name.as_deref() == Some("") {
            return Err(Error::usage("a version needs a name"));
        }
        let was = steps.named(id).map(String::from);
        if name.is_none() && was.is_none() {
            return Err(Error::invalid(format!("step {at} has no name")));
        }
        if !dry_run {
            let moved = match &name {
                Some(n) => Moved::Mark(Mark {
                    step: id,
                    name: n.clone(),
                    time: Some(now_ms),
                }),
                None => Moved::Unmark(id),
            };
            if self.db.is_none() {
                self.history.marks.retain(|m| m.step != id);
                if let Moved::Mark(m) = &moved {
                    self.history.marks.push(m.clone());
                }
            }
            let from_moved = self.moved.len();
            self.go(moved);
            self.record_write(ProjectDiff::default(), from_moved);
        }
        let answer = vidcut_commands::HistoryMarkAnswer {
            step: at,
            name: name.clone(),
            was,
        };
        let result = match name {
            Some(_) => vidcut_commands::ProjectAnswer::HistoryMark(answer),
            None => vidcut_commands::ProjectAnswer::HistoryUnmark(answer),
        };
        Ok(Response {
            rev: self.project.rev,
            result: Answer::Project(result),
            dry_run,
            ..Response::default()
        })
    }

    pub(super) fn restore(
        &mut self,
        id: u64,
        dry_run: bool,
        now_ms: u64,
        apply_pg: impl FnOnce(&[(PowerGradesDelta, bool)]) -> Result<()>,
    ) -> Result<Response> {
        if self.db.is_none() {
            return Err(Error::invalid(
                "this project's undo history isn't saved yet, so it keeps no versions",
            ));
        }
        let chain = self.chain(id).map_err(|e| match e.code {
            ErrorCode::NotFound => Error::not_found(format!(
                "no version {id} to restore: history.get lists them in branches"
            )),
            _ => e,
        })?;
        let after = chain[0].0;
        let (u, _) = self.history_counts();
        let (mut project, back, mut pg_ops) = match after.cmp(&u) {
            std::cmp::Ordering::Less => {
                let (p, _, _, pg) = self.stepped((u - after) as u32, true)?;
                (p, Some(Moved::Undo((u - after) as u32)), pg)
            }
            std::cmp::Ordering::Greater => {
                let (p, _, _, pg) = self.stepped((after - u) as u32, false)?;
                (p, Some(Moved::Redo((after - u) as u32)), pg)
            }
            std::cmp::Ordering::Equal => ((*self.project).clone(), None, Vec::new()),
        };
        let mut moved: Vec<Moved> = back.into_iter().collect();
        let at = climb_with_pg(
            &chain,
            &mut project,
            usize::MAX,
            &mut moved,
            Some(&mut pg_ops),
        )?;
        project.rev = self.project.rev + 1;
        project.edited = Some(now_ms);
        let project = finished(project.into());
        let labels: Vec<&str> = chain
            .iter()
            .flat_map(|(_, entries)| entries.iter().map(|e| e.step.label.as_str()))
            .collect();
        let mut diff = vidcut_commands::project_diff::compare(&self.project, &project);
        diff.powergrades_changed = !pg_ops.is_empty();
        let changes = diff.changes.clone();
        let result = Answer::Project(vidcut_commands::ProjectAnswer::HistoryRestore(
            vidcut_commands::HistoryRestoreAnswer {
                restored: labels.iter().map(|s| (*s).to_string()).collect(),
                at,
            },
        ));
        if dry_run {
            return Ok(Response {
                rev: self.project.rev,
                changes,
                result,
                track_names: TrackNames::default(),
                dry_run: true,
                via: String::new(),
                warnings: Vec::new(),
                saved: None,
            });
        }
        powergrades_moved(&pg_ops, apply_pg)?;
        let from_moved = self.moved.len();
        self.project = project;
        for mut m in moved {
            if let Moved::Step(e) = &mut m {
                e.step.restored = Some(now_ms);
            }
            self.go(m);
        }
        self.record_write(diff, from_moved);
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            ..Response::default()
        })
    }

    pub fn chain(&self, id: u64) -> Result<Chain> {
        let missing = || {
            Error::not_found(format!(
                "no version {id}: history.get lists them in branches"
            ))
        };
        let Some(db) = &self.db else {
            return Err(missing());
        };
        db.chain(id, &self.moved)?.ok_or_else(missing)
    }

    pub(super) fn go_to(
        &mut self,
        step: usize,
        dry_run: bool,
        now_ms: u64,
        apply_pg: impl FnOnce(&[(PowerGradesDelta, bool)]) -> Result<()>,
    ) -> Result<Response> {
        let (u, r) = self.history_counts();
        match step {
            s if s > u + r => Err(Error::invalid(format!(
                "no step {step}: the undo history has {}",
                u + r
            ))),
            s if s < u => self
                .step_history((u - s) as u32, true, dry_run, now_ms, apply_pg)
                .map(wrap_go),
            s if s > u => self
                .step_history((s - u) as u32, false, dry_run, now_ms, apply_pg)
                .map(wrap_go),
            _ => Ok(Response {
                rev: self.project.rev,
                result: Answer::Project(vidcut_commands::ProjectAnswer::HistoryGo(Box::new(
                    vidcut_commands::HistoryGoAnswer::At { at: u },
                ))),
                dry_run,
                ..Response::default()
            }),
        }
    }

    fn stepped(&self, steps: u32, undo: bool) -> Result<Stepped> {
        let (u, r) = self.history_counts();
        let available = if undo { u } else { r };
        if available < steps as usize || steps == 0 {
            return Err(Error::invalid(format!(
                "cannot {} {steps} step(s): {available} available",
                if undo { "undo" } else { "redo" }
            )));
        }
        let mut project = (*self.project).clone();
        let fits = |e: String| Error::internal(format!("the undo history doesn't fit: {e}"));
        let mut history = match self.db {
            None => self.history.clone(),
            Some(_) => {
                let (undo, redo) = self.history_view(steps as usize)?;
                History {
                    undo,
                    redo,
                    ..History::default()
                }
            }
        };
        let mut moved = Vec::new();
        let mut pg_ops = Vec::new();
        #[cfg(debug_assertions)]
        let mut applied = Vec::with_capacity(steps as usize);
        for _ in 0..steps {
            let (from, to) = if undo {
                (&mut history.undo, &mut history.redo)
            } else {
                (&mut history.redo, &mut history.undo)
            };
            let entry = from.pop().expect("checked");
            entry.change.apply(&mut project, !undo).map_err(fits)?;
            #[cfg(debug_assertions)]
            applied.push(entry.clone());
            if let Some(pg) = &entry.powergrades {
                pg_ops.push(((**pg).clone(), !undo));
            }
            moved.push(entry.step.clone());
            to.push(entry);
        }
        #[cfg(debug_assertions)]
        {
            let mut back = project.clone();
            let mut orig = (*self.project).clone();
            for entry in applied.iter().rev() {
                entry.change.apply(&mut back, undo).map_err(fits)?;
                entry
                    .change
                    .clear_recreated_render_state(&mut back, &mut orig);
            }
            unnamed(&mut back);
            unnamed(&mut orig);
            assert!(
                same_content(&back, &orig),
                "the undo step does not reverse cleanly"
            );
        }
        Ok((project, history, moved, pg_ops))
    }

    fn recorded(&mut self, request: &Request, dry_run: bool) -> Result<Response> {
        let mut working = (*self.project).clone();
        let Request::Export(ExportCommand::RenderEnded {
            job,
            status,
            rendered_clips,
        }) = request
        else {
            return Err(Error::internal("not a render.ended request"));
        };
        let result =
            super::export::render_ended(&mut working, *job, status.clone(), rendered_clips)?;
        working.rev = self.project.rev + 1;
        let working = finished(working.into());
        let diff = vidcut_commands::project_diff::compare(&self.project, &working);
        let changes = diff.changes.clone();
        if !dry_run {
            let from_moved = self.moved.len();
            self.project = working;
            self.record_write(diff, from_moved);
        }
        Ok(Response {
            rev: self.project.rev,
            changes,
            result: Answer::Export(result),
            track_names: TrackNames::default(),
            dry_run,
            via: String::new(),
            warnings: Vec::new(),
            saved: None,
        })
    }

    pub(super) fn step_history(
        &mut self,
        steps: u32,
        undo: bool,
        dry_run: bool,
        now_ms: u64,
        apply_pg: impl FnOnce(&[(PowerGradesDelta, bool)]) -> Result<()>,
    ) -> Result<Response> {
        let (mut project, history, moved, pg_ops) = self.stepped(steps, undo)?;
        project.rev = self.project.rev + 1;
        project.edited = Some(now_ms);
        let project = finished(project.into());
        let mut diff = vidcut_commands::project_diff::compare(&self.project, &project);
        diff.powergrades_changed = !pg_ops.is_empty();
        let changes = diff.changes.clone();
        let (u, _) = self.history_counts();
        let at = if undo {
            u - steps as usize
        } else {
            u + steps as usize
        };
        let labels: Vec<String> = moved.iter().map(|s| s.label.clone()).collect();
        let (clips, spans) = vidcut_commands::steps::union(&moved);
        let playhead = moved
            .iter()
            .rev()
            .find_map(|s| s.playhead)
            .map(|[before, after]| if undo { before } else { after });
        let mut track_names = TrackNames::default();
        vidcut_commands::steps::note_span_tracks(&project, &mut track_names, &spans);
        vidcut_commands::steps::note_span_tracks(&self.project, &mut track_names, &spans);
        let result = Answer::Project(if undo {
            vidcut_commands::ProjectAnswer::HistoryUndo(Box::new(
                vidcut_commands::HistoryUndoAnswer {
                    undone: labels,
                    at,
                    clips,
                    spans,
                    playhead,
                },
            ))
        } else {
            vidcut_commands::ProjectAnswer::HistoryRedo(Box::new(
                vidcut_commands::HistoryRedoAnswer {
                    redone: labels,
                    at,
                    clips,
                    spans,
                    playhead,
                },
            ))
        });
        if dry_run {
            return Ok(Response {
                rev: self.project.rev,
                changes,
                result,
                track_names,
                dry_run: true,
                via: String::new(),
                warnings: Vec::new(),
                saved: None,
            });
        }
        powergrades_moved(&pg_ops, apply_pg)?;
        let from_moved = self.moved.len();
        self.project = project;
        if self.db.is_none() {
            self.history = history;
        }
        self.go(if undo {
            Moved::Undo(steps)
        } else {
            Moved::Redo(steps)
        });
        self.record_write(diff, from_moved);
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            track_names,
            ..Response::default()
        })
    }
}

fn wrap_go(mut r: Response) -> Response {
    r.result = match r.result {
        Answer::Project(vidcut_commands::ProjectAnswer::HistoryUndo(a)) => {
            Answer::Project(vidcut_commands::ProjectAnswer::HistoryGo(Box::new(
                vidcut_commands::HistoryGoAnswer::Undone(*a),
            )))
        }
        Answer::Project(vidcut_commands::ProjectAnswer::HistoryRedo(a)) => {
            Answer::Project(vidcut_commands::ProjectAnswer::HistoryGo(Box::new(
                vidcut_commands::HistoryGoAnswer::Redone(*a),
            )))
        }
        other => other,
    };
    r
}
