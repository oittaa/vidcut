use serde::{Deserialize, Serialize};
use vidcut_project::model::{
    ClipId, CueId, NamedCompound, TimelineId, TrackClip, TrackCue, TrackId, TransitionId,
};
use vidcut_project::sound_sets::FadeEnd;
use vidcut_project::time::Rational;

use crate::FrameRange;

use super::{BreadcrumbAnswer, ClipsAnswer};

#[derive(Debug, Clone, PartialEq)]
pub enum EditAnswer {
    CompoundOpen(Box<CompoundPathAnswer>),
    CompoundClose(Box<CompoundCloseAnswer>),
    CompoundSet(CompoundSetAnswer),
    EditAppend(PlacedClipsAnswer),
    EditSmartInsert(SmartInsertAnswer),
    EditInsert(PlacedClipsAnswer),
    EditFitToFill(PlacedClipsAnswer),
    EditReplaceClip(PlacedClipsAnswer),
    EditOverwrite(PlacedClipsAnswer),
    EditRippleOverwrite(PlacedClipsAnswer),
    EditPlaceOnTop(PlaceOnTopAnswer),
    EditCloseUp(Option<PlacedEditAnswer>),
    EditSourceOverwrite(PlacedEditAnswer),
    EditSplit(SplitAnswer),
    EditJoin(JoinedAnswer),
    EditDissolve(TransitionsAnswer),
    EditTransition(TransitionAnswer),
    EditRemoveTransition(RemovedTransitionsAnswer),
    EditDelete(Option<PlayheadAnswer>),
    EditDeleteRange(Option<PlayheadAnswer>),
    EditDeleteRanges(Option<PlayheadAnswer>),
    EditCloseGap(Option<PlayheadAnswer>),
    EditRippleGap,
    EditDeleteGaps(Option<PlayheadAnswer>),
    EditMove,
    EditNudge,
    EditReplace,
    EditRaise(TrackAnswer),
    EditFlattenLayers(TracksAnswer),
    EditTrim,
    EditRoll,
    EditSlip,
    TakeCreate,
    TakeAdd(TakeAddAnswer),
    TakeSelect,
    TakeRemove,
    TakeSlip,
    TakeRipple,
    TakeFinalize,
    EditCompound(ClipsWarningsAnswer),
    EditCompoundRange(ClipsWarningsAnswer),
    EditDecompose(ClipsWarningsAnswer),
    EditSlide,
    EditRippleDeleteSilence(RippleDeleteSilenceAnswer),
    EditRippleDeleteWords(RippleDeleteWordsAnswer),
    EditDetectSceneCuts(DetectSceneCutsAnswer),
    EditAudioRoll,
    EditResync(ClipIdAnswer),
    EditTrimToPlayhead(Option<PlayheadAnswer>),
    EditRollToPlayhead,
    EditChangeDuration,
    EditChangeSpeed,
    EditRateStretch,
    SpeedSet,
    SpeedFreeze,
    SpeedReverse,
    SpeedEase,
    SpeedMove,
    SpeedClear,
    EditCopy(Box<CopiedAnswer>),
    EditCopyRanges(Box<CopiedClipsAnswer>),
    EditCut(Box<CutAnswer>),
    EditPaste(PasteAnswer),
    InsertAdd,
    InsertSet,
    InsertRemove,
    InsertMove,
    ClipSet,
    ClipPasteAttributes,
    ClipRemoveAttributes,
    ClipLink,
    ClipUnlink,
    ClipFadeToPlayhead(ClipsAnswer),
    ClipBatchFades(BatchFadesAnswer),
    ClipNormalize(NormalizeAnswer),
    AdjustmentAdd(PlacedClipTrackAnswer),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompoundPathAnswer {
    pub name: String,
    pub fps: Rational,
    pub start_tc: String,
    pub path: Vec<BreadcrumbAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompoundCloseAnswer {
    pub open: Option<TimelineId>,
    pub name: Option<String>,
    pub path: Vec<BreadcrumbAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompoundSetAnswer {
    pub name: String,
    pub start_tc: String,
    pub frames: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedClipsAnswer {
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<ClipId>,
}

impl PlacedClipsAnswer {
    pub fn of(ids: Vec<ClipId>) -> Self {
        let clip = ids.first().copied();
        let clips = if ids.len() > 1 { ids } else { Vec::new() };
        Self { clip, clips }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartInsertAnswer {
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<ClipId>,
    pub at: i64,
}

impl SmartInsertAnswer {
    pub fn of(ids: Vec<ClipId>, at: i64) -> Self {
        let placed = PlacedClipsAnswer::of(ids);
        Self {
            clip: placed.clip,
            clips: placed.clips,
            at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaceOnTopAnswer {
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<ClipId>,
    pub track: Option<TrackId>,
}

impl PlaceOnTopAnswer {
    pub fn of(ids: Vec<ClipId>, track: Option<TrackId>) -> Self {
        let placed = PlacedClipsAnswer::of(ids);
        Self {
            clip: placed.clip,
            clips: placed.clips,
            track,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedEditAnswer {
    pub clip: ClipId,
    pub track: TrackId,
    pub reference: ClipId,
    pub playhead: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitAnswer {
    pub created: Vec<ClipId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinedAnswer {
    pub joined: Vec<ClipId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MadeTransitionAnswer {
    pub id: TransitionId,
    pub track: TrackId,
    pub sound: bool,
    pub cut: i64,
    pub before: i64,
    pub after: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionsAnswer {
    pub transitions: Vec<MadeTransitionAnswer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionAnswer {
    pub transition: MadeTransitionAnswer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedTransitionsAnswer {
    pub removed: Vec<TransitionId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayheadAnswer {
    pub playhead: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackAnswer {
    pub track: TrackId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TracksAnswer {
    pub tracks: Vec<TrackId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeAddAnswer {
    pub take: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipsWarningsAnswer {
    pub clips: Vec<ClipId>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedSilencePart {
    pub clip: ClipId,
    pub start: i64,
    pub end: i64,
    pub start_tc: String,
    pub end_tc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RippleDeleteSilenceAnswer {
    pub removed: Vec<RemovedSilencePart>,
    pub frames: i64,
    pub cross_fades: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RippleDeleteWordsAnswer {
    pub removed: Vec<FrameRange>,
    pub frames: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectedSceneCut {
    pub clip: ClipId,
    pub frame: i64,
    pub tc: String,
    pub score: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectSceneCutsAnswer {
    pub cuts: Vec<DetectedSceneCut>,
    pub created: Vec<ClipId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipIdAnswer {
    pub clip: ClipId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopiedClipsAnswer {
    pub clips: Vec<TrackClip>,
    pub fps: Rational,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compounds: Vec<NamedCompound>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopiedCuesAnswer {
    pub cues: Vec<TrackCue>,
    pub fps: Rational,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CopiedAnswer {
    Clips(CopiedClipsAnswer),
    Cues(CopiedCuesAnswer),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutClipsAnswer {
    pub clips: Vec<TrackClip>,
    pub fps: Rational,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compounds: Vec<NamedCompound>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playhead: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CutAnswer {
    Clips(CutClipsAnswer),
    Cues(CopiedCuesAnswer),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PasteAnswer {
    Clips { clips: Vec<ClipId> },
    Cues { cues: Vec<CueId> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchFadeSkippedAnswer {
    pub clip: ClipId,
    pub fade: FadeEnd,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchFadesAnswer {
    pub faded: Vec<ClipId>,
    pub cross_faded: Vec<TransitionId>,
    pub skipped: Vec<BatchFadeSkippedAnswer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormalizedClipAnswer {
    pub clip: ClipId,
    pub level: Option<f64>,
    pub from_db: f64,
    pub gain_db: f64,
    pub held: bool,
    pub limited: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalizeAnswer {
    pub target: f64,
    pub peak_limit: Option<f64>,
    pub clips: Vec<NormalizedClipAnswer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedClipTrackAnswer {
    pub clip: ClipId,
    pub track: TrackId,
}

pub fn is_edit_method(method: &str) -> bool {
    matches!(
        method,
        "compound.open"
            | "compound.close"
            | "compound.set"
            | "edit.append"
            | "edit.smart_insert"
            | "edit.insert"
            | "edit.fit_to_fill"
            | "edit.replace_clip"
            | "edit.overwrite"
            | "edit.ripple_overwrite"
            | "edit.place_on_top"
            | "edit.close_up"
            | "edit.source_overwrite"
            | "edit.split"
            | "edit.join"
            | "edit.dissolve"
            | "edit.transition"
            | "edit.remove_transition"
            | "edit.delete"
            | "edit.delete_range"
            | "edit.delete_ranges"
            | "edit.close_gap"
            | "edit.ripple_gap"
            | "edit.delete_gaps"
            | "edit.move"
            | "edit.nudge"
            | "edit.replace"
            | "edit.raise"
            | "edit.flatten_layers"
            | "edit.trim"
            | "edit.roll"
            | "edit.slip"
            | "take.create"
            | "take.add"
            | "take.select"
            | "take.remove"
            | "take.slip"
            | "take.ripple"
            | "take.finalize"
            | "edit.compound"
            | "edit.compound_range"
            | "edit.decompose"
            | "edit.slide"
            | "edit.ripple_delete_silence"
            | "edit.ripple_delete_words"
            | "edit.detect_scene_cuts"
            | "edit.audio_roll"
            | "edit.resync"
            | "edit.trim_to_playhead"
            | "edit.roll_to_playhead"
            | "edit.change_duration"
            | "edit.change_speed"
            | "edit.rate_stretch"
            | "speed.set"
            | "speed.freeze"
            | "speed.reverse"
            | "speed.ease"
            | "speed.move"
            | "speed.clear"
            | "edit.copy"
            | "edit.copy_ranges"
            | "edit.cut"
            | "edit.paste"
            | "insert.add"
            | "insert.set"
            | "insert.remove"
            | "insert.move"
            | "clip.set"
            | "clip.paste_attributes"
            | "clip.remove_attributes"
            | "clip.link"
            | "clip.unlink"
            | "clip.fade_to_playhead"
            | "clip.batch_fades"
            | "clip.normalize"
            | "adjustment.add"
    )
}

impl EditAnswer {
    pub fn is_null(&self) -> bool {
        matches!(
            self,
            Self::EditRippleGap
                | Self::EditMove
                | Self::EditNudge
                | Self::EditReplace
                | Self::EditTrim
                | Self::EditRoll
                | Self::EditSlip
                | Self::TakeCreate
                | Self::TakeSelect
                | Self::TakeRemove
                | Self::TakeSlip
                | Self::TakeRipple
                | Self::TakeFinalize
                | Self::EditSlide
                | Self::EditAudioRoll
                | Self::EditRollToPlayhead
                | Self::EditChangeDuration
                | Self::EditChangeSpeed
                | Self::EditRateStretch
                | Self::SpeedSet
                | Self::SpeedFreeze
                | Self::SpeedReverse
                | Self::SpeedEase
                | Self::SpeedMove
                | Self::SpeedClear
                | Self::InsertAdd
                | Self::InsertSet
                | Self::InsertRemove
                | Self::InsertMove
                | Self::ClipSet
                | Self::ClipPasteAttributes
                | Self::ClipRemoveAttributes
                | Self::ClipLink
                | Self::ClipUnlink
                | Self::EditDelete(None)
                | Self::EditDeleteRange(None)
                | Self::EditDeleteRanges(None)
                | Self::EditCloseGap(None)
                | Self::EditDeleteGaps(None)
                | Self::EditTrimToPlayhead(None)
        )
    }

    pub fn warning_messages(&self) -> &[String] {
        match self {
            Self::EditCompound(a) | Self::EditCompoundRange(a) | Self::EditDecompose(a) => {
                &a.warnings
            }
            _ => &[],
        }
    }
}
