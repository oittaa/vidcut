use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    AlbumId, CopiedNode, EffectType, Grade, GradeKeyKind, GradeWindow, MediaId, PrinterColor,
    StillId, TrackWay, VersionKind, WindowFind, WindowKind,
};
use vidcut_project::time::{Rational, TimeSpec};

use crate::OneOrMany;
use crate::types::{
    ClipRef, GradeAdd, GradeChange, GradeGroupTarget, GradeKeysTarget, GradeMaskTarget,
    GradeNodeChange, GradePalette, GradeTarget, GradeTargets, GradeWindowChange,
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeSet {
    #[serde(flatten)]
    pub target: GradeTargets,
    /// The number of the node, from 1. Left out: node 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u32>,
    /// The time whose keyframe changes. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// Make this change and the newest undo step one undo step. That step
    /// must be one `grade.set` of the same client with the same target,
    /// `node` and `at`, and it must hold all the values that this change
    /// gives. `at` must be given in frames, and the clips by their ids.
    /// Else this change is a step of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub join: bool,
    #[serde(flatten)]
    pub node_change: Box<GradeNodeChange>,
    #[serde(flatten)]
    pub change: Box<GradeChange>,
}

impl GradeSet {
    pub fn is_fixed(&self) -> bool {
        let by_id = |c: &ClipRef| matches!(c, ClipRef::Id(_));
        let target = match &self.target.clips {
            Some(OneOrMany::One(c)) => by_id(c),
            Some(OneOrMany::Many(all)) => all.iter().all(by_id),
            None => self.target.timeline,
        };
        target && matches!(self.at, Some(TimeSpec::Frames(_)))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeClear {
    #[serde(flatten)]
    pub target: GradeTargets,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_nodes: bool,
    /// Reset All Node Stack Layers: each layer of the clip grade goes
    /// back to one corrector at its usual values, with no keyframes.
    /// Not with `timeline`, `node`, `keep_nodes` or `layer`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_layers: bool,
    /// With `node`: only the values of this palette go back. Left out:
    /// all of them. `sizing` takes no `node`: the Input Sizing of the
    /// clips goes back to its usual values, at the keyframe on or before
    /// `at` when it has keyframes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<GradePalette>,
    /// With `node`, in place of `palette`: only the Auto Color tool of
    /// the corrector goes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_color: bool,
    /// The time whose keyframe goes back. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradePrinter {
    #[serde(flatten)]
    pub target: GradeTargets,
    /// The number of the corrector, from 1. Left out: node 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u32>,
    /// The time whose keyframe changes. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// The channels that move.
    pub color: PrinterColor,
    /// The points: 1 or -1 for a full point, 0.5 for a half point, 0.25
    /// for a quarter point.
    pub points: f64,
}

impl GradePrinter {
    pub fn new(color: PrinterColor, points: f64) -> Self {
        Self {
            target: GradeTargets::default(),
            node: None,
            at: None,
            color,
            points,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeQualifierPick {
    #[serde(flatten)]
    pub target: GradeGroupTarget,
    /// The number of the corrector, from 1. Left out: node 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u32>,
    /// The frame that the picker reads, and whose keyframe changes.
    /// Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// One pixel, `[x, y]`, from 0 to 1 across and down the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f64; 2]>,
    /// A drag stroke of `[x, y]` points, each from 0 to 1 across and
    /// down the frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<[f64; 2]>,
    /// How the picked pixels change the qualifier: `pick`, `add`,
    /// `subtract`, `add_soft` or `subtract_soft`. Left out: `pick`.
    #[serde(default)]
    pub op: vidcut_project::model::QualifierPickOp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeNodeAdd {
    #[serde(flatten)]
    pub target: GradeTarget,
    pub add: GradeAdd,
    /// The node it goes beside: for `serial`, `before`, `parallel`,
    /// `layer`, `outside`, `splitter_combiner` and `matte`. A `serial` in a
    /// grade with no node takes no `node`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u32>,
    /// Its place in the node editor, for `corrector`, `key_mixer`,
    /// `splitter`, `combiner` and a `matte` with no `node`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f64; 2]>,
    /// The first window of this kind of the new corrector is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowKind>,
    /// The pool item of the file of the new node, for `matte`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matte: Option<MediaId>,
    /// An effect placed in the new corrector at its usual values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<EffectType>,
}

impl GradeNodeAdd {
    pub fn new(add: GradeAdd) -> Self {
        Self {
            target: GradeTarget::default(),
            add,
            node: None,
            place: None,
            window: None,
            matte: None,
            effect: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeConnect {
    #[serde(flatten)]
    pub target: GradeTarget,
    pub node: u32,
    /// The input of `node`, from 0. Left out: input 0 of a corrector or
    /// of the output, and a new input of a mixer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u32>,
    /// The link leaves the key output of `from`, not its RGB output.
    /// Needs `from`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub key: bool,
    /// The RGB output of the splitter `from`: 0 red, 1 green, 2 blue.
    /// With `key`, the key output of the matte node `from`: 0 alpha, 1
    /// red, 2 green, 3 blue. Left out: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<u8>,
}

impl GradeConnect {
    pub fn new(node: u32) -> Self {
        Self {
            target: GradeTarget::default(),
            node,
            input: None,
            from: None,
            key: false,
            output: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeApply {
    /// The clip that gives its grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ClipRef>,
    /// 1 or 2: the clip at the playhead takes the grade of the clip one
    /// or two places before it in the Thumbnail timeline (Apply Grade
    /// From One Clip Prior, Apply Grade From Two Clips Prior). Not with
    /// `clips`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior: Option<u32>,
    /// A whole clip grade, as `grade.copy` without `node` gives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// The frame rate that `grade` counts its frames at, as `grade.copy`
    /// returns it. Default: the rate of the timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<Rational>,
    /// The clips that take the grade. Left out: the clip of the
    /// Thumbnail timeline at the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clips: Option<OneOrMany<ClipRef>>,
    /// The target grade level when restoring a grade directly. Left
    /// out: `clip`.
    #[serde(default)]
    pub level: GradeLevel,
    /// Replace the target grade without preserving nodes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeRipple {
    /// The clip whose corrector changed.
    pub clip: ClipRef,
    /// The node stack layer of the grades, from 1 to the project's
    /// `node_stack_layers` count. Left out: layer 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<usize>,
    pub node: u32,
    /// The settings of the corrector before the changes, as
    /// `grade.copy` gives them.
    pub before: CopiedNode,
    /// The frame rate that `before` counts its frames at, as `grade.copy`
    /// returns it. Default: the rate of the timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<Rational>,
    /// The clips that take the changes. Not with `group`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clips: Option<OneOrMany<ClipRef>>,
    /// Ripple to every other clip in the active clip's color group
    /// (Ripple Node Changes to Current Group). Not with `clips`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub group: bool,
}

impl GradeRipple {
    pub fn new(clip: ClipRef, node: u32, before: CopiedNode) -> Self {
        Self {
            clip,
            layer: None,
            node,
            before,
            fps: None,
            clips: None,
            group: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeKeysAdd {
    #[serde(flatten)]
    pub target: GradeKeysTarget,
    /// The number of the corrector or the key mixer, from 1. Left out:
    /// each corrector and each key mixer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u32>,
    /// Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// Usual: `dynamic`.
    #[serde(default)]
    pub kind: GradeKeyKind,
    /// With `timeline`, in place of `at` and `kind`: Add EDL Marks on
    /// Tracks. A Static keyframe goes on each frame where a clip starts
    /// or ends on a video track, after the first frame and before the
    /// end. A node that has a keyframe on that frame keeps it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edl: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeKeysSet {
    #[serde(flatten)]
    pub target: GradeKeysTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u32>,
    /// The frames of the keyframes: source frames on a clip, timeline
    /// frames on the timeline grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<OneOrMany<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<OneOrMany<TimeSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<GradeKeyKind>,
    /// From 0 to 10, as the `start` of a keyframe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<u8>,
    /// From 0 to 10, as the `end` of a keyframe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeKeysMove {
    #[serde(flatten)]
    pub target: GradeKeysTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u32>,
    /// The frames of the keyframes: source frames on a clip, timeline
    /// frames on the timeline grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<OneOrMany<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<OneOrMany<TimeSpec>>,
    /// Timeline frames. Negative moves them earlier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<TimeSpec>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeKeysRemove {
    #[serde(flatten)]
    pub target: GradeKeysTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u32>,
    /// The frames of the keyframes: source frames on a clip, timeline
    /// frames on the timeline grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<OneOrMany<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<OneOrMany<TimeSpec>>,
    /// In place of `frames` and `at`: Delete EDL Marks on Tracks. Only
    /// the marks of `grade.keys.add` with `edl` go.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edl: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeWindowSet {
    #[serde(flatten)]
    pub target: GradeTarget,
    /// The number of the corrector, from 1.
    pub node: u32,
    /// The number of the window in the window list, from 0.
    pub window: usize,
    /// The time whose keyframe changes. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// Frame mode: change the window on `at` only. It takes the numbers
    /// of a window: `size`, `aspect`, `pan`, `tilt`, `rotate`,
    /// `opacity`, `soft`, `inside`, `outside` and `points`. A new number
    /// of `points` acts as with Frame mode off. Off: the change acts on
    /// all frames, as in Clip mode.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub frame_mode: bool,
    #[serde(flatten)]
    pub change: Box<GradeWindowChange>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeWindowPaste {
    #[serde(flatten)]
    pub target: GradeTarget,
    /// The number of the corrector, from 1.
    pub node: u32,
    /// The window that takes the copy, from 0. Needed without
    /// `append`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<usize>,
    /// The time whose keyframe takes the copy. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// Add the copy at the end of the window list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub append: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<GradeWindow>,
}

impl GradeWindowPaste {
    pub fn new(node: u32) -> Self {
        Self {
            target: GradeTarget::default(),
            node,
            window: None,
            at: None,
            append: false,
            settings: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeWindowTrackRun {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipRef>,
    /// The node stack layer of the clip grade, from 1 to the project's
    /// `node_stack_layers` count. Left out: layer 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<usize>,
    /// The number of the corrector, from 1.
    pub node: u32,
    /// The number of the window in the window list, from 0.
    pub window: usize,
    /// The frame where the run starts. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// The ways the run goes from `at`. Usual: `both`.
    #[serde(default)]
    pub way: TrackWay,
    /// The most frames that the run goes in each `way`. With 1, it
    /// tracks one frame. Without it, the run goes to the end or to the
    /// start of the clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u32>,
    /// The moves that the run finds, at least one. A move that is not
    /// in the list stays as it is on the frame where the run starts.
    /// Left out: the boxes of the Tracker palette of the vidcut window,
    /// or all five with no window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finds: Option<Vec<WindowFind>>,
}

impl GradeWindowTrackRun {
    pub fn new(node: u32, window: usize) -> Self {
        Self {
            clip: None,
            layer: None,
            node,
            window,
            at: None,
            way: TrackWay::default(),
            length: None,
            finds: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeMaskClick {
    #[serde(flatten)]
    pub target: GradeMaskTarget,
    /// The frame of the click. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// The place of the click, `[x, y]`, from 0 to 1 across and down the
    /// frame.
    pub place: [f64; 2],
    /// A negative click: it takes the part under it away from its
    /// subject. Left out: a positive click, which adds the part.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub negative: bool,
    /// The subject of the click, from 1, in place of the subject under
    /// it. One more than the last subject starts a new subject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<u32>,
    /// Download the model of the Quality when it is not on this
    /// computer, checked against its SHA-256. Without it, a missing
    /// model is an error that tells its size.
    #[serde(default)]
    pub download: bool,
}

impl GradeMaskClick {
    pub fn new(place: [f64; 2]) -> Self {
        Self {
            target: GradeMaskTarget::default(),
            at: None,
            place,
            negative: false,
            subject: None,
            download: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeMaskPaint {
    #[serde(flatten)]
    pub target: GradeMaskTarget,
    /// The frame of the stroke. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// The points of the middle line of the stroke, each `[x, y]` from 0
    /// to 1 across and down the frame. One point gives a dot, and 2048
    /// points are the most.
    pub points: Vec<[f64; 2]>,
    /// The width of the stroke, from 0 to 1, as a part of the frame
    /// width. A stroke is at least one pixel wide. The Brush Size of the
    /// palette starts at 0.0278.
    pub width: f64,
    /// A Subtract Paint Stroke. Left out: an Add Paint Stroke.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subtract: bool,
}

impl GradeMaskPaint {
    pub fn new(points: Vec<[f64; 2]>, width: f64) -> Self {
        Self {
            target: GradeMaskTarget::default(),
            at: None,
            points,
            width,
            subtract: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeMaskClear {
    #[serde(flatten)]
    pub target: GradeMaskTarget,
    /// The number of the click to delete, from 1. Left out: all the
    /// clicks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub click: Option<usize>,
    /// Delete the clicks and the paint strokes on this frame, in place
    /// of one `click`. A frame with neither is an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// With `to`: delete the clicks on the frames of the timeline from
    /// this time up to `to`, in place of `click` or `at`. A range with
    /// no click is an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<TimeSpec>,
    /// The end of the range of `from`. The click on the frame at `to`
    /// stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<TimeSpec>,
    /// Download the model of the Quality when it is not on this
    /// computer, checked against its SHA-256.
    #[serde(default)]
    pub download: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GalleryExport {
    /// Still ids (`s1`, `pg1`). Left out, exports every still of `album`
    /// (or of the open/first album).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stills: Option<OneOrMany<StillId>>,
    /// Album to export when `stills` is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumId>,
    /// Destination file path (for one still) or folder.
    pub path: PathBuf,
    /// Output format: `dpx`, `cin`, `tiff`, `jpeg`, `png`, `ppm`, `bmp`,
    /// `xpm`, `exr` or `drx` (grade only). Left out, taken from `path`'s
    /// extension or `dpx`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<vidcut_project::model::StillFormat>,
    /// Optional filename prefix when exporting to a folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Include each still's label in its filename. Left out, follows the
    /// project's `use_labels_on_still_export` setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_labels: Option<bool>,
    /// Bake the project's viewer or monitor LUT into the exported image.
    #[serde(default)]
    pub with_display_lut: bool,
}

impl GalleryExport {
    pub fn new(path: PathBuf) -> Self {
        Self {
            stills: None,
            album: None,
            path,
            format: None,
            prefix: None,
            use_labels: None,
            with_display_lut: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GalleryApply {
    /// The id of the still (`s1`).
    pub still: StillId,
    /// The clips that get the clip grade. Left out: in a running GUI,
    /// the clips selected in the Thumbnail timeline and the clip at the
    /// playhead; else the topmost clip at the playhead that takes a
    /// grade. With `current_frame`, the clip at `at`. Not with the
    /// `timeline` grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clips: Option<OneOrMany<ClipRef>>,
    /// The grade that changes. Left out: `clip`.
    #[serde(default)]
    pub grade: GradeLevel,
    /// Replace only this node stack layer from the still's matching
    /// layer (Apply Active Layer). Only with the `clip` grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<usize>,
    /// How the keyframes of the grade go to each target. Left out:
    /// the project's `apply_keys`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyframes: Option<vidcut_project::model::ApplyKeys>,
    /// With `current_frame`: the frame of the timeline that the grabbed
    /// frame goes on. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
}

impl GalleryApply {
    pub fn new(still: StillId) -> Self {
        Self {
            still,
            clips: None,
            grade: GradeLevel::default(),
            layer: None,
            keyframes: None,
            at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GalleryAppend {
    /// The id of the still (`s1`).
    pub still: StillId,
    /// The clips that get the nodes. Left out: the topmost clip at the
    /// playhead that takes a grade. Not with the `timeline` grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clips: Option<OneOrMany<ClipRef>>,
    /// The node stack layer, from 1 to the project's `node_stack_layers`
    /// count. Only with the `clip` grade. Left out: layer 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<usize>,
    /// The grade that changes. Left out: `clip`.
    #[serde(default)]
    pub grade: GradeLevel,
    /// Insert on the picture link feeding this node (`0` for the graph
    /// output) instead of appending after the output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_node: Option<u32>,
    /// Input slot on `to_node` when inserting onto a link. Left out: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_input: Option<usize>,
    /// Wrap the still's node graph into one Compound Node.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compound: bool,
}

impl GalleryAppend {
    pub fn new(still: StillId) -> Self {
        Self {
            still,
            clips: None,
            layer: None,
            grade: GradeLevel::default(),
            to_node: None,
            to_input: None,
            compound: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GradeVersionSet {
    pub clips: OneOrMany<ClipRef>,
    /// The number of the version, from 1.
    pub version: usize,
    /// The kind of the version. Left out: the kind of the version in
    /// use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<VersionKind>,
    /// Render Disabled: Commercial Workflow leaves the version out.
    /// Left out: as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_disabled: Option<bool>,
    /// Enable Flat Pass: with `video.flat_pass` `clip`, the version
    /// renders with no grade. Left out: as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flat_pass: Option<bool>,
}

impl GradeVersionSet {
    pub fn new(clips: OneOrMany<ClipRef>, version: usize) -> Self {
        Self {
            clips,
            version,
            kind: None,
            render_disabled: None,
            flat_pass: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GalleryMemoryApply {
    /// The slot of the memory, from A to Z.
    pub memory: char,
    /// The clips that get the clip grade. Left out: in a running GUI,
    /// the clips selected in the Thumbnail timeline and the clip at the
    /// playhead; else the topmost clip at the playhead that takes a
    /// grade. With `current_frame`, the clip at `at`. Not with the
    /// `timeline` grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clips: Option<OneOrMany<ClipRef>>,
    /// The grade that changes. Left out: `clip`.
    #[serde(default)]
    pub grade: GradeLevel,
    /// Replace only this node stack layer from the memory's matching
    /// layer (Apply Active Layer). Only with the `clip` grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<usize>,
    /// How the keyframes of the grade go to each target. Left out:
    /// the project's `apply_keys`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyframes: Option<vidcut_project::model::ApplyKeys>,
    /// With `current_frame`: the frame of the timeline that the grabbed
    /// frame goes on, in each clip. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
}

impl GalleryMemoryApply {
    pub fn new(memory: char) -> Self {
        Self {
            memory,
            clips: None,
            grade: GradeLevel::default(),
            layer: None,
            keyframes: None,
            at: None,
        }
    }
}
