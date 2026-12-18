use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_project::model::{
    ClipId, CueId, NamedCompound, TimelineId, TrackClip, TrackCue, TrackId, TransitionId,
};
use vidcut_project::sound_sets::FadeEnd;
use vidcut_project::time::Rational;

use crate::FrameRange;

use super::{BreadcrumbAnswer, ClipsAnswer, TrackNames, json_err};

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

    pub fn first_and_rest(&self) -> Value {
        let mut v = json!({
            "clip": self.clip.map_or(json!(""), |id| json!(id))
        });
        if self.clips.len() > 1 {
            v["clips"] = json!(self.clips);
        }
        v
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

    fn to_json(&self) -> Value {
        let mut v = json!({
            "clip": self.clip.map_or(json!(""), |id| json!(id)),
            "at": self.at,
        });
        if self.clips.len() > 1 {
            v["clips"] = json!(self.clips);
        }
        v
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

    fn to_json(&self, names: Option<&TrackNames>) -> Value {
        let track = match (self.track, names) {
            (Some(id), Some(names)) => json!(names.track_name(id)),
            (Some(id), None) => json!(id),
            (None, _) => Value::Null,
        };
        let mut v = json!({
            "clip": self.clip.map_or(json!(""), |id| json!(id)),
            "track": track,
        });
        if self.clips.len() > 1 {
            v["clips"] = json!(self.clips);
        }
        v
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

fn to_value<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or_default()
}

fn made_public_json(m: &MadeTransitionAnswer, names: &TrackNames) -> Value {
    json!({
        "id": m.id,
        "track": names.track_name(m.track),
        "sound": m.sound,
        "cut": m.cut,
        "before": m.before,
        "after": m.after,
    })
}

fn placed_edit_public_json(a: &PlacedEditAnswer, names: &TrackNames) -> Value {
    json!({
        "clip": a.clip,
        "track": names.track_name(a.track),
        "reference": a.reference,
        "playhead": a.playhead,
    })
}

pub(crate) fn is_edit_method(method: &str) -> bool {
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

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::CompoundOpen(a) => to_value(a),
            Self::CompoundClose(a) => to_value(a),
            Self::CompoundSet(a) => to_value(a),
            Self::EditAppend(a)
            | Self::EditInsert(a)
            | Self::EditFitToFill(a)
            | Self::EditReplaceClip(a)
            | Self::EditOverwrite(a)
            | Self::EditRippleOverwrite(a) => a.first_and_rest(),
            Self::EditSmartInsert(a) => a.to_json(),
            Self::EditPlaceOnTop(a) => a.to_json(None),
            Self::EditCloseUp(Some(a)) | Self::EditSourceOverwrite(a) => to_value(a),
            Self::EditCloseUp(None) => json!({}),
            Self::EditSplit(a) => to_value(a),
            Self::EditJoin(a) => to_value(a),
            Self::EditDissolve(a) => to_value(a),
            Self::EditTransition(a) => to_value(a),
            Self::EditRemoveTransition(a) => to_value(a),
            Self::EditDelete(Some(a))
            | Self::EditDeleteRange(Some(a))
            | Self::EditDeleteRanges(Some(a))
            | Self::EditCloseGap(Some(a))
            | Self::EditDeleteGaps(Some(a))
            | Self::EditTrimToPlayhead(Some(a)) => to_value(a),
            Self::EditDelete(None)
            | Self::EditDeleteRange(None)
            | Self::EditDeleteRanges(None)
            | Self::EditCloseGap(None)
            | Self::EditDeleteGaps(None)
            | Self::EditTrimToPlayhead(None)
            | Self::EditRippleGap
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
            | Self::ClipUnlink => Value::Null,
            Self::EditRaise(a) => to_value(a),
            Self::EditFlattenLayers(a) => to_value(a),
            Self::TakeAdd(a) => to_value(a),
            Self::EditCompound(a) | Self::EditCompoundRange(a) | Self::EditDecompose(a) => {
                to_value(a)
            }
            Self::EditRippleDeleteSilence(a) => to_value(a),
            Self::EditRippleDeleteWords(a) => to_value(a),
            Self::EditDetectSceneCuts(a) => to_value(a),
            Self::EditResync(a) => to_value(a),
            Self::EditCopy(a) => to_value(a),
            Self::EditCopyRanges(a) => to_value(a),
            Self::EditCut(a) => to_value(a),
            Self::EditPaste(a) => to_value(a),
            Self::ClipFadeToPlayhead(a) => to_value(a),
            Self::ClipBatchFades(a) => to_value(a),
            Self::ClipNormalize(a) => to_value(a),
            Self::AdjustmentAdd(a) => to_value(a),
        }
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::EditPlaceOnTop(a) => a.to_json(Some(names)),
            Self::EditCloseUp(Some(a)) | Self::EditSourceOverwrite(a) => {
                placed_edit_public_json(a, names)
            }
            Self::EditDissolve(a) => json!({
                "transitions": a.transitions.iter().map(|m| made_public_json(m, names)).collect::<Vec<_>>()
            }),
            Self::EditTransition(a) => json!({
                "transition": made_public_json(&a.transition, names)
            }),
            Self::EditRaise(a) => json!({
                "track": names.track_name(a.track)
            }),
            Self::EditFlattenLayers(a) => json!({
                "tracks": a.tracks.iter().map(|id| names.track_name(*id)).collect::<Vec<_>>()
            }),
            Self::AdjustmentAdd(a) => json!({
                "clip": a.clip,
                "track": names.track_name(a.track),
            }),
            other => other.to_ipc_json(),
        }
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        let parse_placed = |v: Value| -> Result<PlacedClipsAnswer> {
            let clip = match v.get("clip") {
                Some(Value::String(s)) if s.is_empty() => None,
                Some(x) => serde_json::from_value(x.clone()).map_err(json_err)?,
                None => None,
            };
            let clips = match v.get("clips") {
                Some(x) => serde_json::from_value(x.clone()).map_err(json_err)?,
                None => Vec::new(),
            };
            Ok(PlacedClipsAnswer { clip, clips })
        };
        let parse_playhead = |v: Value| -> Result<Option<PlayheadAnswer>> {
            if v.is_null() {
                Ok(None)
            } else {
                serde_json::from_value(v).map(Some).map_err(json_err)
            }
        };
        Ok(match method {
            "compound.open" => {
                Self::CompoundOpen(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "compound.close" => {
                Self::CompoundClose(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "compound.set" => Self::CompoundSet(serde_json::from_value(value).map_err(json_err)?),
            "edit.append" => Self::EditAppend(parse_placed(value)?),
            "edit.smart_insert" => {
                let at = serde_json::from_value(value["at"].clone()).map_err(json_err)?;
                let placed = parse_placed(value)?;
                Self::EditSmartInsert(SmartInsertAnswer {
                    clip: placed.clip,
                    clips: placed.clips,
                    at,
                })
            }
            "edit.insert" => Self::EditInsert(parse_placed(value)?),
            "edit.fit_to_fill" => Self::EditFitToFill(parse_placed(value)?),
            "edit.replace_clip" => Self::EditReplaceClip(parse_placed(value)?),
            "edit.overwrite" => Self::EditOverwrite(parse_placed(value)?),
            "edit.ripple_overwrite" => Self::EditRippleOverwrite(parse_placed(value)?),
            "edit.place_on_top" => {
                let track = match value.get("track") {
                    Some(Value::Null) | None => None,
                    Some(x) => Some(serde_json::from_value(x.clone()).map_err(json_err)?),
                };
                let placed = parse_placed(value)?;
                Self::EditPlaceOnTop(PlaceOnTopAnswer {
                    clip: placed.clip,
                    clips: placed.clips,
                    track,
                })
            }
            "edit.close_up" => {
                let empty = value.as_object().is_some_and(serde_json::Map::is_empty);
                if empty {
                    Self::EditCloseUp(None)
                } else {
                    Self::EditCloseUp(Some(serde_json::from_value(value).map_err(json_err)?))
                }
            }
            "edit.source_overwrite" => {
                Self::EditSourceOverwrite(serde_json::from_value(value).map_err(json_err)?)
            }
            "edit.split" => Self::EditSplit(serde_json::from_value(value).map_err(json_err)?),
            "edit.join" => Self::EditJoin(serde_json::from_value(value).map_err(json_err)?),
            "edit.dissolve" => Self::EditDissolve(serde_json::from_value(value).map_err(json_err)?),
            "edit.transition" => {
                Self::EditTransition(serde_json::from_value(value).map_err(json_err)?)
            }
            "edit.remove_transition" => {
                Self::EditRemoveTransition(serde_json::from_value(value).map_err(json_err)?)
            }
            "edit.delete" => Self::EditDelete(parse_playhead(value)?),
            "edit.delete_range" => Self::EditDeleteRange(parse_playhead(value)?),
            "edit.delete_ranges" => Self::EditDeleteRanges(parse_playhead(value)?),
            "edit.close_gap" => Self::EditCloseGap(parse_playhead(value)?),
            "edit.ripple_gap" => Self::EditRippleGap,
            "edit.delete_gaps" => Self::EditDeleteGaps(parse_playhead(value)?),
            "edit.move" => Self::EditMove,
            "edit.nudge" => Self::EditNudge,
            "edit.replace" => Self::EditReplace,
            "edit.raise" => Self::EditRaise(serde_json::from_value(value).map_err(json_err)?),
            "edit.flatten_layers" => {
                Self::EditFlattenLayers(serde_json::from_value(value).map_err(json_err)?)
            }
            "edit.trim" => Self::EditTrim,
            "edit.roll" => Self::EditRoll,
            "edit.slip" => Self::EditSlip,
            "take.create" => Self::TakeCreate,
            "take.add" => Self::TakeAdd(serde_json::from_value(value).map_err(json_err)?),
            "take.select" => Self::TakeSelect,
            "take.remove" => Self::TakeRemove,
            "take.slip" => Self::TakeSlip,
            "take.ripple" => Self::TakeRipple,
            "take.finalize" => Self::TakeFinalize,
            "edit.compound" => Self::EditCompound(serde_json::from_value(value).map_err(json_err)?),
            "edit.compound_range" => {
                Self::EditCompoundRange(serde_json::from_value(value).map_err(json_err)?)
            }
            "edit.decompose" => {
                Self::EditDecompose(serde_json::from_value(value).map_err(json_err)?)
            }
            "edit.slide" => Self::EditSlide,
            "edit.ripple_delete_silence" => {
                Self::EditRippleDeleteSilence(serde_json::from_value(value).map_err(json_err)?)
            }
            "edit.ripple_delete_words" => {
                Self::EditRippleDeleteWords(serde_json::from_value(value).map_err(json_err)?)
            }
            "edit.detect_scene_cuts" => {
                Self::EditDetectSceneCuts(serde_json::from_value(value).map_err(json_err)?)
            }
            "edit.audio_roll" => Self::EditAudioRoll,
            "edit.resync" => Self::EditResync(serde_json::from_value(value).map_err(json_err)?),
            "edit.trim_to_playhead" => Self::EditTrimToPlayhead(parse_playhead(value)?),
            "edit.roll_to_playhead" => Self::EditRollToPlayhead,
            "edit.change_duration" => Self::EditChangeDuration,
            "edit.change_speed" => Self::EditChangeSpeed,
            "edit.rate_stretch" => Self::EditRateStretch,
            "speed.set" => Self::SpeedSet,
            "speed.freeze" => Self::SpeedFreeze,
            "speed.reverse" => Self::SpeedReverse,
            "speed.ease" => Self::SpeedEase,
            "speed.move" => Self::SpeedMove,
            "speed.clear" => Self::SpeedClear,
            "edit.copy" => {
                Self::EditCopy(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "edit.copy_ranges" => {
                Self::EditCopyRanges(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "edit.cut" => Self::EditCut(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "edit.paste" => Self::EditPaste(serde_json::from_value(value).map_err(json_err)?),
            "insert.add" => Self::InsertAdd,
            "insert.set" => Self::InsertSet,
            "insert.remove" => Self::InsertRemove,
            "insert.move" => Self::InsertMove,
            "clip.set" => Self::ClipSet,
            "clip.paste_attributes" => Self::ClipPasteAttributes,
            "clip.remove_attributes" => Self::ClipRemoveAttributes,
            "clip.link" => Self::ClipLink,
            "clip.unlink" => Self::ClipUnlink,
            "clip.fade_to_playhead" => {
                Self::ClipFadeToPlayhead(serde_json::from_value(value).map_err(json_err)?)
            }
            "clip.batch_fades" => {
                Self::ClipBatchFades(serde_json::from_value(value).map_err(json_err)?)
            }
            "clip.normalize" => {
                Self::ClipNormalize(serde_json::from_value(value).map_err(json_err)?)
            }
            "adjustment.add" => {
                Self::AdjustmentAdd(serde_json::from_value(value).map_err(json_err)?)
            }
            other => {
                return Err(vidcut_base::Error::internal(format!(
                    "unknown edit answer for {other}"
                )));
            }
        })
    }
}
