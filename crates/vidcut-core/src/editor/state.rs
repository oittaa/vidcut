use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::history::{EntryCache, HistoryDb, SavedSteps, StepsCache, apply_step_events};
use vidcut_commands::steps::{Branch, Mark, Step, Steps, Tree};
use vidcut_commands::{
    Changes, Client, ClientKind, Envelope, ExportCommand, ProjectCommand, Request, Response,
    SoundCommand, SubtitlesCommand, TimelineCommand,
};
use vidcut_edit::ops::{self};
use vidcut_edit::validate;
use vidcut_project::change::Change;
use vidcut_project::error::{Error, ErrorCode, Result};
use vidcut_project::lru::{ByBytes, Lru};
use vidcut_project::model::{PowerGradesDelta, Project};
use vidcut_project::shared::Shared;
use vidcut_project::time::now_ms;

use super::diff::{
    OpenSheetTracks, changed, changed_with, climb_with_pg, diff, diff_with, label_of,
    label_of_call, shift, tracks_change_from_diff, undo_step, what,
};
use super::edit::{Pass, powergrades_for, run};
use super::env::HeldPowerGrades;
use super::query::query;
use super::resolve::{drop_unused_removed, need_timeline, uses_powergrades};
use super::*;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    #[serde(flatten)]
    pub step: Step,
    pub change: Change,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub powergrades: Option<Box<PowerGradesDelta>>,
}

fn powergrades_moved(env: &dyn Env, deltas: &[(PowerGradesDelta, bool)]) -> Result<()> {
    match deltas.is_empty() {
        true => Ok(()),
        false => HeldPowerGrades::take(env)?.save(deltas),
    }
}

impl Entry {
    #[cfg(test)]
    pub(crate) fn new(label: impl Into<String>, change: Change) -> Self {
        Self {
            step: Step::labeled(label),
            change,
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

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct History {
    pub undo: Vec<Entry>,
    pub redo: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<Branch<Entry>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
}

impl History {
    pub(crate) fn of(mut tree: Tree<Entry>) -> Self {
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
pub(crate) struct Labels {
    pub undo: Vec<String>,
    pub redo: Vec<String>,
}

#[derive(Debug)]
pub struct PendingStep {
    pub step: Step,
    pub powergrades: Option<Box<PowerGradesDelta>>,
    pair: Mutex<Option<(Project, Project)>>,
    resolved: std::sync::OnceLock<Entry>,
}

impl PendingStep {
    pub(crate) fn new(
        step: Step,
        powergrades: Option<Box<PowerGradesDelta>>,
        before: Project,
        after: Project,
    ) -> Self {
        Self {
            step,
            powergrades,
            pair: Mutex::new(Some((before, after))),
            resolved: std::sync::OnceLock::new(),
        }
    }

    pub(crate) fn entry(&self) -> &Entry {
        self.resolved.get_or_init(|| {
            let (mut before, mut after) = self
                .pair
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .expect("pending step resolved twice");
            let same_sheet = before.sheet_key() == after.sheet_key();
            let open_tracks = if same_sheet {
                let td = after.tracks.diff(&before.tracks);
                open_sheet_tracks(&before, &after, &td)
            } else {
                None
            };
            let change = changed_with(&mut before, &mut after, open_tracks);
            debug_assert!(change.is_some());
            Entry {
                step: self.step.clone(),
                change: change.unwrap_or_else(|| Change::Fields(BTreeMap::new())),
                powergrades: self.powergrades.clone(),
            }
        })
    }
}

#[derive(Debug, Clone)]
pub enum Moved {
    Step(Arc<Entry>),
    Deferred(Arc<PendingStep>),
    Undo(u32),
    Redo(u32),
    Mark(Mark),
    Unmark(u64),
}

impl Moved {
    pub fn resolve(&self) {
        if let Self::Deferred(p) = self {
            let _ = p.entry();
        }
    }

    pub(crate) fn step_entry(&self) -> Option<&Entry> {
        match self {
            Self::Step(e) => Some(e),
            Self::Deferred(p) => Some(p.entry()),
            _ => None,
        }
    }
}

fn open_sheet_tracks(
    before: &Project,
    after: &Project,
    td: &vidcut_project::model::TracksDiff<'_>,
) -> Option<OpenSheetTracks> {
    if let (Some(a), Some(b)) = (before.checked_out_compound(), after.checked_out_compound())
        && a == b
    {
        return Some(OpenSheetTracks::Compound(
            a.to_string(),
            tracks_change_from_diff(&before.tracks, &after.tracks, true, td),
        ));
    }
    if let (Some(a), Some(b)) = (before.checked_out_timeline(), after.checked_out_timeline())
        && a == b
    {
        return Some(OpenSheetTracks::Timeline(
            a.to_string(),
            tracks_change_from_diff(&before.tracks, &after.tracks, false, td),
        ));
    }
    None
}

pub struct PendingSave {
    pub project: Project,
    pub moved: Vec<Moved>,
    pub moved_count: usize,
}

pub(crate) const HISTORY_CAP: usize = 1 << 17;
pub(crate) const HISTORY_ENTRIES_BYTES: usize = 32 << 20;
pub(crate) const SNAPSHOT_RING: usize = 64;

#[derive(Clone)]
struct StepMeta {
    step: Step,
    powergrades: Option<Box<PowerGradesDelta>>,
    changes: Option<Changes>,
}

pub(crate) const EXTERNAL: &str = "Changed outside vidcut";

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
    sent: usize,
    sent_rev: u64,
    pub(crate) db: Option<HistoryDb>,
    base_counts: (usize, usize),
    db_generation: u64,
    saved: Option<Project>,
    entry_cache: EntryCache,
    snapshots: Lru<usize, Arc<Project>, SNAPSHOT_RING>,
    step_metas: Lru<usize, StepMeta, SNAPSHOT_RING>,
    last_saved_steps: Option<SavedSteps>,
    opened: Option<u64>,
}

pub(super) type PgDeltaOp = (vidcut_project::model::PowerGradesDelta, bool);
pub(super) type Stepped = (Project, History, Vec<Step>, Vec<PgDeltaOp>);

impl Editor {
    pub fn new(project: Project, mut history: History) -> Self {
        history.undo.drain(..over(history.undo.len()));
        let sent_rev = project.rev;
        let mut snapshots = Lru::new();
        snapshots.insert(history.undo.len(), Arc::new(project.clone()));
        Self {
            project,
            history,
            moved: Vec::new(),
            sent: 0,
            sent_rev,
            db: None,
            base_counts: (0, 0),
            db_generation: 0,
            saved: None,
            entry_cache: Mutex::new(ByBytes::new()),
            snapshots,
            step_metas: Lru::new(),
            last_saved_steps: None,
            opened: None,
        }
    }

    pub fn opened_at(&mut self, ms: u64) {
        self.opened = Some(ms);
    }

    pub(crate) fn on_db(
        project: Project,
        db: HistoryDb,
        base_counts: (usize, usize),
        db_generation: u64,
        saved: Option<Project>,
        last_seq: Option<i64>,
    ) -> Self {
        let mut snapshots = Lru::new();
        snapshots.insert(base_counts.0, Arc::new(project.clone()));
        let last_saved_steps = last_seq.map(|seq| SavedSteps {
            path: db.path().to_path_buf(),
            generation: db_generation,
            prev_seq: seq,
            last_seq: seq,
            events: Vec::new(),
        });
        Self {
            db: Some(db),
            base_counts,
            db_generation,
            saved,
            snapshots,
            last_saved_steps,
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

    pub fn saved_state(&self) -> Option<&Project> {
        self.saved.as_ref()
    }

    pub(crate) fn has_db(&self) -> bool {
        self.db.is_some()
    }

    pub fn db_generation(&self) -> u64 {
        self.db_generation
    }

    pub(crate) fn held(&self) -> &History {
        &self.history
    }

    pub(crate) fn moved(&self) -> &[Moved] {
        &self.moved
    }

    pub fn take_unsent(&mut self) -> Option<PendingSave> {
        if self.project.rev == self.sent_rev && self.sent == self.moved.len() {
            return None;
        }
        let moved = self.moved[self.sent..].to_vec();
        let moved_count = moved.len();
        self.sent = self.moved.len();
        self.sent_rev = self.project.rev;
        Some(PendingSave {
            project: self.project.clone(),
            moved,
            moved_count,
        })
    }

    pub fn full_pending(&self) -> PendingSave {
        PendingSave {
            project: self.project.clone(),
            moved: self.moved.clone(),
            moved_count: self.moved.len(),
        }
    }

    pub fn fail_save(&mut self) {
        self.sent = 0;
        self.sent_rev = self.saved.as_ref().map_or(0, |p| p.rev);
    }

    pub fn advance_steps_cache(&self, cache: &mut StepsCache) {
        if let Some(saved) = &self.last_saved_steps
            && cache.path == saved.path
            && cache.generation == saved.generation
            && cache.last_seq == saved.prev_seq
        {
            apply_step_events(Arc::make_mut(&mut cache.steps), &saved.events);
            cache.last_seq = saved.last_seq;
        }
    }

    pub fn can_steps_from_cache(&self, cache: &StepsCache) -> bool {
        if self.db.is_none() {
            return true;
        }
        let Some(saved) = &self.last_saved_steps else {
            return false;
        };
        cache.path == saved.path
            && cache.generation == saved.generation
            && (cache.last_seq == saved.last_seq || cache.last_seq == saved.prev_seq)
    }

    pub fn can_step_from_snapshots(&self, steps: u32, undo: bool) -> bool {
        if self.db.is_none() || steps == 0 {
            return true;
        }
        let (u, r) = self.history_counts();
        let available = if undo { u } else { r };
        if available < steps as usize {
            return true;
        }
        let at = if undo {
            u - steps as usize
        } else {
            u + steps as usize
        };
        let (lo, hi) = (u.min(at), u.max(at));
        self.snapshots.peek(&at).is_some()
            && (lo + 1..=hi).all(|k| self.step_metas.peek(&k).is_some())
    }

    pub fn can_go_from_snapshots(&self, step: usize) -> bool {
        let (u, r) = self.history_counts();
        if step > u + r {
            return true;
        }
        if step < u {
            self.can_step_from_snapshots((u - step) as u32, true)
        } else if step > u {
            self.can_step_from_snapshots((step - u) as u32, false)
        } else {
            true
        }
    }

    pub fn ack_saved(&mut self, ack: crate::store::SaveAck) {
        let drain = ack.moved_count.min(self.moved.len());
        self.moved.drain(..drain);
        self.sent = self.sent.saturating_sub(drain);
        self.history = History::default();
        let path_changed = self.db.as_ref().is_none_or(|d| d.path() != ack.db.path());
        if path_changed {
            self.db = Some(ack.db);
        }
        let gen_changed = path_changed || self.db_generation != ack.db_generation;
        self.base_counts = ack.base_counts;
        self.db_generation = ack.db_generation;
        self.sent_rev = self.sent_rev.max(ack.saved_project.rev);
        self.saved = Some(ack.saved_project);
        if gen_changed {
            self.snapshots.clear();
            self.step_metas.clear();
            let (u, _) = self.history_counts();
            self.snapshots.insert(u, Arc::new(self.project.clone()));
            self.last_saved_steps = ack.saved_steps;
        } else if let Some(saved) = ack.saved_steps {
            for ev in &saved.events {
                if let crate::history::StepEvent::PlaceAt(pos, step) = ev
                    && let Some(meta) = self.step_metas.get_mut(pos)
                {
                    meta.step = step.clone();
                }
            }
            self.last_saved_steps = Some(saved);
        }
        if !ack.added.is_empty() {
            let mut cache = self.entry_cache.lock().unwrap_or_else(|e| e.into_inner());
            for (seq, entry, bytes) in ack.added {
                cache.insert((ack.db_generation, seq), entry, bytes);
            }
            cache.fit(HISTORY_ENTRIES_BYTES);
        }
    }

    pub(crate) fn commit_saved(&mut self, mut ack: crate::store::SaveAck) {
        ack.moved_count = self.moved.len();
        self.ack_saved(ack);
        self.sent = 0;
        self.sent_rev = self.project.rev;
    }

    pub(crate) fn history_counts(&self) -> (usize, usize) {
        let Some(_) = &self.db else {
            return (self.history.undo.len(), self.history.redo.len());
        };
        let (mut u, mut r) = self.base_counts;
        for m in &self.moved {
            match m {
                Moved::Step(_) | Moved::Deferred(_) => (u, r) = (u + 1, 0),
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

    pub fn on_its_file(&self) -> bool {
        self.db.is_some() && self.moved.is_empty()
    }

    pub(crate) fn history_view(&self, n: usize) -> Result<History> {
        let (undo, redo) = self.view(
            n,
            |db, nu, nr| db.top(nu, nr, Some(&self.entry_cache)),
            Entry::clone,
        )?;
        Ok(History {
            undo,
            redo,
            ..History::default()
        })
    }

    pub fn history_steps(&self, cache: &mut StepsCache) -> Result<Arc<Steps>> {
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
            return Ok(Arc::new(steps));
        };
        if let Some(saved) = &self.last_saved_steps
            && cache.path == saved.path
            && cache.generation == saved.generation
        {
            if cache.last_seq == saved.last_seq {
                return self.with_unsaved_steps(Arc::clone(&cache.steps));
            }
            if cache.last_seq == saved.prev_seq {
                apply_step_events(Arc::make_mut(&mut cache.steps), &saved.events);
                cache.last_seq = saved.last_seq;
                return self.with_unsaved_steps(Arc::clone(&cache.steps));
            }
        }
        if !db.steps_now(cache)? {
            return self.with_unsaved_steps(Arc::new(Steps::default()));
        }
        self.with_unsaved_steps(Arc::clone(&cache.steps))
    }

    fn with_unsaved_steps(&self, steps: Arc<Steps>) -> Result<Arc<Steps>> {
        if self.moved.is_empty() {
            return Ok(steps);
        }
        let mut s = (*steps).clone();
        for m in &self.moved {
            match m {
                Moved::Step(e) => s.place(e.step.clone()),
                Moved::Deferred(p) => s.place(p.step.clone()),
                Moved::Undo(n) => s.back(*n as usize),
                Moved::Redo(n) => s.forward(*n as usize),
                Moved::Mark(m) => s.mark(m.clone()),
                Moved::Unmark(id) => s.unmark(*id),
            }
        }
        Ok(Arc::new(s))
    }

    pub(crate) fn project_at(&self, step: usize) -> Result<Project> {
        let (u, _) = self.history_counts();
        if step == u {
            return Ok(self.project.clone());
        }
        if let Some(snap) = self.snapshots.peek(&step) {
            return Ok((**snap).clone());
        }
        self.project_between(self.project.clone(), u, step)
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
        if let Some(snap) = self.snapshots.peek(&to) {
            return Ok((**snap).clone());
        }
        let entries = self.entries_between(lo, hi, u)?;
        let fits = |e: String| Error::internal(format!("the undo history doesn't fit: {e}"));
        let mut project = start;
        if to < from {
            for e in entries.iter().rev() {
                undo_step(&mut project, &e.change, false).map_err(fits)?;
            }
        } else {
            for e in &entries {
                undo_step(&mut project, &e.change, true).map_err(fits)?;
            }
        }
        Ok(project)
    }

    fn entries_between(&self, lo: usize, hi: usize, u: usize) -> Result<Vec<Entry>> {
        if lo == hi {
            return Ok(Vec::new());
        }
        if let Some(db) = &self.db
            && self.moved.is_empty()
        {
            return db.between(lo, hi, Some(&self.entry_cache));
        }
        if hi <= u {
            let h = self.history_view(u - lo)?;
            return Ok(h.undo.into_iter().take(hi - lo).collect());
        }
        let mut redo = self.history_view(hi - u)?.redo;
        redo.reverse();
        Ok(redo.into_iter().skip(lo - u).collect())
    }

    fn view<T: Clone>(
        &self,
        n: usize,
        top: impl Fn(&HistoryDb, usize, usize) -> Result<(Vec<T>, Vec<T>)>,
        of: impl Fn(&Entry) -> T,
    ) -> Result<(Vec<T>, Vec<T>)> {
        let newest = |v: &[T]| v[v.len().saturating_sub(n)..].to_vec();
        let Some(db) = &self.db else {
            let all = |v: &[Entry]| v.iter().map(&of).collect::<Vec<_>>();
            return Ok((
                newest(&all(&self.history.undo)),
                newest(&all(&self.history.redo)),
            ));
        };
        let k = n + self.moved.len();
        let (mut undo, mut redo) = top(db, k, k)?;
        undo.reverse();
        redo.reverse();
        for m in &self.moved {
            match m {
                Moved::Step(e) => {
                    undo.push(of(e));
                    redo.clear();
                }
                Moved::Deferred(p) => {
                    undo.push(of(p.entry()));
                    redo.clear();
                }
                Moved::Undo(n) => shift(*n, &mut undo, &mut redo),
                Moved::Redo(n) => shift(*n, &mut redo, &mut undo),
                Moved::Mark(_) | Moved::Unmark(_) => {}
            }
        }
        Ok((newest(&undo), newest(&redo)))
    }

    fn push(&mut self, mut entry: Entry) {
        if self.db.is_some() {
            self.moved.push(Moved::Step(Arc::new(entry)));
            return;
        }
        if entry.step.id.is_none() {
            let next = self
                .history
                .undo
                .iter()
                .chain(&self.history.redo)
                .filter_map(|e| e.step.id)
                .max()
                .unwrap_or(0)
                + 1;
            entry.step.id = Some(next);
        }
        self.moved.push(Moved::Step(Arc::new(entry.clone())));
        self.history.undo.push(entry);
        self.history.redo.clear();
        let over = over(self.history.undo.len());
        if over > 0 {
            self.history.undo.drain(..over);
            self.snapshots.clear();
            self.step_metas.clear();
        }
    }

    pub fn apply(
        &mut self,
        envelope: Envelope,
        env: &dyn Env,
        playhead: Option<i64>,
    ) -> Result<Response> {
        self.apply_ref(&envelope, env, playhead, None)
    }

    pub fn apply_ref(
        &mut self,
        envelope: &Envelope,
        env: &dyn Env,
        playhead: Option<i64>,
        call: Option<Shared<vidcut_commands::steps::Call>>,
    ) -> Result<Response> {
        envelope.check_rev(self.project.rev)?;
        let request = &envelope.request;
        let dry_run = envelope.dry_run;
        let client = envelope.client.clone();
        if let Request::Project(ProjectCommand::HistoryGet {
            from,
            limit,
            since,
            branch,
        }) = request
        {
            let steps = self.history_steps(&mut StepsCache::default())?;
            let mut result = vidcut_commands::steps::listing(&steps, *from, *limit, &self.project);
            match (*since, *branch) {
                (Some(step), Some(id)) => {
                    let k = step
                        .checked_sub(1)
                        .ok_or_else(|| Error::invalid("a version's steps count from 1"))?;
                    let then = crate::past::Past::default().version_at(self, id, k)?;
                    result["since"] =
                        vidcut_commands::steps::since_version(&then, &self.project, id).json(step);
                }
                (Some(step), None) => {
                    let then = self.project_at(step)?;
                    result["since"] =
                        vidcut_commands::steps::since_step(&then, &self.project, step, steps.done)
                            .json(step);
                }
                (None, Some(_)) => {
                    return Err(Error::usage("`branch` goes with `since`"));
                }
                (None, None) => {}
            }
            return Ok(Response {
                rev: self.project.rev,
                result,
                ..Response::default()
            });
        }
        if !request.is_mutation() {
            let result = query(
                &self.project,
                &Labels::default(),
                request,
                env,
                playhead,
                dry_run,
            )?;
            return Ok(Response {
                rev: self.project.rev,
                changes: Changes::default(),
                result,
                dry_run: dry_run
                    && matches!(
                        request,
                        Request::Subtitles(SubtitlesCommand::SubtitlesExport { .. })
                            | Request::Timeline(
                                TimelineCommand::TimelineIndex { out: Some(_), .. }
                                    | TimelineCommand::MarkersExport { .. }
                            )
                            | Request::Sound(SoundCommand::DynamicsPresetsSave { .. })
                    ),
                via: String::new(),
                warnings: Vec::new(),
            });
        }
        match request {
            Request::Project(ProjectCommand::HistoryUndo { steps }) => {
                return self.step_history(*steps, true, dry_run, env);
            }
            Request::Project(ProjectCommand::HistoryRedo { steps }) => {
                return self.step_history(*steps, false, dry_run, env);
            }
            Request::Project(ProjectCommand::HistoryGo { step }) => {
                return self.go_to(*step, dry_run, env);
            }
            Request::Project(ProjectCommand::HistoryMark { step, name }) => {
                return self.mark(*step, Some(name.clone()), dry_run);
            }
            Request::Project(ProjectCommand::HistoryUnmark { step }) => {
                return self.mark(*step, None, dry_run);
            }
            Request::Project(ProjectCommand::HistoryRestore { branch }) => {
                return self.restore(*branch, dry_run, env);
            }
            Request::Project(ProjectCommand::HistoryRevert { step }) => {
                return self.revert(*step, client, dry_run, env);
            }
            Request::Export(ExportCommand::RenderEnded { .. }) => {
                return self.recorded(request, dry_run);
            }
            _ => {}
        }
        let held = (uses_powergrades(request) && !dry_run)
            .then(|| HeldPowerGrades::take(env))
            .transpose()?;
        let mut working_pg = match &held {
            Some(held) => held.now.clone(),
            None => powergrades_for(request, env)?,
        };
        let mut working = self.project.clone();
        let mut parts = Vec::new();
        let result = run(
            &mut working,
            &mut working_pg,
            request,
            env,
            playhead,
            Pass::edit(dry_run),
            Some(&mut parts),
        )?;
        ops::linked::end_lone(&mut working);
        ops::shared::after_edit(&self.project, &mut working);
        if masked(&working) {
            masks_refreshed(&mut working);
        }
        ops::grade_versions::linked(&self.project, &mut working);
        ops::clip_filter::after_edit(&self.project, &mut working, now_ms());
        need_timeline(&mut working)?;
        let call = call.or_else(|| vidcut_commands::steps::Call::of(request).map(Shared::new));
        let label = match (request, parts.as_slice()) {
            (Request::Project(ProjectCommand::Apply { label: None, .. }), [one]) => one.clone(),
            (Request::Project(ProjectCommand::Apply { label: None, .. }), [first, rest @ ..]) => {
                format!("{first} and {} more", rest.len())
            }
            _ => match &call {
                Some(c) => label_of_call(c, &self.project, playhead),
                None => label_of(request, &self.project, playhead),
            },
        };
        let moved = playhead
            .filter(|_| env.follows_edits())
            .zip(moved_to(request, &result, &working));
        let step = Step {
            label,
            kind: Some(request.method()),
            by: client,
            request: call,
            parts,
            playhead: moved.map(|(before, after)| [before, after]),
            ..Step::default()
        };
        let mut warnings = Vec::new();
        let dropped = vidcut_project::transitions::prune_since(&self.project, &mut working);
        if dropped > 0 {
            warnings.push(vidcut_project::transitions::dropped(dropped));
        }
        ops::nested::ends_kept(&mut working);
        vidcut_project::nesting::synced(&mut working);
        ops::layers::settle(&mut working);
        drop_unused_removed(&mut working);
        let problems = validate::after_edit(&self.project, &working);
        if !problems.is_empty() {
            return Err(Error::internal(format!(
                "{} would break project invariants (a vidcut bug): {}",
                request.method(),
                problems.join("; ")
            )));
        }
        let pg_change = held.and_then(|held| {
            PowerGradesDelta::between(&held.now, &working_pg).map(|delta| (held, delta))
        });
        self.commit_with_pg(working, step, result, warnings, dry_run, pg_change)
    }

    pub fn prepare(&self, envelope: Envelope, env: &dyn Env, playhead: Option<i64>) -> Result<()> {
        envelope.check_rev(self.project.rev)?;
        let Envelope {
            request, dry_run, ..
        } = envelope;
        if !request.is_mutation() {
            let labels = Labels::default();
            return query(&self.project, &labels, &request, env, playhead, true).map(drop);
        }
        let pass = match dry_run {
            true => Pass::DryRun,
            false => Pass::Prepare,
        };
        let mut pg = powergrades_for(&request, env)?;
        let mut copy = self.project.clone();
        run(&mut copy, &mut pg, &request, env, playhead, pass, None).map(drop)
    }

    fn commit_with_pg(
        &mut self,
        mut working: Project,
        step: Step,
        result: Value,
        warnings: Vec<String>,
        dry_run: bool,
        pg_change: Option<(HeldPowerGrades, PowerGradesDelta)>,
    ) -> Result<Response> {
        ops::position_lock::check(&self.project, &working)?;
        let same_sheet = self.project.sheet_key() == working.sheet_key();
        let tracks_diff = same_sheet.then(|| working.tracks.diff(&self.project.tracks));
        let changes = diff_with(&self.project, &working, tracks_diff.as_ref());
        if dry_run {
            return Ok(Response {
                rev: self.project.rev,
                changes,
                result,
                dry_run: true,
                via: String::new(),
                warnings,
            });
        }
        let (clips, spans) =
            vidcut_commands::steps::places_with_diff(&self.project, &working, tracks_diff.as_ref());
        let tracks_changed = same_sheet
            && (tracks_diff
                .as_ref()
                .is_some_and(|td| !td.clips.is_empty() || !td.shifted.is_empty())
                || self.project.tracks.len() != working.tracks.len()
                || (self.project.tracks.iter().zip(working.tracks.iter())).any(|(a, b)| {
                    !a.head.transitions.same(&b.head.transitions)
                        && a.head.transitions != b.head.transitions
                }));
        let deferred = self.db.is_some() && (!changes.is_empty() || tracks_changed);
        let eager_change = if deferred {
            drop(tracks_diff);
            None
        } else if changes.is_empty()
            && !tracks_changed
            && pg_change.is_none()
            && self.project == working
        {
            return Ok(Response {
                rev: self.project.rev,
                changes,
                result,
                ..Response::default()
            });
        } else {
            let open_tracks = tracks_diff
                .as_ref()
                .and_then(|td| open_sheet_tracks(&self.project, &working, td));
            drop(tracks_diff);
            match (
                changed_with(&mut self.project, &mut working, open_tracks),
                &pg_change,
            ) {
                (Some(c), _) => Some(c),
                (None, Some(_)) => Some(Change::Fields(BTreeMap::new())),
                (None, None) => {
                    return Ok(Response {
                        rev: self.project.rev,
                        changes,
                        result,
                        ..Response::default()
                    });
                }
            }
        };
        let after_for_change = deferred.then(|| working.clone());
        let powergrades = match pg_change {
            Some((held, delta)) => {
                held.save(&[(delta.clone(), true)])?;
                Some(Box::new(delta))
            }
            None => None,
        };
        let now = now_ms();
        working.rev = self.project.rev + 1;
        working.edited = Some(now);
        let (u, _) = self.history_counts();
        let prev = std::mem::replace(&mut self.project, working);
        let pushed_step = Step {
            time: Some(now),
            opened: self.opened,
            clips,
            spans,
            ..step
        };
        self.snapshots.retain(|&pos, _| pos <= u);
        self.step_metas.retain(|&pos, _| pos <= u);
        let mut meta = StepMeta {
            step: pushed_step.clone(),
            powergrades: powergrades.clone(),
            changes: Some(changes.clone()),
        };
        if let Some(after) = after_for_change {
            self.moved.push(Moved::Deferred(Arc::new(PendingStep::new(
                pushed_step,
                powergrades,
                prev.clone(),
                after,
            ))));
        } else {
            self.push(Entry {
                step: pushed_step,
                change: eager_change.expect("checked"),
                powergrades,
            });
        }
        if self.db.is_none() {
            meta.step.id = self.history.undo.last().and_then(|e| e.step.id);
        }
        let (new_u, _) = self.history_counts();
        if new_u == u + 1 {
            self.snapshots.insert(u, Arc::new(prev));
            self.snapshots.insert(new_u, Arc::new(self.project.clone()));
            self.step_metas.insert(new_u, meta);
        } else {
            self.snapshots.clear();
            self.step_metas.clear();
            self.snapshots.insert(new_u, Arc::new(self.project.clone()));
        }
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            dry_run: false,
            via: String::new(),
            warnings,
        })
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

    fn mark(
        &mut self,
        step: Option<usize>,
        name: Option<String>,
        dry_run: bool,
    ) -> Result<Response> {
        let steps = self.history_steps(&mut StepsCache::default())?;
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
                    time: Some(now_ms()),
                }),
                None => Moved::Unmark(id),
            };
            if self.db.is_none() {
                self.history.marks.retain(|m| m.step != id);
                if let Moved::Mark(m) = &moved {
                    self.history.marks.push(m.clone());
                }
            }
            self.moved.push(moved);
        }
        Ok(Response {
            rev: self.project.rev,
            result: json!({ "step": at, "name": name, "was": was }),
            dry_run,
            ..Response::default()
        })
    }

    fn restore(&mut self, id: u64, dry_run: bool, env: &dyn Env) -> Result<Response> {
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
        let changes = diff(&self.project, &project);
        let result = json!({ "restored": labels, "at": at });
        if dry_run {
            return Ok(Response {
                rev: self.project.rev,
                changes,
                result,
                dry_run: true,
                via: String::new(),
                warnings: Vec::new(),
            });
        }
        powergrades_moved(env, &pg_ops)?;
        let now = now_ms();
        project.rev = self.project.rev + 1;
        project.edited = Some(now);
        self.project = project;
        self.snapshots.clear();
        self.step_metas.clear();
        self.snapshots.insert(at, Arc::new(self.project.clone()));
        self.moved.extend(moved.into_iter().map(|m| match m {
            Moved::Step(mut e) => {
                Arc::make_mut(&mut e).step.restored = Some(now);
                Moved::Step(e)
            }
            m => m,
        }));
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            ..Response::default()
        })
    }

    pub(crate) fn chain(&self, id: u64) -> Result<Chain> {
        let missing = || {
            Error::not_found(format!(
                "no version {id}: history.get lists them in branches"
            ))
        };
        let Some(db) = &self.db else {
            return Err(missing());
        };
        db.chain(id)?.ok_or_else(missing)
    }

    fn revert(
        &mut self,
        step: usize,
        client: Option<Client>,
        dry_run: bool,
        env: &dyn Env,
    ) -> Result<Response> {
        let (u, _) = self.history_counts();
        if u == 0 {
            return Err(Error::invalid("there are no steps to revert"));
        }
        if step == 0 || step > u {
            return Err(Error::invalid(format!(
                "step {step} isn't done: only steps 1 to {u} can be reverted"
            )));
        }
        let view = self.history_view(u - step + 1)?;
        let (target, later) = view
            .undo
            .split_first()
            .ok_or_else(|| Error::internal("the undo history is shorter than it says"))?;
        let ours = |c: &Change| -> Vec<Vec<String>> {
            c.touched()
                .into_iter()
                .filter(|p| {
                    !matches!(
                        p.first().map(String::as_str),
                        Some("next_id" | "edited" | "rev")
                    )
                })
                .collect()
        };
        let mine = ours(&target.change);
        for (j, e) in later.iter().enumerate() {
            if target.powergrades.is_some() && e.powergrades.is_some() {
                return Err(Error::conflict(format!(
                    "can't revert step {step}: step {} (\u{201c}{}\u{201d}) changed PowerGrades since",
                    step + 1 + j,
                    e.step.label,
                )));
            }
            if let Some(path) = vidcut_project::change::overlap(&mine, &ours(&e.change)) {
                return Err(Error::conflict(format!(
                    "can't revert step {step}: step {} (\u{201c}{}\u{201d}) changed {} since",
                    step + 1 + j,
                    e.step.label,
                    what(&self.project, path)
                )));
            }
        }
        let mut working = self.project.clone();
        if let Err(e) = undo_step(&mut working, &target.change, false) {
            let why = match self.in_the_way(&target.change, later) {
                Some(j) => format!(
                    "step {} (\u{201c}{}\u{201d}) changed what is around it since",
                    step + 1 + j,
                    later[j].step.label
                ),
                None => e,
            };
            return Err(Error::conflict(format!("can't revert step {step}: {why}")));
        }
        working.next_id = self.project.next_id.clone();
        let mut warnings = Vec::new();
        let dropped = vidcut_project::transitions::prune_since(&self.project, &mut working);
        if dropped > 0 {
            warnings.push(vidcut_project::transitions::dropped(dropped));
        }
        vidcut_project::nesting::synced(&mut working);
        drop_unused_removed(&mut working);
        let problems = validate::violations(&working);
        if !problems.is_empty() {
            return Err(Error::conflict(format!(
                "can't revert step {step}: the project would be broken: {}",
                problems.join("; ")
            )));
        }
        let pg_change = match &target.powergrades {
            Some(pg) if !dry_run => Some((HeldPowerGrades::take(env)?, pg.inverted())),
            _ => None,
        };
        let label = format!("Revert \u{201c}{}\u{201d}", target.step.label);
        let result = json!({ "reverted": step, "label": target.step.label });
        self.commit_with_pg(
            working,
            Step {
                label,
                kind: Some("history.revert".into()),
                by: client,
                request: vidcut_commands::steps::Call::of(&Request::Project(
                    ProjectCommand::HistoryRevert { step },
                ))
                .map(Shared::new),
                ..Step::default()
            },
            result,
            warnings,
            dry_run,
            pg_change,
        )
    }

    fn in_the_way(&self, change: &Change, later: &[Entry]) -> Option<usize> {
        let mut then = self.project.clone();
        for (j, e) in later.iter().enumerate().rev() {
            undo_step(&mut then, &e.change, false).ok()?;
            if undo_step(&mut then.clone(), change, false).is_ok() {
                return Some(j);
            }
        }
        None
    }

    pub(crate) fn record_external(&mut self, project: Project) {
        let mut project = project;
        let same_sheet = self.project.sheet_key() == project.sheet_key();
        let tracks_diff = same_sheet.then(|| project.tracks.diff(&self.project.tracks));
        let (clips, spans) =
            vidcut_commands::steps::places_with_diff(&self.project, &project, tracks_diff.as_ref());
        let changes = diff_with(&self.project, &project, tracks_diff.as_ref());
        drop(tracks_diff);
        let kind = Some("file".to_string());
        let change = changed(&mut self.project, &mut project)
            .unwrap_or_else(|| Change::Fields(Default::default()));
        let now = now_ms();
        project.rev = project.rev.max(self.project.rev + 1);
        if project.edited == self.project.edited {
            project.edited = Some(now);
        }
        let (u, _) = self.history_counts();
        let prev = std::mem::replace(&mut self.project, project);
        let step = Step {
            label: EXTERNAL.into(),
            kind,
            by: Some(Client::new(ClientKind::File, None)),
            time: Some(now),
            opened: self.opened,
            clips,
            spans,
            ..Step::default()
        };
        self.snapshots.retain(|&pos, _| pos <= u);
        self.step_metas.retain(|&pos, _| pos <= u);
        let mut meta = StepMeta {
            step: step.clone(),
            powergrades: None,
            changes: Some(changes),
        };
        self.push(Entry {
            step,
            change,
            powergrades: None,
        });
        if self.db.is_none() {
            meta.step.id = self.history.undo.last().and_then(|e| e.step.id);
        }
        let (new_u, _) = self.history_counts();
        if new_u == u + 1 {
            self.snapshots.insert(u, Arc::new(prev));
            self.snapshots.insert(new_u, Arc::new(self.project.clone()));
            self.step_metas.insert(new_u, meta);
        } else {
            self.snapshots.clear();
            self.step_metas.clear();
            self.snapshots.insert(new_u, Arc::new(self.project.clone()));
        }
    }

    fn go_to(&mut self, step: usize, dry_run: bool, env: &dyn Env) -> Result<Response> {
        let (u, r) = self.history_counts();
        match step {
            s if s > u + r => Err(Error::invalid(format!(
                "no step {step}: the undo history has {}",
                u + r
            ))),
            s if s < u => self.step_history((u - s) as u32, true, dry_run, env),
            s if s > u => self.step_history((s - u) as u32, false, dry_run, env),
            _ => Ok(Response {
                rev: self.project.rev,
                result: json!({ "at": u }),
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
            Some(_) => self.history_view(steps as usize)?,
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
            undo_step(&mut project, &entry.change, !undo).map_err(fits)?;
            #[cfg(debug_assertions)]
            entry.change.apply(&mut json, !undo).map_err(fits)?;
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
        let result = ops::render::change(&mut working, request)?;
        let changes = diff(&self.project, &working);
        if !dry_run {
            working.rev = self.project.rev + 1;
            self.project = working;
            self.snapshots.clear();
            self.step_metas.clear();
            let (u, _) = self.history_counts();
            self.snapshots.insert(u, Arc::new(self.project.clone()));
        }
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            dry_run,
            via: String::new(),
            warnings: Vec::new(),
        })
    }

    fn step_history(
        &mut self,
        steps: u32,
        undo: bool,
        dry_run: bool,
        env: &dyn Env,
    ) -> Result<Response> {
        let (u, r) = self.history_counts();
        let available = if undo { u } else { r };
        if available < steps as usize || steps == 0 {
            return Err(Error::invalid(format!(
                "cannot {} {steps} step(s): {available} available",
                if undo { "undo" } else { "redo" }
            )));
        }
        let at = if undo {
            u - steps as usize
        } else {
            u + steps as usize
        };
        let (lo, hi) = (u.min(at), u.max(at));
        let fast = self
            .snapshots
            .peek(&at)
            .filter(|_| (lo + 1..=hi).all(|k| self.step_metas.peek(&k).is_some()))
            .cloned();
        let (mut project, history_opt, moved, pg_ops, changes) = match fast {
            Some(snap) => {
                let project = (*snap).clone();
                let mut moved = Vec::with_capacity(steps as usize);
                let mut pg_ops = Vec::new();
                let mut fast_changes = None;
                if undo {
                    for k in (at + 1..=u).rev() {
                        let meta = self.step_metas.peek(&k).expect("checked");
                        moved.push(meta.step.clone());
                        if let Some(pg) = &meta.powergrades {
                            pg_ops.push(((**pg).clone(), false));
                        }
                        if steps == 1 {
                            fast_changes = meta.changes.as_ref().map(|fwd| Changes {
                                created: fwd.deleted.clone(),
                                modified: fwd.modified.clone(),
                                deleted: fwd.created.clone(),
                            });
                        }
                    }
                } else {
                    for k in u + 1..=at {
                        let meta = self.step_metas.peek(&k).expect("checked");
                        moved.push(meta.step.clone());
                        if let Some(pg) = &meta.powergrades {
                            pg_ops.push(((**pg).clone(), true));
                        }
                        if steps == 1 {
                            fast_changes = meta.changes.clone();
                        }
                    }
                }
                let changes = match fast_changes {
                    Some(c) => {
                        debug_assert_eq!(c, diff(&self.project, &project));
                        c
                    }
                    None => diff(&self.project, &project),
                };
                (project, None, moved, pg_ops, changes)
            }
            None => {
                let (project, history, moved, pg_ops) = self.stepped(steps, undo)?;
                let changes = diff(&self.project, &project);
                (project, Some(history), moved, pg_ops, changes)
            }
        };
        let labels: Vec<&str> = moved.iter().map(|s| s.label.as_str()).collect();
        let (clips, spans) = vidcut_commands::steps::union(&moved);
        let mut result = json!({
            if undo { "undone" } else { "redone" }: labels,
            "at": at,
            "clips": clips,
            "spans": spans,
        });
        if let Some([before, after]) = moved.iter().rev().find_map(|s| s.playhead) {
            result["playhead"] = json!(if undo { before } else { after });
        }
        if dry_run {
            return Ok(Response {
                rev: self.project.rev,
                changes,
                result,
                dry_run: true,
                via: String::new(),
                warnings: Vec::new(),
            });
        }
        powergrades_moved(env, &pg_ops)?;
        project.rev = self.project.rev + 1;
        project.edited = Some(now_ms());
        self.project = project;
        self.snapshots.insert(at, Arc::new(self.project.clone()));
        if self.db.is_none() {
            match history_opt {
                Some(h) => self.history = h,
                None => {
                    let (from, to) = if undo {
                        (&mut self.history.undo, &mut self.history.redo)
                    } else {
                        (&mut self.history.redo, &mut self.history.undo)
                    };
                    shift(steps, from, to);
                }
            }
        }
        self.moved.push(if undo {
            Moved::Undo(steps)
        } else {
            Moved::Redo(steps)
        });
        Ok(Response {
            rev: self.project.rev,
            changes,
            result,
            ..Response::default()
        })
    }
}
