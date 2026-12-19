use std::sync::{Arc, Mutex};

use vidcut_base::error::{Error, ErrorCode, Result};
use vidcut_base::lru::ByBytes;
use vidcut_commands::steps::{Branch, Mark, Node, Step, Steps, Tree};
use vidcut_commands::{
    Answer, Changes, Client, ClientKind, Envelope, ExportCommand, ProjectCommand, Request,
    Response, SoundCommand, SubtitlesCommand, TimelineCommand, TrackNames,
};
use vidcut_project::change::Change;
use vidcut_project::model::{PowerGradesDelta, Project};
use vidcut_project::shared::Shared;

use crate::ops::{self};
use crate::validate;

use super::delta::Delta;
use super::diff::{changed, climb_with_pg, label_of, shift};
use super::edit::{Pass, run};
use super::query::query;
use super::resolve::{drop_unused_removed, need_timeline, uses_powergrades};
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryMeta {
    pub undo: usize,
    pub redo: usize,
    pub steps: usize,
    pub next: u64,
    pub generation: u64,
    pub external_dirty: bool,
}

pub type EntryCache = Mutex<ByBytes<(u64, i64), Shared<Entry>>>;

pub type Added = (i64, Shared<Entry>, usize);

pub trait HistoryStore: Send + Sync {
    fn close(&self);
    fn top(&self, n: usize, m: usize, cache: Option<&EntryCache>) -> Result<(Entries, Entries)>;
    fn between(
        &self,
        lo: usize,
        hi: usize,
        cache: Option<&EntryCache>,
    ) -> Result<Vec<Shared<Entry>>>;
    fn steps(&self) -> Result<Steps>;
    fn chain(&self, id: u64, unsaved: &[Moved]) -> Result<Option<Chain>>;
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    #[serde(flatten)]
    pub step: Shared<Step>,
    pub change: Delta,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub powergrades: Option<Box<PowerGradesDelta>>,
}

fn powergrades_moved(
    deltas: &[(PowerGradesDelta, bool)],
    apply_pg: impl FnOnce(&[(PowerGradesDelta, bool)]) -> Result<()>,
) -> Result<()> {
    match deltas.is_empty() {
        true => Ok(()),
        false => apply_pg(deltas),
    }
}

impl Entry {
    #[doc(hidden)]
    pub fn new(label: impl Into<String>, change: Change) -> Self {
        Self {
            step: Step::labeled(label).into(),
            change: change.into(),
            powergrades: None,
        }
    }
}

impl vidcut_commands::steps::Node for Entry {
    fn id(&self) -> Option<u64> {
        self.step.id
    }

    fn placed(&self) -> Option<u64> {
        self.step.placed()
    }
}

pub type Entries = Vec<Shared<Entry>>;

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct History {
    pub undo: Vec<Shared<Entry>>,
    pub redo: Vec<Shared<Entry>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<Branch<Shared<Entry>>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
}

impl History {
    pub fn of(mut tree: Tree<Shared<Entry>>) -> Self {
        let mut redo = tree.line.split_off(tree.done.min(tree.line.len()));
        redo.reverse();
        Self {
            undo: tree.line,
            redo,
            branches: tree.branches,
            marks: tree.marks,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Labels {
    pub undo: Vec<String>,
    pub redo: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Moved {
    Step(Shared<Entry>),
    Undo(u32),
    Redo(u32),
    Mark(Mark),
    Unmark(u64),
}

impl Moved {
    pub fn follow<T: Node>(&self, tree: &mut Tree<T>, of: impl Fn(&Shared<Entry>) -> T) {
        match self {
            Self::Step(e) => tree.place(of(e)),
            Self::Undo(n) => tree.back(*n as usize),
            Self::Redo(n) => tree.forward(*n as usize),
            Self::Mark(m) => tree.mark(m.clone()),
            Self::Unmark(id) => tree.unmark(*id),
        }
    }
}

pub const HISTORY_CAP: usize = 1 << 17;
pub const HISTORY_ENTRIES_BYTES: usize = 32 << 20;

pub const EXTERNAL: &str = "Changed outside vidcut";

pub(super) fn over(len: usize) -> usize {
    if len > HISTORY_CAP {
        len - (HISTORY_CAP - HISTORY_CAP / 10)
    } else {
        0
    }
}

pub struct Editor {
    project: Project,
    history: History,
    moved: Vec<Moved>,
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
    pub fn new(project: Project, mut history: History) -> Self {
        history.undo.drain(..over(history.undo.len()));
        let steps = history.undo.iter().chain(&history.redo);
        let last = steps.filter_map(|e| e.step.id).max().unwrap_or(0);
        Self {
            project,
            history,
            moved: Vec::new(),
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

    pub fn on_db(project: Project, db: Arc<dyn HistoryStore>, meta: &HistoryMeta) -> Self {
        Self {
            db: Some(db),
            base_counts: (meta.undo, meta.redo),
            db_generation: meta.generation,
            next_step: meta.next,
            ..Self::new(project, History::default())
        }
    }

    pub fn close_db(&self) {
        if let Some(db) = &self.db {
            db.close();
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn db_generation(&self) -> u64 {
        self.db_generation
    }

    pub fn moved(&self) -> &[Moved] {
        &self.moved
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
                Moved::Mark(_) | Moved::Unmark(_) => {}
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
                Moved::Step(_) | Moved::Mark(_) | Moved::Unmark(_) => {}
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
        self.project_between(self.project.clone(), u, step)
    }

    pub fn project_between(&self, start: Project, from: usize, to: usize) -> Result<Project> {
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
                e.change.step(&mut project, false).map_err(fits)?;
            }
        } else {
            for e in &entries {
                e.change.step(&mut project, true).map_err(fits)?;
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
        let mut remove_files = Vec::new();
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
            remove_files: &mut remove_files,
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
                    remove_files,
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
        let mut working = self.project.clone();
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
        ops::shared::after_edit(&self.project, &mut working);
        if masked(&working, sheet_id) {
            masks_refreshed(&mut working, sheet_id);
        }
        ops::grade_versions::linked(&self.project, &mut working);
        ops::clip_filter::after_edit(&self.project, &mut working, now_ms);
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
        let result_json = result.to_public_json(&track_names);
        let moved = playhead.filter(|_| settings.follows_edits).zip(moved_to(
            &request,
            &result_json,
            &working,
            sheet_id,
        ));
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
        let pre_diff = vidcut_commands::project_diff::compare_on(&self.project, sheet_id, &working);
        let dropped = match !pre_diff.ground_changed {
            true => {
                vidcut_project::transitions::prune_touched(&mut working, sheet_id, &self.project)
            }
            false => vidcut_project::transitions::prune(&mut working, sheet_id),
        };
        debug_assert!(
            vidcut_project::transitions::prune(&mut working.clone(), sheet_id) == 0
                || vidcut_project::transitions::prune(
                    &mut self.project.clone(),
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
        let pg_pending = (use_pg && !dry_run)
            .then(|| PowerGradesDelta::between(&pg_before, &working_pg))
            .flatten();
        let p_diff = vidcut_commands::project_diff::compare_on(&self.project, sheet_id, &working);
        validate::check_after_edit(
            &self.project,
            &working,
            sheet_id,
            &p_diff,
            &request.method(),
        )?;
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
                    remove_files: Vec::new(),
                    save_voices: Vec::new(),
                },
                diff: p_diff,
                change: None,
                dry_run: true,
                no_op: true,
            })));
        }
        let same = p_diff.is_empty;
        debug_assert_eq!(
            same,
            changed(&mut self.project.clone(), &mut working.clone()).is_none()
        );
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
                    remove_files,
                    save_voices,
                },
                diff: p_diff,
                change: None,
                dry_run: false,
                no_op: true,
            })));
        }
        let (clips, spans) = p_diff.places.clone();
        let change = Delta::between(&self.project, &working);
        let next_project = Project {
            rev: self.project.rev + 1,
            edited: Some(now_ms),
            ..working
        };
        let step = Step {
            time: Some(now_ms),
            opened: self.opened,
            clips,
            spans,
            ..step
        };
        let response = Response {
            rev: next_project.rev,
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
            project: next_project,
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
                remove_files,
                save_voices,
            },
            diff: p_diff,
            change: Some(change),
            dry_run: false,
            no_op: false,
        })))
    }

    pub fn commit(&mut self, output: EditOutput) -> Result<Response> {
        self.commit_with(output, |_| Ok(()))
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
        after_pg(output.effects.pg.as_ref())?;
        let powergrades = output.effects.pg.map(Box::new);
        self.project = output.project;
        self.push(Entry {
            step: step.into(),
            change,
            powergrades,
        });
        Ok(output.response)
    }

    pub fn prepare_step(
        &self,
        envelope: &Envelope,
        settings: &EditSettings,
        known: &KnownValues,
        playhead: Option<i64>,
        now_ms: u64,
    ) -> Result<std::result::Result<(), Need>> {
        let mut envelope = envelope.clone();
        envelope.request.check_and_normalize()?;
        envelope.check_rev(self.project.rev)?;
        let Envelope {
            request, dry_run, ..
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
        let mut remove_files = Vec::new();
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
            remove_files: &mut remove_files,
            save_voices: &mut save_voices,
            now_ms,
            step: 0,
        };
        if !request.is_mutation() {
            let labels = Labels::default();
            return match query(&self.project, &labels, &request, &mut calc, playhead, true) {
                Ok(_) => Ok(Ok(())),
                Err(Missing::Need(need)) => Ok(Err(*need)),
                Err(Missing::Err(e)) => Err(e),
            };
        }
        let pass = match dry_run {
            true => Pass::DryRun,
            false => Pass::Prepare,
        };
        let mut pg = if uses_powergrades(&request) {
            match calc.powergrades() {
                Ok(Ok(pg)) => pg,
                Ok(Err(e)) => return Err(e),
                Err(Missing::Need(need)) => return Ok(Err(*need)),
                Err(Missing::Err(e)) => return Err(e),
            }
        } else {
            vidcut_project::model::PowerGrades::default()
        };
        let mut copy = self.project.clone();
        match run(
            &mut copy, &mut pg, &request, &mut calc, playhead, pass, None,
        ) {
            Ok(_) => Ok(Ok(())),
            Err(Missing::Need(need)) => Ok(Err(*need)),
            Err(Missing::Err(e)) => Err(e),
        }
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
            self.go(moved);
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
            std::cmp::Ordering::Equal => (self.project.clone(), None, Vec::new()),
        };
        let mut moved: Vec<Moved> = back.into_iter().collect();
        let at = climb_with_pg(
            &chain,
            &mut project,
            usize::MAX,
            &mut moved,
            Some(&mut pg_ops),
        )?;
        let labels: Vec<&str> = chain
            .iter()
            .flat_map(|(_, entries)| entries.iter().map(|e| e.step.label.as_str()))
            .collect();
        let changes = vidcut_commands::project_diff::compare_on(
            &self.project,
            &project.open_sheet(),
            &project,
        )
        .changes;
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
        project.rev = self.project.rev + 1;
        project.edited = Some(now_ms);
        self.project = project;
        for mut m in moved {
            if let Moved::Step(e) = &mut m {
                e.step.restored = Some(now_ms);
            }
            self.go(m);
        }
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

    pub fn record_external(&mut self, project: Project, now_ms: u64) {
        let sheet_id = &project.open_sheet();
        let mut project = project;
        let (clips, spans) =
            vidcut_commands::project_diff::compare_on(&self.project, sheet_id, &project).places;
        let kind = Some("file".to_string());
        let change = changed(&mut self.project, &mut project)
            .unwrap_or_else(|| Change::Fields(Default::default()));
        project.rev = project.rev.max(self.project.rev + 1);
        if project.edited == self.project.edited {
            project.edited = Some(now_ms);
        }
        self.project = project;
        self.push(Entry {
            step: Step {
                label: EXTERNAL.into(),
                kind,
                by: Some(Client::new(ClientKind::File, None)),
                time: Some(now_ms),
                opened: self.opened,
                clips,
                spans,
                ..Step::default()
            }
            .into(),
            change: change.into(),
            powergrades: None,
        });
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
        let mut project = self.project.clone();
        #[cfg(debug_assertions)]
        let mut json = super::diff::to_json(&self.project);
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
        for _ in 0..steps {
            let (from, to) = if undo {
                (&mut history.undo, &mut history.redo)
            } else {
                (&mut history.redo, &mut history.undo)
            };
            let entry = from.pop().expect("checked");
            entry.change.step(&mut project, !undo).map_err(fits)?;
            #[cfg(debug_assertions)]
            entry.change.json().apply(&mut json, !undo).map_err(fits)?;
            if let Some(pg) = &entry.powergrades {
                pg_ops.push(((**pg).clone(), !undo));
            }
            moved.push(entry.step.clone());
            to.push(entry);
        }
        #[cfg(debug_assertions)]
        assert!(
            serde_json::from_value::<Project>(json).is_ok_and(|q| q == project),
            "the undo step makes another project as JSON"
        );
        Ok((project, history, moved, pg_ops))
    }

    fn recorded(&mut self, request: &Request, dry_run: bool) -> Result<Response> {
        let mut working = self.project.clone();
        let sheet_id = &working.open_sheet();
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
        let changes =
            vidcut_commands::project_diff::compare_on(&self.project, sheet_id, &working).changes;
        if !dry_run {
            working.rev = self.project.rev + 1;
            self.project = working;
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
        let changes = vidcut_commands::project_diff::compare_on(
            &self.project,
            &project.open_sheet(),
            &project,
        )
        .changes;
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
        project.rev = self.project.rev + 1;
        project.edited = Some(now_ms);
        self.project = project;
        if self.db.is_none() {
            self.history = history;
        }
        self.go(if undo {
            Moved::Undo(steps)
        } else {
            Moved::Redo(steps)
        });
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
