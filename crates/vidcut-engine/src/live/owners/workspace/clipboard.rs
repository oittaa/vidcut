use std::sync::Arc;

use vidcut_bridge::CopiedClip;
use vidcut_project::automation::CopiedLine;
use vidcut_project::model::{
    Copied, CopiedKey, CopiedNode, Grade, GradeWindow, NamedCompound, TrackClip, TrackCue,
    TrackOrVca,
};
use vidcut_project::time::Rational;

#[derive(Default)]
enum Held {
    #[default]
    Nothing,
    Clips {
        clips: Copied<Vec<TrackClip>>,
        copied_at: Option<i64>,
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

pub(in crate::live) enum PasteClipsOrCues {
    Clips {
        clips: Option<Vec<TrackClip>>,
        fps: Option<Rational>,
        copied_at: Option<i64>,
        compounds: Vec<NamedCompound>,
    },
    Cues {
        cues: Option<Vec<TrackCue>>,
        fps: Option<Rational>,
    },
}

#[derive(Default)]
pub(super) struct Clipboard {
    held: Held,
    node: Option<Copied<CopiedNode>>,
    grade: Option<Copied<Grade>>,
    window: Option<GradeWindow>,
}

impl Clipboard {
    pub(super) fn set_clips(
        &mut self,
        clips: Copied<Vec<TrackClip>>,
        copied_at: Option<i64>,
        compounds: Vec<NamedCompound>,
        shown: Option<Arc<CopiedClip>>,
    ) {
        self.held = Held::Clips {
            clips,
            copied_at,
            compounds,
            shown,
        };
    }

    pub(super) fn set_cues(&mut self, cues: Copied<Vec<TrackCue>>) {
        self.held = Held::Cues(cues);
    }

    pub(super) fn set_keys(&mut self, keys: Copied<Vec<CopiedKey>>) {
        self.held = Held::Keys(keys);
    }

    pub(super) fn set_automation(&mut self, track: TrackOrVca, line: Copied<CopiedLine>) {
        self.held = Held::Automation { track, line };
    }

    pub(super) fn set_node(&mut self, node: Copied<CopiedNode>) {
        self.node = Some(node);
    }

    pub(super) fn set_grade(&mut self, grade: Copied<Grade>) {
        self.grade = Some(grade);
    }

    pub(super) fn set_window(&mut self, window: GradeWindow) {
        self.window = Some(window);
    }

    pub(super) fn paste_clips_or_cues(&self) -> Option<PasteClipsOrCues> {
        match &self.held {
            Held::Clips {
                clips,
                copied_at,
                compounds,
                ..
            } => {
                let (clips, fps) = clips.parts();
                Some(PasteClipsOrCues::Clips {
                    clips,
                    fps,
                    copied_at: *copied_at,
                    compounds: compounds.clone(),
                })
            }
            Held::Cues(copied) => {
                let (cues, fps) = copied.parts();
                Some(PasteClipsOrCues::Cues { cues, fps })
            }
            _ => None,
        }
    }

    pub(super) fn paste_clips(&self) -> Option<(Option<Vec<TrackClip>>, Option<Rational>)> {
        match &self.held {
            Held::Clips { clips, .. } => Some(clips.parts()),
            _ => None,
        }
    }

    pub(super) fn paste_keys(&self) -> Option<(Option<Vec<CopiedKey>>, Option<Rational>)> {
        match &self.held {
            Held::Keys(copied) => Some(copied.parts()),
            _ => None,
        }
    }

    pub(super) fn paste_automation(&self) -> Option<(Option<CopiedLine>, Option<Rational>)> {
        match &self.held {
            Held::Automation { line, .. } => Some(line.parts()),
            _ => None,
        }
    }

    pub(super) fn paste_node(&self) -> Option<(Option<CopiedNode>, Option<Rational>)> {
        self.node.as_ref().map(Copied::parts)
    }

    pub(super) fn paste_grade(&self) -> Option<(Option<Grade>, Option<Rational>)> {
        self.grade.as_ref().map(Copied::parts)
    }

    pub(super) fn paste_window(&self) -> Option<GradeWindow> {
        self.window.clone()
    }

    pub(super) fn clips(&self) -> usize {
        match &self.held {
            Held::Clips { clips, .. } => clips.raw().len(),
            _ => 0,
        }
    }

    pub(super) fn shown(&self) -> Option<Arc<CopiedClip>> {
        match &self.held {
            Held::Clips { shown, .. } => shown.clone(),
            _ => None,
        }
    }

    pub(super) fn cues(&self) -> usize {
        match &self.held {
            Held::Cues(cues) => cues.raw().len(),
            _ => 0,
        }
    }

    pub(super) fn keys(&self) -> usize {
        match &self.held {
            Held::Keys(keys) => keys.raw().len(),
            _ => 0,
        }
    }

    pub(super) fn automation(&self) -> Option<(&TrackOrVca, &CopiedLine)> {
        match &self.held {
            Held::Automation { track, line } => Some((track, line.raw())),
            _ => None,
        }
    }

    pub(super) fn has_node(&self) -> bool {
        self.node.is_some()
    }

    pub(super) fn has_grade(&self) -> bool {
        self.grade.is_some()
    }

    pub(super) fn window_kind(&self) -> Option<vidcut_project::model::WindowKind> {
        self.window.as_ref().map(|w| w.shape.kind())
    }
}
