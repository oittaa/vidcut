use std::borrow::Cow;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::diff::{changed, undo_step};
use vidcut_project::change::Change;
use vidcut_project::model::Project;

#[derive(Debug, Clone)]
pub enum Delta {
    Json(Change),
    Ends(Box<[Project; 2]>),
}

impl Delta {
    pub(crate) fn between(before: &Project, after: &Project) -> Self {
        Self::Ends(Box::new([before.clone(), after.clone()]))
    }

    pub(crate) fn json(&self) -> Cow<'_, Change> {
        match self {
            Self::Json(change) => Cow::Borrowed(change),
            Self::Ends(ends) => {
                let [before, after] = &mut *ends.clone();
                let change = changed(before, after);
                Cow::Owned(change.unwrap_or_else(|| Change::Fields(Default::default())))
            }
        }
    }

    pub(crate) fn json_mut(&mut self) -> Option<&mut Change> {
        match self {
            Self::Json(change) => Some(change),
            Self::Ends(_) => None,
        }
    }

    pub(crate) fn bytes(&self, json: usize) -> usize {
        match self {
            Self::Json(_) => json,
            Self::Ends(ends) => json + size_of_val(&**ends) + ends[1].bytes_apart(&ends[0]),
        }
    }

    pub(super) fn step(&self, p: &mut Project, forward: bool) -> Result<(), String> {
        if let Self::Ends(ends) = self {
            let [from, to] = match forward {
                true => [&ends[0], &ends[1]],
                false => [&ends[1], &ends[0]],
            };
            let here = |end: &Project| Project {
                rev: p.rev,
                edited: p.edited,
                ..end.clone()
            };
            if here(from) == *p {
                *p = here(to);
                vidcut_project::nesting::synced(p);
                return Ok(());
            }
        }
        undo_step(p, &self.json(), forward)
    }
}

impl From<Change> for Delta {
    fn from(change: Change) -> Self {
        Self::Json(change)
    }
}

impl PartialEq for Delta {
    fn eq(&self, other: &Self) -> bool {
        self.json() == other.json()
    }
}

impl Serialize for Delta {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.json().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Delta {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Change::deserialize(d).map(Self::Json)
    }
}
