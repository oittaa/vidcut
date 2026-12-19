mod delta;
mod diff;

use std::sync::Mutex;

use vidcut_base::error::Result;
use vidcut_base::lru::ByBytes;
use vidcut_project::change::Change;
use vidcut_project::model::PowerGradesDelta;
use vidcut_project::shared::Shared;

use crate::project_diff::ProjectDiff;
use crate::steps::{Branch, Mark, Node, Step, Steps, Tree};
use vidcut_project::model::Project;

pub use delta::Delta;
pub use diff::{
    Chain, changed, climb, climb_with_pg, moved_only, project_change, shift, to_json, undo_step,
};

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
    pub diff: Option<ProjectDiff>,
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
