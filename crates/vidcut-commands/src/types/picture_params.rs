use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::{
    Ease, EffectValue, FindModel, GeneratorKind, Handle, KeyParam, KeySkew, KeyValue, Node,
    PathBend, PathSample, StabilizeMode, Subject, TitleAlign, TitleAnchor, TitleAnimation,
    TitleKind, TitleStyle, TrackWay,
};
use vidcut_project::patch::given;
use vidcut_project::speech::{ReframeBox, ReframeMode};
use vidcut_project::time::TimeSpec;

use crate::OneOrMany;
use crate::types::{
    ClipRef, GeneratorSettings, HolderRef, KeyPicks, KeyScale, KeyframesPick, TrackRef,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct KeyframesAdd {
    pub clips: OneOrMany<HolderRef>,
    #[serde(default)]
    pub param: KeyParam,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    /// The value at the keyframe. A number for volume (dB, from -100
    /// to 30), rotation (degrees), pitch and yaw (from -1.5 to 1.5), a
    /// crop side (a fraction), crop softness (from -100 to 100), opacity
    /// (from 0 to 1) and a gradient's center (from -1 to 1). For
    /// position, zoom and the anchor point, two numbers, x then y, or one
    /// number for both axes of zoom. For a value of an effect, a number
    /// in the range that `effects.set` takes.
    #[serde(default)]
    pub value: Option<KeyValue>,
    #[serde(default)]
    pub ease: Option<Ease>,
}

impl KeyframesAdd {
    pub fn new(clips: OneOrMany<HolderRef>) -> Self {
        Self {
            clips,
            param: KeyParam::default(),
            at: None,
            value: None,
            ease: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct KeyframesSet {
    #[serde(flatten)]
    pub target: KeyframesPick,
    /// The new value. A number, or two numbers for position, zoom and
    /// the anchor point.
    #[serde(default)]
    pub value: Option<KeyValue>,
    /// Added to each value. A number, or two numbers for position,
    /// zoom and the anchor point. Volume stops at -100 and +30 dB. A
    /// picture value stops at its own limits.
    #[serde(default)]
    pub by: Option<KeyValue>,
    /// Sets the handles: flat, a third of the way to the keyframe
    /// before (In) and after (Out). `linear` takes them off. On a title's
    /// position they are points: Out is an eighth of the way from the
    /// keyframe before to the one after, In the opposite. An ease replaces
    /// the old handles of that keyframe. A scroll's position takes none.
    #[serde(default)]
    pub ease: Option<Ease>,
    /// With `ease`: `false` turns both handles of a keyframe between two
    /// others parallel to the line through those two. A point value and
    /// a title's position keep flat handles. Usual: `true`.
    #[serde(default)]
    pub flat: Option<bool>,
    /// Smooth handles on a position keyframe of a clip, on X and on Y,
    /// as on a motion path. Each reaches a quarter of the shorter gap
    /// to a keyframe beside it. Between two keyframes, Out changes the
    /// value by an eighth of the change from the one before to the one
    /// after, and In the opposite. A first keyframe takes only Out, a
    /// quarter of the change to the next. A last keyframe takes only
    /// In, a quarter of the change from the one before. `ease: linear`
    /// takes them off.
    #[serde(default)]
    pub smooth: bool,
    /// The In handle: `frames` (at most 0) and `value` (dB) from the
    /// keyframe. Null takes it off.
    #[serde(
        rename = "in",
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub in_handle: Option<Option<Handle>>,
    /// The Out handle: `frames` (at least 0) and `value` (dB) from the
    /// keyframe. Null takes it off.
    #[serde(
        rename = "out",
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub out_handle: Option<Option<Handle>>,
}

impl KeyframesSet {
    pub fn new(target: KeyframesPick) -> Self {
        Self {
            target,
            value: None,
            by: None,
            ease: None,
            flat: None,
            smooth: false,
            in_handle: None,
            out_handle: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct KeyframesScale {
    pub clip: HolderRef,
    #[serde(default)]
    pub keys: Option<Vec<KeyPicks>>,
    #[serde(default)]
    pub time: Option<KeyScale>,
    #[serde(default)]
    pub value: Option<KeyScale>,
    #[serde(default)]
    pub skew: Option<KeySkew>,
}

impl KeyframesScale {
    pub fn new(clip: HolderRef) -> Self {
        Self {
            clip,
            keys: None,
            time: None,
            value: None,
            skew: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct TitlesAdd {
    /// Its lines, separated by a line break: two at most for a lower
    /// third. `<b>`, `<i>`, `<u>`, `<o>`, `<s>`, `<sup>`, `<sub>` and
    /// `<font color="…" face="…"
    /// size="…">` style words apart; `&lt;`, `&gt;` and `&amp;` stand for
    /// `<`, `>` and `&`.
    pub text: String,
    /// `text` (the default), `lower_third` or `scroll`.
    #[serde(default)]
    pub kind: Option<TitleKind>,
    /// How it lines up: `left`, `middle` or `right` (a `text` title's
    /// default middle, the others' left). On a `text` title, this sets
    /// each line in the block, which is as wide as its widest line.
    #[serde(default)]
    pub align: Option<TitleAlign>,
    /// The point that goes to its `position`: `top_left`, `top`,
    /// `top_right`, `left`, `middle`, `right`, `bottom_left`, `bottom` or
    /// `bottom_right`. On a `text` title, a point of its block. On a lower
    /// third, a point of its lower line. On a scroll, a point of a text box
    /// as wide as the picture. Default: `middle`, and on a lower third the
    /// end of the line's top edge by `align`.
    #[serde(default)]
    pub anchor: Option<TitleAnchor>,
    /// Its look: `font` (a family name), `size` (the text height as a
    /// fraction of the picture height, from 1/1080 to 4096/1080), `color`
    /// (`#rrggbb`, `#rgb` or a name such as `yellow`), `line_spacing`
    /// (pixels of the timeline added below each line, from -4096 to
    /// 4096), `tracking` (space after each letter, from -4096 to 4096, a
    /// unit being 1/100 of the width of the font's letter X, and 1/200
    /// below 0), `case` (`mixed`,
    /// `upper`, `lower`, `small` or `title`), `outline` (a
    /// color, a `size` in pixels of the timeline from 0 to 16, `0`
    /// drawing none, and `outside`, true to leave the letters whole),
    /// `background` (a color and an `opacity`
    /// from 0 to 1, a box behind the whole text) and `shadow` (a
    /// `color`, an `opacity` from 0 to 1, an `offset` `[x, y]` right and
    /// down as fractions of the picture, each from -4 to 4, and a `blur`
    /// from 1 to 100). In `background` or `shadow`, `off` true draws none
    /// and keeps the values. A field left out keeps the usual look.
    #[serde(default)]
    pub style: Option<TitleStyle>,
    /// Where it goes, `[x, y]` as fractions of the picture from its top
    /// left, from -4 to 4 across and from -3 to 5 down: the `anchor` of a
    /// `text` title or of a lower third's lower line. Default: the kind's
    /// usual place.
    #[serde(default)]
    pub position: Option<[f64; 2]>,
    /// How much larger its text is drawn, from 1/4 to 4: one number for
    /// both ways, or `[x, y]` across and down. Default: 1.
    #[serde(default)]
    pub zoom: Option<OneOrMany<f64>>,
    /// Degrees turned counterclockwise. Default: 0.
    #[serde(default)]
    pub rotation: Option<f64>,
    /// The opacity of the clip's Composite, from 0 to 1. Default: 1.
    #[serde(default)]
    pub opacity: Option<f64>,
    /// A title look's name, built in or yours (`looks.list`): the title
    /// starts from its kind, align, style, place, zoom, rotation, opacity
    /// and animations, and the fields given go on top.
    #[serde(default)]
    pub look: Option<String>,
    /// How it comes in: a `motion` (`fade`, `slide_left`, `slide_right`,
    /// `slide_up`, `slide_down`, `zoom`, `words` or `letters`) and its length
    /// in `seconds`, from 0.01 to 60 (default: 0.5). A trim of the clip keeps
    /// it at the first frame. Not on a scroll. Default: none.
    #[serde(default)]
    pub animation_in: Option<TitleAnimation>,
    /// How it goes out, as `animation_in`, up to the last frame of the clip.
    #[serde(default)]
    pub animation_out: Option<TitleAnimation>,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    #[serde(default)]
    pub duration: Option<TimeSpec>,
    #[serde(default)]
    pub track: Option<TrackRef>,
    /// On V1 past its end, the clip goes at `at`, and the gap before it
    /// stays, as on the Edit page. Without it, Ripple On puts the clip at
    /// the end of V1.
    #[serde(default)]
    pub gap: bool,
}

impl TitlesAdd {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: None,
            align: None,
            anchor: None,
            style: None,
            position: None,
            zoom: None,
            rotation: None,
            opacity: None,
            look: None,
            animation_in: None,
            animation_out: None,
            at: None,
            duration: None,
            track: None,
            gap: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GeneratorsAdd {
    /// `solid_color`: one color over the whole picture.
    /// `four_color_gradient`: four colors that mix from the corners.
    /// `10_step`: eleven grey bars. `100mv_steps`: eight grey steps.
    /// `grey_scale`: a grey ramp. `ycbcr_ramp`: a ramp in each channel.
    /// `ebu_color_bar`: eight bars. `smpte_color_bar`: bars, a ramp and
    /// patches. `bt2111_hlg_narrow`, `bt2111_pq_full` and
    /// `bt2111_pq_narrow`: the BT.2111 bars in those code values.
    /// `window`: a white box on black.
    pub kind: GeneratorKind,
    #[serde(flatten)]
    pub settings: GeneratorSettings,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    #[serde(default)]
    pub duration: Option<TimeSpec>,
    #[serde(default)]
    pub track: Option<TrackRef>,
    /// On V1 past its end, the clip goes at `at`, and the gap before it
    /// stays, as on the Edit page. Without it, Ripple On puts the clip at
    /// the end of V1.
    #[serde(default)]
    pub gap: bool,
}

impl GeneratorsAdd {
    pub fn new(kind: GeneratorKind) -> Self {
        Self {
            kind,
            settings: GeneratorSettings::default(),
            at: None,
            duration: None,
            track: None,
            gap: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct PictureStabilize {
    pub clip: ClipRef,
    /// The motion that the analysis finds and takes out: `perspective`,
    /// `similarity` or `translation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<StabilizeMode>,
    /// On, the picture holds the view of the first frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_lock: Option<bool>,
    /// On, the picture is zoomed so that no edge shows in the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<bool>,
    /// The share of the picture that stays in the frame at the most,
    /// from 0.25 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cropping_ratio: Option<f64>,
    /// How smooth the camera path becomes, from 0.25 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<f64>,
    /// How much of the correction the picture gets, from -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
}

impl PictureStabilize {
    pub fn new(clip: ClipRef) -> Self {
        Self {
            clip,
            mode: None,
            camera_lock: None,
            zoom: None,
            cropping_ratio: None,
            smooth: None,
            strength: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct PictureReframe {
    pub clips: OneOrMany<ClipRef>,
    /// The box around the thing to follow, on the frame `at`, as
    /// fractions of the frame from its top left. The thing is followed
    /// through the clip from there. One clip only. Left out, the move
    /// follows the part of each frame that stands out most, or the main
    /// `subject` of each shot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ReframeBox>,
    /// The frame of `reference`, inside the clip. Left out, the
    /// playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// The axes that the picture moves on: `auto`, `pan` or `tilt`.
    /// Usual: `auto`.
    #[serde(default)]
    pub mode: ReframeMode,
    /// The kind of thing to follow without `reference`: `person`,
    /// `face`, `text` or `vehicle`. The move follows the main one of
    /// each shot: the one that shows largest for the longest time. Left
    /// out, the move follows the part of each frame that stands out
    /// most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    /// The neural network that finds the `subject`: `fast`, or `slow`
    /// for `face`. Usual: `fast`.
    #[serde(default)]
    pub model: FindModel,
    /// The longer side, in pixels, of the picture that the model of the
    /// `subject` sees, from 320 to 3840. Left out, it is 640 for `face`,
    /// `person` and `vehicle`, and 960 for `text`. A larger size finds
    /// smaller things and takes more time. The picture is never larger
    /// than its source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// The seconds of the source over which the move evens out the
    /// motion of the thing, from 0 to 10. At 0 it follows each frame.
    /// Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<f64>,
    /// How far the keyframes may stray from the move, in pixels of a
    /// frame 1920 pixels on its long side, from 0.01 to 100. A larger
    /// value gives fewer keyframes. Usual: 7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<f64>,
    /// Download the model when it is not on this computer, checked
    /// against its SHA-256: with `reference` the tracking model (715
    /// kB); with `subject` the model of the subject, as `motion.find`
    /// tells; else the saliency model (15 MB). Without it, a missing
    /// model is an error that tells its size.
    #[serde(default)]
    pub download: bool,
}

impl PictureReframe {
    pub fn new(clips: OneOrMany<ClipRef>) -> Self {
        Self {
            clips,
            reference: None,
            at: None,
            mode: ReframeMode::default(),
            subject: None,
            model: FindModel::default(),
            size: None,
            smooth: None,
            tolerance: None,
            download: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct CompPaste {
    pub clip: ClipRef,
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub from: Option<ClipRef>,
    #[serde(default)]
    pub after: Option<String>,
    /// The place in the node editor for the top left of the copies,
    /// `[x, y]` in node places. Only without `after` and `replace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f64; 2]>,
    /// The node that one copy replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copy: Vec<Node>,
}

impl CompPaste {
    pub fn new(clip: ClipRef) -> Self {
        Self {
            clip,
            node: None,
            from: None,
            after: None,
            place: None,
            replace: None,
            copy: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct CompKey {
    pub clip: ClipRef,
    pub node: String,
    #[serde(default)]
    pub element: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modifier: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<u32>,
    #[serde(default)]
    pub frame: Option<i64>,
    #[serde(default)]
    pub value: Option<EffectValue>,
    #[serde(default)]
    pub ease: Option<Ease>,
}

impl CompKey {
    pub fn new(clip: ClipRef, node: impl Into<String>) -> Self {
        Self {
            clip,
            node: node.into(),
            element: None,
            modifier: None,
            pattern: None,
            frame: None,
            value: None,
            ease: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MotionSet {
    pub clip: ClipRef,
    pub node: String,
    /// The pattern of the tracker, from 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<u32>,
    /// Samples to put on their frames of the file, in the order of the
    /// frames. A sample takes the place of the sample on its frame.
    #[serde(default)]
    pub samples: Option<Vec<PathSample>>,
    /// Two frames of the file: the samples from the first to the second go,
    /// those two frames too. The area then moves in a straight line
    /// across that part.
    #[serde(default)]
    pub clear: Option<[i64; 2]>,
    /// Frames of the file whose keys go. Each tracked frame next to one of
    /// them keeps its place. Thus a frame inside a tracked part then lies
    /// halfway between the frames next to it, and stays in the part.
    #[serde(default)]
    pub remove: Option<Vec<i64>>,
    /// All the points of the path with no frame, in the order of the
    /// path. They take the place of the bends that the path has. `[]`
    /// removes them.
    #[serde(default)]
    pub bends: Option<Vec<PathBend>>,
}

impl MotionSet {
    pub fn new(clip: ClipRef, node: impl Into<String>) -> Self {
        Self {
            clip,
            node: node.into(),
            pattern: None,
            samples: None,
            clear: None,
            remove: None,
            bends: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MotionFind {
    pub clip: ClipRef,
    pub node: String,
    /// The kind of thing to find: `face`, `text`, `person` or `vehicle`.
    /// Usual: `face`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    /// The neural network that finds the things: `fast`, or `slow` for
    /// `face`. Usual: `fast`. The `slow` model of the tracker finds only
    /// faces, and the other subjects take `fast`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<FindModel>,
    /// Find again in a tracker that has patterns of this subject. Without
    /// it, such a tracker is an error. A thing that such a pattern
    /// follows gets no second pattern: its new samples go into the path
    /// of that pattern. The other patterns stay.
    #[serde(default)]
    pub replace: bool,
    /// Download the model of the subject when it is not on this
    /// computer, checked against its SHA-256: 233 kB for `face`, 88.5 MB
    /// for the `slow` model of `face`, 4.8 MB for `text`, and one file of
    /// 35.9 MB for `person` and `vehicle`.
    /// Without it, a missing model is an error that tells its size.
    #[serde(default)]
    pub download: bool,
    /// The longer side, in pixels, of the picture that the model sees,
    /// from 320 to 3840. Left out, it is 640 for `face`, `person` and
    /// `vehicle`, and 960 for `text`. A larger size finds smaller things
    /// and takes more time. The picture is never larger than its source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// The score, from 0 to 1, at which a box starts a path. Usual: 0.7
    /// for `face` and `text`, 0.5 for `person` and `vehicle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f32>,
    /// The score, from 0 to `start`, at which a box continues a path,
    /// forward and backward in time. Usual: 0.4 for `face`, 0.6 for
    /// `text`, 0.35 for `person` and `vehicle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<f32>,
    /// How much a box must overlap the last box of a path to join that
    /// path, from 0 to 1. Usual: 0.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap: Option<f64>,
    /// The seconds that a path waits for its thing while no box joins
    /// it, from 0 to 60. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<f64>,
    /// The seconds that a path must last, from its first box to its
    /// last, from 0 to 60. A path that starts later than that before
    /// the end of its shot stays. Usual: 0.5 for `face`, 1 for the
    /// others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortest: Option<f64>,
    /// The share of its frames on which a path must have a box, from 0
    /// to 1. Usual: 0.8 for `text`, 0.5 for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steady: Option<f64>,
}

impl MotionFind {
    pub fn new(clip: ClipRef, node: impl Into<String>) -> Self {
        Self {
            clip,
            node: node.into(),
            subject: None,
            model: None,
            replace: false,
            download: false,
            size: None,
            start: None,
            keep: None,
            overlap: None,
            wait: None,
            shortest: None,
            steady: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MotionTrack {
    pub clip: ClipRef,
    pub node: String,
    /// The pattern of the tracker, from 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<u32>,
    /// The frame of the composition where the track starts, from the
    /// In to the Out. Without it, the frame at the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    /// The ways the track goes from that frame. Usual: `both`.
    #[serde(default)]
    pub way: TrackWay,
    /// The most frames of the composition that the track goes in each
    /// `way`, from 1. Without it, the track goes to the In or the Out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u32>,
    /// Download the tracking model (715 kB) when a `model` pattern
    /// needs it and it is not on this computer, checked against its
    /// SHA-256. Without it, a missing model is an error that tells its
    /// size. A `point` pattern needs no model.
    #[serde(default)]
    pub download: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct EffectsPick {
    /// The clip with the Keyer (`c3`, or `V2@15s`).
    pub clip: ClipRef,
    /// The place of the Keyer in the effects of the clip, from 0.
    pub effect: usize,
    /// The frame that the picker reads. Left out: the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<TimeSpec>,
    /// One pixel, `[x, y]`, from 0 to 1 across and down the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f64; 2]>,
    /// A stroke of `[x, y]` points, each from 0 to 1 across and down the
    /// frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<[f64; 2]>,
    /// `pick` makes only these colors clear, `add` makes them clear too, and
    /// `subtract` keeps them. `add_soft` and `subtract_soft` change the
    /// softness by 0.05 and need no place. With softness keyframes they set
    /// a keyframe at `at`. Left out: `pick`.
    #[serde(default)]
    pub op: vidcut_project::model::QualifierPickOp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct PluginsAdd {
    /// One or more audio clips (`c3`, or `A1@15s`).
    pub clips: OneOrMany<ClipRef>,
    /// The catalog id or name of the audio plugin.
    pub plugin: String,
    /// Optional format (`vst3`, `au` or `clap`) to disambiguate or add
    /// an uninstalled plugin by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<vidcut_project::model::PluginFormat>,
    /// Optional display name when adding an uninstalled plugin by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Place to insert at, counted from 0. Left out, after the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<usize>,
}

impl PluginsAdd {
    pub fn new(clips: OneOrMany<ClipRef>, plugin: impl Into<String>) -> Self {
        Self {
            clips,
            plugin: plugin.into(),
            format: None,
            name: None,
            at: None,
        }
    }
}
