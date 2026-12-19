mod change;

use std::sync::Mutex;

use vidcut_base::error::{Error, Result};
use vidcut_base::lru::ByBytes;
use vidcut_project::model::{PowerGradesDelta, Project};
use vidcut_project::shared::Shared;

use crate::steps::{Branch, Mark, Node, Step, Steps, Tree};

pub use change::{
    ClipChange, CompoundChange, CompoundMeta, CueEdit, DraftChange, LayersChange, ListChange,
    MarkerEdit, ProjectChange, RenderJobChange, ShiftRun, SubtitleTrackChange, SubtitleTrackMeta,
    Swap, TimelineChange, TimelineMeta, TrackChange, TrackHead, TracksChange, same_content,
};

pub type Chain = Vec<(usize, Vec<Shared<Entry>>)>;

pub fn shift<T>(n: u32, from: &mut Vec<T>, to: &mut Vec<T>) {
    for _ in 0..n {
        let Some(e) = from.pop() else { return };
        to.push(e);
    }
}

pub fn climb(
    chain: &[(usize, Vec<Shared<Entry>>)],
    project: &mut Project,
    last: usize,
    moved: &mut Vec<Moved>,
) -> Result<usize> {
    climb_with_pg(chain, project, last, moved, None)
}

pub fn climb_with_pg(
    chain: &[(usize, Vec<Shared<Entry>>)],
    project: &mut Project,
    last: usize,
    moved: &mut Vec<Moved>,
    mut pg_ops: Option<&mut Vec<(PowerGradesDelta, bool)>>,
) -> Result<usize> {
    let fits = |e: String| Error::internal(format!("the undo history doesn't fit: {e}"));
    let mut at = chain.first().map_or(0, |c| c.0);
    let mut placed: &[Shared<Entry>] = &[];
    for (k, (inner, entries)) in chain.iter().enumerate() {
        if k > 0 {
            for e in placed[*inner..].iter().rev() {
                e.change.apply(project, false).map_err(fits)?;
                if let (Some(pg), Some(dst)) = (&e.powergrades, pg_ops.as_deref_mut()) {
                    dst.push(((**pg).clone(), false));
                }
            }
            if placed.len() > *inner {
                moved.push(Moved::Undo((placed.len() - inner) as u32));
            }
            at += inner;
        }
        let take = match k + 1 == chain.len() {
            true => last.min(entries.len()),
            false => entries.len(),
        };
        for e in &entries[..take] {
            e.change.apply(project, true).map_err(fits)?;
            if let (Some(pg), Some(dst)) = (&e.powergrades, pg_ops.as_deref_mut()) {
                dst.push(((**pg).clone(), true));
            }
        }
        moved.extend(entries[..take].iter().cloned().map(Moved::Step));
        placed = &entries[..take];
    }
    Ok(at + placed.len())
}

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
    pub change: ProjectChange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub powergrades: Option<Box<PowerGradesDelta>>,
}

impl Entry {
    #[doc(hidden)]
    pub fn new(label: impl Into<String>, change: ProjectChange) -> Self {
        Self {
            step: Step::labeled(label).into(),
            change,
            powergrades: None,
        }
    }
}

impl Node for Entry {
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

#[derive(Debug, Clone)]
pub struct WriteSlice {
    pub project: Project,
    pub diff: Option<crate::project_diff::ProjectDiff>,
    pub moves: Vec<Moved>,
    pub generation: u64,
}

pub const HISTORY_CAP: usize = 1 << 17;
pub const HISTORY_ENTRIES_BYTES: usize = 32 << 20;

pub const EXTERNAL: &str = "Changed outside vidcut";

pub fn over(len: usize) -> usize {
    if len > HISTORY_CAP {
        len - (HISTORY_CAP - HISTORY_CAP / 10)
    } else {
        0
    }
}
