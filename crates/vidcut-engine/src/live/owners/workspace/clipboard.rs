use std::sync::Arc;

use vidcut_project::automation::CopiedLine;
use vidcut_project::model::{
    Copied, Grade, GradeWindow, NamedCompound, TrackClip, TrackCue, TrackOrVca,
};
use vidcut_project::model::{CopiedKey, CopiedNode};

use vidcut_bridge::CopiedClip;

#[derive(Default)]
pub(in crate::live) enum Held {
    #[default]
    Nothing,
    Clips {
        clips: Copied<Vec<TrackClip>>,
        compounds: Vec<NamedCompound>,
        shown: Option<Arc<CopiedClip>>,
    },
    Cues(Copied<Vec<TrackCue>>),
    Keys(Copied<Vec<CopiedKey>>),
    Automation {
        track: TrackOrVca,
        line: Copied<CopiedLine>,
    },
}

#[derive(Default)]
pub(in crate::live) struct Clipboard {
    pub held: Held,
    pub node: Option<Copied<CopiedNode>>,
    pub grade: Option<Copied<Grade>>,
    pub window: Option<GradeWindow>,
}

impl Clipboard {
    pub(crate) fn clips(&self) -> usize {
        match &self.held {
            Held::Clips { clips, .. } => clips.raw().len(),
            _ => 0,
        }
    }

    pub(crate) fn shown(&self) -> Option<Arc<CopiedClip>> {
        match &self.held {
            Held::Clips { shown, .. } => shown.clone(),
            _ => None,
        }
    }

    pub(crate) fn cues(&self) -> usize {
        match &self.held {
            Held::Cues(cues) => cues.raw().len(),
            _ => 0,
        }
    }

    pub(crate) fn keys(&self) -> usize {
        match &self.held {
            Held::Keys(keys) => keys.raw().len(),
            _ => 0,
        }
    }

    pub(crate) fn automation(&self) -> Option<(&TrackOrVca, &CopiedLine)> {
        match &self.held {
            Held::Automation { track, line } => Some((track, line.raw())),
            _ => None,
        }
    }
}
