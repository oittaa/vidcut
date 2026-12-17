use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::composition::NodeInput;
use vidcut_project::model::{
    ClipId, CopiedKey, Ease, EffectType, EffectValue, FindModel, GeneratorKind, Handle, KeyParam,
    KeyValue, Node, PathBend, PathSample, PictureTool, StabilizeMode, Subject, TitleAlign,
    TitleAnchor, TitleKind, TitleStyle, ToolType, TrackWay,
};
use vidcut_project::patch::given;
use vidcut_project::sound_sets::AudioPluginSet;
use vidcut_project::speech::{ReframeBox, ReframeMode};
use vidcut_project::time::{RangeSpec, Rational, TimeSpec};
use vidcut_settings::looks::{LookKind, SubtitleLook, TitleLook};

use crate::OneOrMany;
use crate::area::{
    Area, push_clip_ref, push_clip_refs, push_follow, push_holder_ref, push_holder_refs,
};
use crate::types::{
    ClipRef, EffectChange, GeneratorSettings, HolderRef, KeyPicks, KeyScale, KeyframesPick,
    LoopType, NodeChange, PictureChange, StepType, TitlesChange,
};
use vidcut_project::model::KeySkew;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
#[allow(clippy::large_enum_variant)]
pub enum PictureCommand {
    /// The keyframes of `clips`, or of every clip that has some (decision
    /// D81). Each clip gives its `track`, the value (`param`) and its
    /// keyframes in order: the source `frame`, the timeline frame `at` and
    /// its timecode, the `value`, the `ease` (null when a handle was
    /// dragged), and the `in` and `out` handles. Previous and Next Keyframe
    /// are this and `player.seek`. `clips` also takes cues, as `keyframes.add`
    /// tells. So do the `clips` and `clip` of the other keyframes requests.
    #[serde(rename = "keyframes.list")]
    KeyframesList {
        #[serde(default)]
        clips: Option<OneOrMany<HolderRef>>,
    },
    /// Add a keyframe at `at` (the playhead by default) to each of `clips`,
    /// on the source frame of that clip at `at`, also with `at` outside the
    /// clip. A speed keyframe goes only inside the clip, after its first
    /// frame. Without a `value`, it takes the value the clip has there. A
    /// keyframe already on that frame takes the value and the ease. With
    /// its first keyframe, a clip's volume follows its keyframes. The volume
    /// and pan of a picture clip are those of its linked sound clips. On a
    /// title, position, zoom and rotation are those of its text, and a
    /// scroll's text takes only position. The
    /// handles of its position keys bend its path. The other values of a
    /// title are those of its clip's picture. `clips` also takes cues, as `q3` or
    /// `S1@10s`. A cue takes every value of a picture except its anchor. Its
    /// frames count from its start. A Four Color Gradient takes `center_x`
    /// and `center_y`. Returns the `clips` with the source `frame` of each
    /// new keyframe.
    #[serde(rename = "keyframes.add")]
    KeyframesAdd {
        clips: OneOrMany<HolderRef>,
        #[serde(default)]
        param: KeyParam,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The value at the keyframe. A number for volume (dB, from -100
        /// to 30), rotation (degrees), pitch and yaw (from -1.5 to 1.5), a
        /// crop side (a fraction), crop softness (from -100 to 100), opacity
        /// (from 0 to 1) and a gradient's center (from -1 to 1). For
        /// position, zoom and the anchor point, two numbers, x then y, or one
        /// number for both axes of zoom. For a value of an effect, a number
        /// in the range that `effects.set` takes.
        #[serde(default)]
        value: Option<KeyValue>,
        #[serde(default)]
        ease: Option<Ease>,
    },
    /// Add a volume keyframe at `at` (the playhead by default), at the
    /// volume there (Mark > Add Audio Keyframe). Each clip with sound in
    /// `clips`, the selected clips, takes it, also with `at` outside the
    /// clip. A picture clip in `clips` takes none, and neither does its
    /// linked sound. With no `clips`, the clip at `at` on the lowest audio
    /// track takes it. A keyframe already on that frame does not change.
    /// Returns the `clips` with the source `frame` of each keyframe, none
    /// when no clip takes one.
    #[serde(rename = "keyframes.add_audio")]
    KeyframesAddAudio {
        #[serde(default)]
        clips: Vec<HolderRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Change the keyframes of `clips`: those on the source `frames`, those
    /// at the timeline frames `at`, or, with neither, all of them. Give a
    /// `value` or `by`, and an `ease` or handles. A handle given makes the
    /// keyframe's ease none of the four.
    #[serde(rename = "keyframes.set")]
    KeyframesSet {
        #[serde(flatten)]
        target: KeyframesPick,
        /// The new value. A number, or two numbers for position, zoom and
        /// the anchor point.
        #[serde(default)]
        value: Option<KeyValue>,
        /// Added to each value. A number, or two numbers for position,
        /// zoom and the anchor point. Volume stops at -100 and +30 dB. A
        /// picture value stops at its own limits.
        #[serde(default)]
        by: Option<KeyValue>,
        /// Sets the handles: flat, a third of the way to the keyframe
        /// before (In) and after (Out). `linear` takes them off. On a title's
        /// position they are points: Out is an eighth of the way from the
        /// keyframe before to the one after, In the opposite. An ease replaces
        /// the old handles of that keyframe. A scroll's position takes none.
        #[serde(default)]
        ease: Option<Ease>,
        /// With `ease`: `false` turns both handles of a keyframe between two
        /// others parallel to the line through those two. A point value and
        /// a title's position keep flat handles. Usual: `true`.
        #[serde(default)]
        flat: Option<bool>,
        /// Smooth handles on a position keyframe of a clip, on X and on Y,
        /// as on a motion path. Each reaches a quarter of the shorter gap
        /// to a keyframe beside it. Between two keyframes, Out changes the
        /// value by an eighth of the change from the one before to the one
        /// after, and In the opposite. A first keyframe takes only Out, a
        /// quarter of the change to the next. A last keyframe takes only
        /// In, a quarter of the change from the one before. `ease: linear`
        /// takes them off.
        #[serde(default)]
        smooth: bool,
        /// The In handle: `frames` (at most 0) and `value` (dB) from the
        /// keyframe. Null takes it off.
        #[serde(
            rename = "in",
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        in_handle: Option<Option<Handle>>,
        /// The Out handle: `frames` (at least 0) and `value` (dB) from the
        /// keyframe. Null takes it off.
        #[serde(
            rename = "out",
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        out_handle: Option<Option<Handle>>,
    },
    /// Move the keyframes of `clips` (those on the source `frames`, those
    /// at the timeline frames `at`, or all of them) `by` timeline frames,
    /// or move one keyframe `to` a timeline frame. A keyframe stays on a
    /// whole source frame, and two cannot share one.
    #[serde(rename = "keyframes.move")]
    KeyframesMove {
        #[serde(flatten)]
        target: KeyframesPick,
        /// Timeline frames. Negative moves them earlier.
        #[serde(default)]
        by: Option<i64>,
        #[serde(default)]
        to: Option<TimeSpec>,
    },
    /// Remove the keyframes of `clips`: those on the source `frames`, those
    /// at the timeline frames `at`, or, with neither, all of them. When the
    /// last keyframes of a value go, the value it had before the first
    /// keyframe returns.
    #[serde(rename = "keyframes.remove")]
    KeyframesRemove {
        #[serde(flatten)]
        target: KeyframesPick,
    },
    /// Copy keyframes of `clip` (Ctrl+C in the Keyframes tab): returns them
    /// as `keyframes`, and the rate of the timeline as `fps`, ready for
    /// `keyframes.paste`. The GUI also keeps them on its clipboard. Without
    /// `keys`, every keyframe of the clip.
    #[serde(rename = "keyframes.copy")]
    KeyframesCopy {
        clip: HolderRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
    },
    /// Cut keyframes of `clip` (Ctrl+X in the Keyframes tab): copy them as
    /// `keyframes.copy` does, then remove them.
    #[serde(rename = "keyframes.cut")]
    KeyframesCut {
        clip: HolderRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
    },
    /// Reverse Keyframes: run keyframes of `clip` backward over their span.
    /// Each one goes as far from the last as it was from the first, with
    /// its value. Its In and Out handles change places, and Ease In and
    /// Ease Out too. It takes the place of a keyframe there. `keys` picks
    /// as in `keyframes.copy`. Without `keys`, every keyframe of the clip.
    /// Returns the `keyframes` with their clip, value and source frame.
    #[serde(rename = "keyframes.reverse")]
    KeyframesReverse {
        clip: HolderRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
    },
    /// Shape Box: stretch or skew keyframes of `clip`. `time` moves each one
    /// away from the timeline frame `about` by the factor `by`, to the nearest
    /// frame. `value` moves each value away from `about` by `by`, within
    /// the limits of the value. `skew` maps the box `[from_t, from_v]`
    /// bilinearly into `corners` and cannot be combined with `time` or
    /// `value`. The handles stretch or skew with them. One of `time` or
    /// `value` needs a `by` other than 1 when `skew` is absent. Two keyframes
    /// of a value cannot land on one frame. A keyframe takes the place of a
    /// keyframe on its new frame. A value with two numbers takes no `value`
    /// scale, and `skew` moves only its times. A stretched or skewed keyframe
    /// loses its step, and a repeat that starts or ends on one goes. `keys`
    /// picks as in `keyframes.copy`. Without `keys`, every keyframe of the
    /// clip. Returns the `keyframes` with their clip, value and source frame.
    #[serde(rename = "keyframes.scale")]
    KeyframesScale {
        clip: HolderRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
        #[serde(default)]
        time: Option<KeyScale>,
        #[serde(default)]
        value: Option<KeyScale>,
        #[serde(default)]
        skew: Option<KeySkew>,
    },
    /// Step In or Step Out: each change between two keyframes of `clip`
    /// that are next to each other and both picked becomes a step. The
    /// other changes stay as they are. `keys` picks as in `keyframes.copy`.
    /// Without `keys`, every keyframe of the clip. The anchor point, the
    /// position of a title's text and speed take no step. Returns the
    /// keyframes of the clip, as `keyframes.list` does.
    #[serde(rename = "keyframes.step")]
    KeyframesStep {
        clip: HolderRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
        step: StepType,
    },
    /// Loop Type: from the first picked keyframe of a value of `clip` to its
    /// last, the curve plays again and again. The repeat goes on up to the
    /// next keyframe after the last, or to the end of the clip. Before the
    /// first and from that next keyframe on, the curve stays. One picked
    /// keyframe takes no repeat, and `none` takes the repeats there off.
    /// `keys` picks as in `keyframes.copy`. Without `keys`, every keyframe
    /// of the clip. Returns the keyframes of the clip, as `keyframes.list`
    /// does.
    #[serde(rename = "keyframes.loop")]
    KeyframesLoop {
        clip: HolderRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
        loop_type: LoopType,
    },
    /// Paste keyframes (Ctrl+V in the Keyframes tab or the keyframe tray)
    /// on each of `clips`: the first at `at` in the earliest of `clips`,
    /// each other one at its offset from it. Each clip takes the keyframes
    /// at the same frames from its start. Defaults: the GUI's clipboard and
    /// the playhead. A keyframe goes on the source frame under its time,
    /// also past the clip's ends, and takes the place of a keyframe there.
    /// Returns the `keyframes` with their clip, value and source frame.
    #[serde(rename = "keyframes.paste")]
    KeyframesPaste {
        clips: OneOrMany<HolderRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        keyframes: Option<Vec<CopiedKey>>,
        /// The frame rate that `keyframes` counts its frames at, as `keyframes.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
    },
    /// Title clips with their times in frames: every video track's, or
    /// `track`'s; those in `range` only, if given.
    #[serde(rename = "titles.list")]
    TitlesList {
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// Add a title clip: `text` drawn on a clear picture of the timeline's
    /// size over the tracks below it, from `at` (default: the playhead) for
    /// `duration` (default: 5 s). On `track` (default: the video track above
    /// the highest one with clips in those frames, made when there is none,
    /// or V1 when nothing is there), over what is there. Returns its clip id.
    /// `picture.set` places its picture. It takes no effects or grade.
    #[serde(rename = "titles.add")]
    TitlesAdd {
        /// Its lines, separated by a line break: two at most for a lower
        /// third. `<b>`, `<i>`, `<u>`, `<o>`, `<s>`, `<sup>`, `<sub>` and
        /// `<font color="…" face="…"
        /// size="…">` style words apart; `&lt;`, `&gt;` and `&amp;` stand for
        /// `<`, `>` and `&`.
        text: String,
        /// `text` (the default), `lower_third` or `scroll`.
        #[serde(default)]
        kind: Option<TitleKind>,
        /// How it lines up: `left`, `middle` or `right` (a `text` title's
        /// default middle, the others' left). On a `text` title, this sets
        /// each line in the block, which is as wide as its widest line.
        #[serde(default)]
        align: Option<TitleAlign>,
        /// The point that goes to its `position`: `top_left`, `top`,
        /// `top_right`, `left`, `middle`, `right`, `bottom_left`, `bottom` or
        /// `bottom_right`. On a `text` title, a point of its block. On a lower
        /// third, a point of its lower line. On a scroll, a point of a text box
        /// as wide as the picture. Default: `middle`, and on a lower third the
        /// end of the line's top edge by `align`.
        #[serde(default)]
        anchor: Option<TitleAnchor>,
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
        style: Option<TitleStyle>,
        /// Where it goes, `[x, y]` as fractions of the picture from its top
        /// left, from -4 to 4 across and from -3 to 5 down: the `anchor` of a
        /// `text` title or of a lower third's lower line. Default: the kind's
        /// usual place.
        #[serde(default)]
        position: Option<[f64; 2]>,
        /// How much larger its text is drawn, from 1/4 to 4: one number for
        /// both ways, or `[x, y]` across and down. Default: 1.
        #[serde(default)]
        zoom: Option<OneOrMany<f64>>,
        /// Degrees turned counterclockwise. Default: 0.
        #[serde(default)]
        rotation: Option<f64>,
        /// The opacity of the clip's Composite, from 0 to 1. Default: 1.
        #[serde(default)]
        opacity: Option<f64>,
        /// A title look's name, built in or yours (`looks.list`): the title
        /// starts from its kind, align, style, place, zoom, rotation and
        /// opacity, and the fields given go on top.
        #[serde(default)]
        look: Option<String>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        duration: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        /// On V1 past its end, the clip goes at `at`, and the gap before it
        /// stays, as on the Edit page. Without it, Ripple On puts the clip at
        /// the end of V1.
        #[serde(default)]
        gap: bool,
    },
    /// Change a title clip (`c3`, or `V2@15s` for the clip on V2 at 15 s):
    /// each field given replaces its own. A `style` replaces the whole
    /// style, a field left out going back to the usual look. A new `kind` drops
    /// the `anchor`. Switching to or from `text` also drops the `align`.
    /// Switching to `scroll` drops the zoom and rotation keyframes and the
    /// position handles. A
    /// `look` replaces all but
    /// the text and the keyframes, and the other fields given go on top. A
    /// look that makes a scroll drops what that switch drops. A look adds no
    /// keyframe: its number for a value with keyframes shows when the last of
    /// them goes. A value given with keyframes takes the new number on a
    /// keyframe at `at`, also outside the clip. Moves and trims are
    /// `edit.*`'s.
    #[serde(rename = "titles.set")]
    TitlesSet {
        clip: ClipRef,
        /// The frame of a value with keyframes: the new number goes on a
        /// keyframe there. Usual: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: Box<TitlesChange>,
    },
    /// Generator clips with their times in frames: every video track's, or
    /// `track`'s; those in `range` only, if given.
    #[serde(rename = "generators.list")]
    GeneratorsList {
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// Add a generator clip: a picture made with no file, from `at` (default:
    /// the playhead) for `duration` (default: 5 s). On `track` (default: the
    /// video track above the highest one with clips in those frames, made
    /// when there is none, or V1 when nothing is there), over what is there.
    /// Returns its clip id. `picture.set` places it. It has no speed and takes
    /// no effects or grade.
    #[serde(rename = "generators.add")]
    GeneratorsAdd {
        /// `solid_color`: one color over the whole picture.
        /// `four_color_gradient`: four colors that mix from the corners.
        /// `10_step`: eleven grey bars. `100mv_steps`: eight grey steps.
        /// `grey_scale`: a grey ramp. `ycbcr_ramp`: a ramp in each channel.
        /// `ebu_color_bar`: eight bars. `smpte_color_bar`: bars, a ramp and
        /// patches. `bt2111_hlg_narrow`, `bt2111_pq_full` and
        /// `bt2111_pq_narrow`: the BT.2111 bars in those code values.
        /// `window`: a white box on black.
        kind: GeneratorKind,
        #[serde(flatten)]
        settings: GeneratorSettings,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        duration: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        /// On V1 past its end, the clip goes at `at`, and the gap before it
        /// stays, as on the Edit page. Without it, Ripple On puts the clip at
        /// the end of V1.
        #[serde(default)]
        gap: bool,
    },
    /// Change a generator clip (`c3`, or `V2@15s` for the clip on V2 at 15
    /// s). Moves and trims are `edit.*`'s.
    #[serde(rename = "generators.set")]
    GeneratorsSet {
        clip: ClipRef,
        #[serde(flatten)]
        settings: GeneratorSettings,
        /// The frame for a center that has keyframes: its value goes on a
        /// keyframe there. Default: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Where a clip's picture goes over the frame (`c3`, or `V2@15s`): the
    /// `position` of its middle, its `zoom` across and down, its
    /// `zoom_link`, its `rotation`, its `anchor`, its `pitch`, its `yaw`,
    /// its flips, its `crop`, its `dynamic_zoom` (null when it has none),
    /// its `composite_mode`, its `opacity`, its `scaling` and its
    /// `stabilization`, every value given, usual ones too. In `stabilization`, `stabilized` tells that the clip
    /// has a correction, and `changed` that a value changed after it was made.
    #[serde(rename = "picture.get")]
    PictureGet { clip: ClipRef },
    /// Move, zoom, turn, pitch, yaw, flip, crop, scale, mix or fade clips'
    /// pictures, give them a Dynamic Zoom, or set their stabilization:
    /// footage, stills, image sequences, compound clips, generators and
    /// titles. Generators and titles take no stabilization. On a title, this is the
    /// picture of the timeline's size that its text is drawn on; its text
    /// has its own place (`titles.set`). Each field given replaces its own.
    /// At its usual values a picture goes into the frame by the scaling of
    /// the timeline; the tracks below show wherever it doesn't cover the
    /// frame: in its bars, around it, where it is cropped and through its
    /// soft edges and its opacity.
    #[serde(rename = "picture.set")]
    PictureSet {
        clips: OneOrMany<ClipRef>,
        /// Where a change of a value that has keyframes goes, as a
        /// keyframe: the playhead by default (decision D75). A value with
        /// no keyframes ignores it.
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: Box<PictureChange>,
    },
    /// Analyze the motion of the camera in a clip (`c3`, or `V2@15s`) and
    /// steady its picture. Each value given replaces its own first. The
    /// clip keeps the correction for each frame of its source, and the
    /// viewer and an export play it. Each frame of the clip is read when
    /// the mode changes or the clip has no analysis yet. A clip of a file
    /// (footage, a still or an image sequence) and a compound clip take a
    /// stabilization; a generator, a title and an adjustment clip do not.
    /// A still has no motion, so its picture does not change. Returns the zoom and the
    /// motion of the picture before and after, in pixels of the picture:
    /// `motion` is the mean move from frame to frame, and `shake` is the
    /// mean change of that move.
    #[serde(rename = "picture.stabilize")]
    PictureStabilize {
        clip: ClipRef,
        /// The motion that the analysis finds and takes out: `perspective`,
        /// `similarity` or `translation`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<StabilizeMode>,
        /// On, the picture holds the view of the first frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        camera_lock: Option<bool>,
        /// On, the picture is zoomed so that no edge shows in the frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<bool>,
        /// The share of the picture that stays in the frame at the most,
        /// from 0.25 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cropping_ratio: Option<f64>,
        /// How smooth the camera path becomes, from 0.25 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        smooth: Option<f64>,
        /// How much of the correction the picture gets, from -1 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strength: Option<f64>,
    },
    /// Keep what stands out, or the thing in a box, inside the frame of
    /// clips of footage (`c3`, or `V2@15s`), and store the move as Position
    /// keyframes. The picture moves on an axis only where it is larger than
    /// the frame, for example a wide picture that fills a tall frame, and
    /// always covers the frame there. The zoom stays. The new keyframes
    /// replace the Position keyframes of each clip, one where the move
    /// bends, and one undo takes them off. A shot change inside a clip moves
    /// the picture at once. Each frame of each clip is read when the clip
    /// has no analysis yet. Returns for each clip the `keys` made, the axes
    /// it moved (`pan`, `tilt`) and the share of its frames that showed the
    /// thing (`seen`).
    #[serde(rename = "picture.reframe")]
    PictureReframe {
        clips: OneOrMany<ClipRef>,
        /// The box around the thing to follow, on the frame `at`, as
        /// fractions of the frame from its top left. The thing is followed
        /// through the clip from there. One clip only. Left out, the move
        /// follows the part of each frame that stands out most, or the main
        /// `subject` of each shot.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<ReframeBox>,
        /// The frame of `reference`, inside the clip. Left out, the
        /// playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The axes that the picture moves on: `auto`, `pan` or `tilt`.
        /// Usual: `auto`.
        #[serde(default)]
        mode: ReframeMode,
        /// The kind of thing to follow without `reference`: `person`,
        /// `face`, `text` or `vehicle`. The move follows the main one of
        /// each shot: the one that shows largest for the longest time. Left
        /// out, the move follows the part of each frame that stands out
        /// most.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<Subject>,
        /// The neural network that finds the `subject`: `fast`, or `slow`
        /// for `face`. Usual: `fast`.
        #[serde(default)]
        model: FindModel,
        /// The longer side, in pixels, of the picture that the model of the
        /// `subject` sees, from 320 to 3840. Left out, it is 640 for `face`,
        /// `person` and `vehicle`, and 960 for `text`. A larger size finds
        /// smaller things and takes more time. The picture is never larger
        /// than its source.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
        /// The seconds of the source over which the move evens out the
        /// motion of the thing, from 0 to 10. At 0 it follows each frame.
        /// Usual: 0.5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        smooth: Option<f64>,
        /// How far the keyframes may stray from the move, in pixels of a
        /// frame 1920 pixels on its long side, from 0.01 to 100. A larger
        /// value gives fewer keyframes. Usual: 7.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tolerance: Option<f64>,
        /// Download the model when it is not on this computer, checked
        /// against its SHA-256: with `reference` the tracking model (715
        /// kB); with `subject` the model of the subject, as `motion.find`
        /// tells; else the saliency model (15 MB). Without it, a missing
        /// model is an error that tells its size.
        #[serde(default)]
        download: bool,
    },
    /// Measure radial lens distortion on clips (`c3`, or `V1@15s`) and set
    /// each clip's `distortion`. Turns Lens Correction on if it was off.
    /// With `distortion` keyframes, writes a keyframe at `at` or the playhead.
    #[serde(rename = "picture.analyze_lens")]
    PictureAnalyzeLens {
        clips: OneOrMany<ClipRef>,
        /// The frame to measure, in timeline time. Left out, uses the
        /// playhead if it is on the clip, or the clip's middle frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Put clips' pictures back at their usual values: the `transform`
    /// (position, zoom, rotation, anchor, pitch, yaw and flips), the `crop`
    /// (its sides and softness), the `lens_correction` (its distortion and
    /// keyframes), the `dynamic_zoom`, the `composite` (the composite mode
    /// and the opacity), the `stabilization` (its values and its correction),
    /// or all of them when no `tool` is given. Their effects, compositions,
    /// grades and Input Sizing stay. `composition` takes off the composition
    /// with the motion paths of its trackers, and each picture comes as it
    /// is.
    #[serde(rename = "picture.clear")]
    PictureClear {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        tool: Option<PictureTool>,
    },
    /// Add an effect at its usual values after the effects of clips:
    /// footage, stills, image sequences, compound clips and adjustment clips.
    /// A generator takes no effects. The effects work in their order, on the
    /// picture as its transform and its crop put it in the frame, before its
    /// composite mode and its opacity.
    /// Returns each clip with the place of its new effect, counted from 0.
    #[serde(rename = "effects.add")]
    EffectsAdd {
        clips: OneOrMany<ClipRef>,
        kind: EffectType,
    },
    /// Change values of one effect of a clip (`c3`, or `V2@15s`). `effect`
    /// counts from 0, in the order of the clip's effects (`picture.get`).
    /// Each value given replaces its own; a value the effect doesn't have is
    /// an error.
    ///
    /// A value with keyframes takes a keyframe on `at` and keeps its plain
    /// value. Without `at`, or a playhead, that is an error.
    #[serde(rename = "effects.set")]
    EffectsSet {
        clip: ClipRef,
        effect: usize,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: Box<EffectChange>,
    },
    /// The Keyframe button of one effect of a clip. With a keyframe on `at`,
    /// it removes each keyframe of the effect on that frame. Without one, it
    /// puts a keyframe on `at` on each value of the effect. With `ease`, it
    /// only gives the keyframes on `at` that ease. `effect` counts from 0.
    #[serde(rename = "effects.key")]
    EffectsKey {
        clip: ClipRef,
        effect: usize,
        at: TimeSpec,
        #[serde(default)]
        ease: Option<Ease>,
    },
    /// Put one effect of a clip back at its usual values, with no
    /// keyframes. It stays on, and keeps its `render_cache`. An effect that
    /// is off does not change.
    /// `effect` counts from 0.
    #[serde(rename = "effects.reset")]
    EffectsReset { clip: ClipRef, effect: usize },
    /// Take one effect off a clip. `effect` counts from 0.
    #[serde(rename = "effects.remove")]
    EffectsRemove { clip: ClipRef, effect: usize },
    /// Move one effect of a clip to place `to` in its order. Both count
    /// from 0.
    #[serde(rename = "effects.move")]
    EffectsMove {
        clip: ClipRef,
        effect: usize,
        to: usize,
    },
    /// List or change favorite items in the Effects Library and Effects Search.
    /// With none of `add`, `remove` or `toggle`, returns the current list as
    /// `favorites`. Keys identify items: `effect:<kind>`, `adjustment`,
    /// `generator:<kind>`, `transition:<kind>`, `title:<name>`,
    /// `audio:noise_reduction`, `audio:reverb` or `plugin:<format>:<id>`.
    #[serde(rename = "effects.favorites")]
    EffectsFavorites {
        /// Add this key to `favorite_effects` when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        add: Option<String>,
        /// Remove this key from `favorite_effects` when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remove: Option<String>,
        /// Add this key when absent, or remove it when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toggle: Option<String>,
    },
    /// Add a node to the composition of a clip: footage, a still, an image
    /// sequence, a compound clip or an adjustment clip. A clip without a composition first gets
    /// `MediaIn1` joined to `MediaOut1`. The node's name is its tool's name
    /// and the first free number, as `Blur1`.
    ///
    /// With `after` a node other than a mask, a tool goes into the picture's
    /// way after it, and each node that took that picture takes the new tool.
    /// With `after` a node that has an effect mask, a mask goes on it, after
    /// the masks that are there. A picture there is joined to nothing then.
    /// With `after` a mask, a mask goes after it
    /// in its chain, and each mask input that took that mask takes the new
    /// mask. A tool that makes its own picture, as `text_plus`,
    /// `background` or `fast_noise`, with `after` a node other than a mask
    /// comes with a new merge: the merge goes in after that node, and the
    /// new tool joins its foreground. Any other new node joins nothing.
    /// Returns the clip and the `node`'s name, and the `merge`'s name where
    /// one is new.
    #[serde(rename = "comp.add")]
    CompAdd {
        clip: ClipRef,
        tool: ToolType,
        #[serde(default)]
        after: Option<String>,
    },
    /// Change values of one node of a clip's composition. Each value given
    /// replaces its own; a value the node's tool doesn't have is an error.
    /// A value with keyframes takes a keyframe on `frame` and keeps its
    /// plain value. A `frame` is a frame of the composition: a frame of the
    /// clip's file, counted from the composition's frame 0. Without it, it
    /// is the frame at the playhead; with no playhead, that is an error.
    #[serde(rename = "comp.set")]
    CompSet {
        clip: ClipRef,
        node: String,
        #[serde(default)]
        frame: Option<i64>,
        #[serde(flatten)]
        change: Box<NodeChange>,
    },
    /// Join the output of node `from` to an input of `node`, in place of
    /// what was there, or with no `from`, leave that input empty. The
    /// `input` and the `foreground` take any node other than a mask. The
    /// `effect_mask` of a tool takes a mask or any other node: a picture
    /// there gives the mask from one of its channels. The `effect_mask` of
    /// a mask, the `detail_map` and the `brightness_map` take a mask. The
    /// `color_image_1` to `color_image_8` of a text_plus take any node
    /// other than a mask. A join that makes a loop is an error.
    #[serde(rename = "comp.connect")]
    CompConnect {
        clip: ClipRef,
        node: String,
        #[serde(default)]
        input: NodeInput,
        #[serde(default)]
        from: Option<String>,
    },
    /// Give a node another name. Each sign that is not a letter, a digit or
    /// `_` goes, and so do digits at the start. A name that another node has
    /// is an error. The joins keep the node. Returns the new `node` name.
    #[serde(rename = "comp.rename")]
    CompRename {
        clip: ClipRef,
        node: String,
        to: String,
    },
    /// Take a node out of a clip's composition. The nodes on each side join
    /// up: what took the output of a tool takes the node on its `input`,
    /// and what took the output of a mask takes the node on its
    /// `effect_mask`, where that input takes that node. The masks on the
    /// effect mask of a tool stay, joined to nothing.
    #[serde(rename = "comp.remove")]
    CompRemove { clip: ClipRef, node: String },
    /// Put copies of nodes, with their values and keyframes, into the
    /// composition of `clip`. The node is `node` of the composition of
    /// `from`, or of `clip`. Or the nodes are `copy`: nodes as the
    /// composition of a clip holds them. One copy goes after `after`, as
    /// `comp.add` puts a new node. Several copies keep the joins between
    /// them and their places to each other. Their top left goes one place
    /// right of `after`. Without `after`, the copies join nothing, and their
    /// top left goes to `place`, or under all the nodes without it. With
    /// `replace`, one copy takes the place and the joins of that node, which
    /// goes. A copy keeps its name while it is free, else it is the name
    /// with `_1` or the first free number after it. Returns the clip, the
    /// names of the copies in `nodes`, and the last name in `node`.
    #[serde(rename = "comp.paste")]
    CompPaste {
        clip: ClipRef,
        #[serde(default)]
        node: Option<String>,
        #[serde(default)]
        from: Option<ClipRef>,
        #[serde(default)]
        after: Option<String>,
        /// The place in the node editor for the top left of the copies,
        /// `[x, y]` in node places. Only without `after` and `replace`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<[f64; 2]>,
        /// The node that one copy replaces.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replace: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        copy: Vec<Node>,
    },
    /// The Keyframe button of one value of a node of a clip's composition,
    /// or of all its values without `value`. With `element`, the values are
    /// those of that shading element of a `text_plus`. With `modifier`, they
    /// are those of that 1-based text modifier of a `text_plus` (and with
    /// both `modifier` and `element`, that shading element of a `follower`
    /// modifier). With `pattern`, they are those of that pattern of a
    /// `tracker`, from 1. With a keyframe on `frame`, it removes the keyframes
    /// of those values on that frame. Without one, it puts a keyframe on
    /// `frame` on each of those values. With `ease`, it only gives the
    /// keyframes on `frame` that ease. A `frame` is a frame of the
    /// composition, as `comp.set` takes it. Without it, it is the frame at the
    /// playhead.
    #[serde(rename = "comp.key")]
    CompKey {
        clip: ClipRef,
        node: String,
        #[serde(default)]
        element: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modifier: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<u32>,
        #[serde(default)]
        frame: Option<i64>,
        #[serde(default)]
        value: Option<EffectValue>,
        #[serde(default)]
        ease: Option<Ease>,
    },
    /// Put one node of a clip's composition back at its usual values, with
    /// no keyframes. It keeps its name, its joins, its place, the pattern
    /// that it follows and the motion paths of its patterns.
    #[serde(rename = "comp.reset")]
    CompReset { clip: ClipRef, node: String },
    /// The Loop button of the effects page, kept in the composition of a
    /// clip. With `on`, play on the page goes on at the other end of the
    /// clip. Off, it stops at the In or the Out. With `ping_pong` on, play
    /// that loops turns back at the In and the Out. A value left out stays.
    /// Without both, Loop goes on or off. A clip without a composition
    /// first gets `MediaIn1` joined to `MediaOut1`.
    #[serde(rename = "comp.loop")]
    CompLoop {
        clip: ClipRef,
        #[serde(default)]
        on: Option<bool>,
        #[serde(default)]
        ping_pong: Option<bool>,
    },
    /// The trackers of `clips`, or of every clip that has one, with the
    /// motion path of each pattern. A motion path tells where one area of a
    /// clip's picture is on the frames of its file: a face, a number plate or
    /// another thing in the picture. The frames of the file go at the frame
    /// rate of the file. When the file has the frame rate of the timeline,
    /// they are the source frames. Each clip gives its `track` and its
    /// `trackers`: the `node` and its `patterns`. Each pattern gives its
    /// number `pattern`, from 1, its `name` and the `count` of the samples of
    /// its path. A pattern with a path also gives the frames `first` and
    /// `last` of them, its `subject` when `motion.find` made it, and
    /// `tracked` when `motion.track` made it.
    #[serde(rename = "motion.list")]
    MotionList {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        /// Each pattern with an area at this time also gives its `area`
        /// there: the `frame` of the file that its clip shows, and the
        /// `center`, `size` and `rotation` of the area on it. It also gives
        /// its `offset_position`, `perspective_offset_position`,
        /// `steady_position` and `unsteady_position` there. Each tracker gives its `outputs` at this time:
        /// `steady_position`, `unsteady_position`, `steady_axis`,
        /// `steady_angle`, `steady_size`, `unsteady_angle` and
        /// `unsteady_size`. An output that the tracker cannot give is null.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Each path also gives every sample, and its `bends` when it has them.
        #[serde(default)]
        samples: bool,
    },
    /// Add a pattern with a motion path to the tracker `node` of the
    /// composition of a clip of footage, a still or an image sequence (`c3`,
    /// or `V2@15s`). The path lasts from its first sample to its last: before
    /// and after them it has no area. Between two samples the area moves in a
    /// straight line. The path stays on the frames of the file through trims,
    /// slips, splits and speed changes.
    /// Returns the `clip`, the `node` and the number of the new `pattern`.
    #[serde(rename = "motion.add")]
    MotionAdd {
        clip: ClipRef,
        node: String,
        /// The name of the pattern, for example `Face 1`. Left out, it is
        /// `Pattern` and the count of the patterns that the tracker has made,
        /// also the deleted ones.
        #[serde(default)]
        name: Option<String>,
        /// The area on frames of the file: at least one sample, one for a
        /// frame, in the order of the frames. `timeline.at` gives the frame
        /// of the file of a clip at a time.
        samples: Vec<PathSample>,
    },
    /// Change the motion path of a pattern of the tracker `node` of a clip.
    /// `clear` works first, then `remove`, then `samples`, then `bends`. A
    /// pattern without a path gets one. A bend stays while its two samples are
    /// next to each other on the path. `comp.set` renames the pattern.
    #[serde(rename = "motion.set")]
    MotionSet {
        clip: ClipRef,
        node: String,
        /// The pattern of the tracker, from 1. Usual: 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<u32>,
        /// Samples to put on their frames of the file, in the order of the
        /// frames. A sample takes the place of the sample on its frame.
        #[serde(default)]
        samples: Option<Vec<PathSample>>,
        /// Two frames of the file: the samples from the first to the second go,
        /// those two frames too. The area then moves in a straight line
        /// across that part.
        #[serde(default)]
        clear: Option<[i64; 2]>,
        /// Frames of the file whose keys go. Each tracked frame next to one of
        /// them keeps its place. Thus a frame inside a tracked part then lies
        /// halfway between the frames next to it, and stays in the part.
        #[serde(default)]
        remove: Option<Vec<i64>>,
        /// All the points of the path with no frame, in the order of the
        /// path. They take the place of the bends that the path has. `[]`
        /// removes them.
        #[serde(default)]
        bends: Option<Vec<PathBend>>,
    },
    /// Take the motion paths off patterns of the tracker `node` of a clip:
    /// `patterns`, or each pattern with a path. Each pattern stays, and goes
    /// back to its own box. A mask that follows it then follows that box.
    #[serde(rename = "motion.remove")]
    MotionRemove {
        clip: ClipRef,
        node: String,
        /// The patterns of the tracker, each from 1.
        #[serde(default)]
        patterns: Option<OneOrMany<u32>>,
    },
    /// Find things of one kind in the picture of a clip of footage, a still
    /// or an image sequence (`c3`, or `V2@15s`), and give the tracker `node`
    /// of its composition a pattern with a motion path for each thing. It
    /// looks at each frame of the file in the clip. A thing that is not
    /// found for up to a second, and then shows near the same place, stays
    /// on its path. A shot change inside the clip ends each path, and a thing
    /// of the next shot gets a new one. A value that the request leaves out
    /// comes from the `find` values of the tracker, or else it is the usual
    /// value of the subject.
    /// A face found for under half a second gets no path. A person or a
    /// vehicle gets a path when it is found for a second. Text gets a path
    /// when it is found for a second, on four of each five frames. Less time
    /// can be left before a shot change or the end of the clip; a thing
    /// found on each of those frames then gets a path. Lines of text
    /// that are near each other are one block with one path, and a line
    /// that leans gets an area that leans with it. The area of a person or
    /// a vehicle is the box around all of it that shows. The new patterns
    /// get names in the order the things first show: `Face 1`, `Face 2`, or
    /// `Text 1`, `Person 1`, `Vehicle 1`.
    ///
    /// Returns the `clip`, the `node` and its new `patterns`: the number
    /// `pattern`, the `name`, the `count` of its samples, the frames of the
    /// file `first` and `last` of them, the `score` (how sure the model is,
    /// from 0 to 1, the mean of the frames it was `seen` on), and the `gaps`:
    /// the ranges of frames between them where the thing was not found. The
    /// area moves in a straight line across a gap.
    #[serde(rename = "motion.find")]
    MotionFind {
        clip: ClipRef,
        node: String,
        /// The kind of thing to find: `face`, `text`, `person` or `vehicle`.
        /// Usual: `face`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<Subject>,
        /// The neural network that finds the things: `fast`, or `slow` for
        /// `face`. Usual: `fast`. The `slow` model of the tracker finds only
        /// faces, and the other subjects take `fast`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<FindModel>,
        /// Find again in a tracker that has patterns of this subject. Without
        /// it, such a tracker is an error. A thing that such a pattern
        /// follows gets no second pattern: its new samples go into the path
        /// of that pattern. The other patterns stay.
        #[serde(default)]
        replace: bool,
        /// Download the model of the subject when it is not on this
        /// computer, checked against its SHA-256: 233 kB for `face`, 88.5 MB
        /// for the `slow` model of `face`, 4.8 MB for `text`, and one file of
        /// 35.9 MB for `person` and `vehicle`.
        /// Without it, a missing model is an error that tells its size.
        #[serde(default)]
        download: bool,
        /// The longer side, in pixels, of the picture that the model sees,
        /// from 320 to 3840. Left out, it is 640 for `face`, `person` and
        /// `vehicle`, and 960 for `text`. A larger size finds smaller things
        /// and takes more time. The picture is never larger than its source.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
        /// The score, from 0 to 1, at which a box starts a path. Usual: 0.7
        /// for `face` and `text`, 0.5 for `person` and `vehicle`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<f32>,
        /// The score, from 0 to `start`, at which a box continues a path,
        /// forward and backward in time. Usual: 0.4 for `face`, 0.6 for
        /// `text`, 0.35 for `person` and `vehicle`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep: Option<f32>,
        /// How much a box must overlap the last box of a path to join that
        /// path, from 0 to 1. Usual: 0.2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overlap: Option<f64>,
        /// The seconds that a path waits for its thing while no box joins
        /// it, from 0 to 60. Usual: 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait: Option<f64>,
        /// The seconds that a path must last, from its first box to its
        /// last, from 0 to 60. A path that starts later than that before
        /// the end of its shot stays. Usual: 0.5 for `face`, 1 for the
        /// others.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shortest: Option<f64>,
        /// The share of its frames on which a path must have a box, from 0
        /// to 1. Usual: 0.8 for `text`, 0.5 for the others.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        steady: Option<f64>,
    },
    /// Track a pattern of the tracker `node` of the composition of a clip
    /// (`c3`, or `V2@15s`). The track looks at the picture that comes into
    /// the tracker, on each frame of the file of the clip. It starts with
    /// the box of the pattern on `frame`, and goes from there in its `way`
    /// to the In or the Out, or for its `length`. A `model` pattern
    /// follows the place and the size of the thing in the box. A `point`
    /// pattern follows the place of the pixels of the box, in the search
    /// area of the pattern, with the `adaptive_mode` of the tracker. A shot
    /// change or a thing that goes out of sight does not stop it.
    /// `jobs.cancel` stops it, and the frames that it tracked stay. A
    /// `point` pattern whose Select Time is `frame` starts with its own box,
    /// also where its path has a box on that frame.
    ///
    /// The pattern then follows its path: before the first sample of the
    /// path and after its last, it stays where that sample puts it. When
    /// the pattern has a path already, the track changes it only on the
    /// frames that it tracked. The other samples stay.
    ///
    /// Returns the `node`, the `pattern`, its `name`, the `count` of the
    /// samples of its path and their frames of the file `first` and `last`.
    /// It also gives the
    /// `score` (how sure the track is, from 0 to 1, the mean of the
    /// frames), and where the track ended `backward` and `forward`: `clip`
    /// (the In or the Out), `length` (after its `length`), `stopped`
    /// (`jobs.cancel`) or `off`.
    #[serde(rename = "motion.track")]
    MotionTrack {
        clip: ClipRef,
        node: String,
        /// The pattern of the tracker, from 1. Usual: 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<u32>,
        /// The frame of the composition where the track starts, from the
        /// In to the Out. Without it, the frame at the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame: Option<i64>,
        /// The ways the track goes from that frame. Usual: `both`.
        #[serde(default)]
        way: TrackWay,
        /// The most frames of the composition that the track goes in each
        /// `way`, from 1. Without it, the track goes to the In or the Out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u32>,
        /// Download the tracking model (715 kB) when a `model` pattern
        /// needs it and it is not on this computer, checked against its
        /// SHA-256. Without it, a missing model is an error that tells its
        /// size. A `point` pattern needs no model.
        #[serde(default)]
        download: bool,
    },
    /// Looks: named styles for subtitle tracks and titles, built in and
    /// yours, `kind`'s only if given. A look file that can't be read is left
    /// out and listed in `refused` with why.
    #[serde(rename = "looks.list")]
    LooksList {
        #[serde(default)]
        kind: Option<LookKind>,
    },
    /// List installed audio plugins from the plugin catalog, together with
    /// failed plugins from scanning.
    #[serde(rename = "plugins.list")]
    PluginsList {
        /// Filter to one format (`vst3`, `au` or `clap`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::PluginFormat>,
        /// Include disabled plugins and plugins whose format is turned off.
        #[serde(default)]
        all: bool,
    },
    /// List the parameters of an audio plugin by catalog id or name. VST3
    /// parameter values use the normalized `0..1` range; Audio Units and CLAP
    /// use each parameter's reported `min..max` range.
    #[serde(rename = "plugins.params")]
    PluginsParams {
        /// The plugin id or name from `plugins.list`.
        plugin: String,
        /// Optional format (`vst3`, `au` or `clap`) when names collide.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::PluginFormat>,
    },
    /// Rescan configured audio plugin folders and refresh the catalog cache.
    #[serde(rename = "plugins.rescan")]
    PluginsRescan {
        /// Retry plugins that previously failed or crashed during scanning.
        #[serde(default)]
        clear_failed: bool,
    },
    /// Add an audio plugin to one or more audio clips. Returns each clip
    /// with the place of its new plugin, counted from 0.
    #[serde(rename = "plugins.add")]
    PluginsAdd {
        /// One or more audio clips (`c3`, or `A1@15s`).
        clips: OneOrMany<ClipRef>,
        /// The catalog id or name of the audio plugin.
        plugin: String,
        /// Optional format (`vst3`, `au` or `clap`) to disambiguate or add
        /// an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::PluginFormat>,
        /// Optional display name when adding an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Place to insert at, counted from 0. Left out, after the last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    /// Change an audio plugin on a clip (`c3`, or `A1@15s`). `plugin` counts
    /// from 0, in the order of the clip's audio plugins. VST3 parameter values
    /// use the normalized `0..1` range; Audio Units and CLAP use `min..max`.
    #[serde(rename = "plugins.set")]
    PluginsSet {
        clip: ClipRef,
        plugin: usize,
        #[serde(flatten)]
        change: Box<AudioPluginSet>,
    },
    /// Reset an audio plugin on a clip to its default parameters and clear
    /// its saved state. `plugin` counts from 0.
    #[serde(rename = "plugins.reset")]
    PluginsReset { clip: ClipRef, plugin: usize },
    /// Remove an audio plugin from a clip. `plugin` counts from 0.
    #[serde(rename = "plugins.remove")]
    PluginsRemove { clip: ClipRef, plugin: usize },
    /// Move an audio plugin on a clip to place `to`. Both count from 0.
    #[serde(rename = "plugins.move")]
    PluginsMove {
        clip: ClipRef,
        plugin: usize,
        to: usize,
    },
    /// Save one of your looks (`~/.config/vidcut/looks/subtitles/NAME.toml`
    /// or `looks/titles/NAME.toml`, on Windows in `%APPDATA%\vidcut`, on
    /// macOS in `~/Library/Application Support/vidcut`): `subtitles`, a
    /// track's `style` with the `chars` and `lines` Create Subtitles from
    /// Audio uses, or `titles`, a title's `kind`, `align`, `style`,
    /// `position`, `zoom`, `rotation` and `opacity`, without its text, as
    /// `titles.add` takes them. Built-in looks can't be replaced.
    #[serde(rename = "looks.save")]
    LooksSave {
        /// Without `/ \ : * ? " < > |`; names match whatever their case.
        name: String,
        #[serde(default)]
        subtitles: Option<SubtitleLook>,
        #[serde(default)]
        titles: Option<Box<TitleLook>>,
        /// Replace your look of that name.
        #[serde(default)]
        overwrite: bool,
    },
    /// Delete one of your looks. Built-in looks can't be deleted.
    #[serde(rename = "looks.delete")]
    LooksDelete { kind: LookKind, name: String },
}

impl Area for PictureCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::KeyframesList { .. } => "keyframes.list",
            Self::KeyframesAdd { .. } => "keyframes.add",
            Self::KeyframesAddAudio { .. } => "keyframes.add_audio",
            Self::KeyframesSet { .. } => "keyframes.set",
            Self::KeyframesMove { .. } => "keyframes.move",
            Self::KeyframesRemove { .. } => "keyframes.remove",
            Self::KeyframesCopy { .. } => "keyframes.copy",
            Self::KeyframesCut { .. } => "keyframes.cut",
            Self::KeyframesReverse { .. } => "keyframes.reverse",
            Self::KeyframesScale { .. } => "keyframes.scale",
            Self::KeyframesStep { .. } => "keyframes.step",
            Self::KeyframesLoop { .. } => "keyframes.loop",
            Self::KeyframesPaste { .. } => "keyframes.paste",
            Self::TitlesList { .. } => "titles.list",
            Self::TitlesAdd { .. } => "titles.add",
            Self::TitlesSet { .. } => "titles.set",
            Self::GeneratorsList { .. } => "generators.list",
            Self::GeneratorsAdd { .. } => "generators.add",
            Self::GeneratorsSet { .. } => "generators.set",
            Self::PictureGet { .. } => "picture.get",
            Self::PictureSet { .. } => "picture.set",
            Self::PictureStabilize { .. } => "picture.stabilize",
            Self::PictureReframe { .. } => "picture.reframe",
            Self::PictureAnalyzeLens { .. } => "picture.analyze_lens",
            Self::PictureClear { .. } => "picture.clear",
            Self::EffectsAdd { .. } => "effects.add",
            Self::EffectsSet { .. } => "effects.set",
            Self::EffectsKey { .. } => "effects.key",
            Self::EffectsReset { .. } => "effects.reset",
            Self::EffectsRemove { .. } => "effects.remove",
            Self::EffectsMove { .. } => "effects.move",
            Self::EffectsFavorites { .. } => "effects.favorites",
            Self::CompAdd { .. } => "comp.add",
            Self::CompSet { .. } => "comp.set",
            Self::CompConnect { .. } => "comp.connect",
            Self::CompRename { .. } => "comp.rename",
            Self::CompRemove { .. } => "comp.remove",
            Self::CompPaste { .. } => "comp.paste",
            Self::CompKey { .. } => "comp.key",
            Self::CompReset { .. } => "comp.reset",
            Self::CompLoop { .. } => "comp.loop",
            Self::MotionList { .. } => "motion.list",
            Self::MotionAdd { .. } => "motion.add",
            Self::MotionSet { .. } => "motion.set",
            Self::MotionRemove { .. } => "motion.remove",
            Self::MotionFind { .. } => "motion.find",
            Self::MotionTrack { .. } => "motion.track",
            Self::LooksList { .. } => "looks.list",
            Self::PluginsList { .. } => "plugins.list",
            Self::PluginsParams { .. } => "plugins.params",
            Self::PluginsRescan { .. } => "plugins.rescan",
            Self::PluginsAdd { .. } => "plugins.add",
            Self::PluginsSet { .. } => "plugins.set",
            Self::PluginsReset { .. } => "plugins.reset",
            Self::PluginsRemove { .. } => "plugins.remove",
            Self::PluginsMove { .. } => "plugins.move",
            Self::LooksSave { .. } => "looks.save",
            Self::LooksDelete { .. } => "looks.delete",
        }
    }

    fn is_projectless(&self) -> bool {
        matches!(
            self,
            Self::LooksList { .. }
                | Self::LooksSave { .. }
                | Self::LooksDelete { .. }
                | Self::PluginsList { .. }
                | Self::PluginsParams { .. }
                | Self::PluginsRescan { .. }
                | Self::EffectsFavorites { .. }
        )
    }

    fn reads(&self) -> bool {
        matches!(
            self,
            Self::KeyframesList { .. }
                | Self::KeyframesCopy { .. }
                | Self::TitlesList { .. }
                | Self::GeneratorsList { .. }
                | Self::PictureGet { .. }
                | Self::MotionList { .. }
                | Self::LooksList { .. }
                | Self::LooksSave { .. }
                | Self::LooksDelete { .. }
                | Self::PluginsList { .. }
                | Self::PluginsParams { .. }
                | Self::PluginsRescan { .. }
                | Self::EffectsFavorites { .. }
        )
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::CompSet { change, .. } => change
                .image_file
                .iter_mut()
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn clip_ids(&self, out: &mut Vec<ClipId>) {
        match self {
            Self::KeyframesList { clips: Some(clips) } => push_holder_refs(clips.iter(), out),
            Self::KeyframesAdd { clips, .. } | Self::KeyframesPaste { clips, .. } => {
                push_holder_refs(clips.iter(), out);
            }
            Self::KeyframesAddAudio { clips, .. } => push_holder_refs(clips, out),
            Self::KeyframesSet { target, .. }
            | Self::KeyframesMove { target, .. }
            | Self::KeyframesRemove { target } => push_holder_refs(target.clips.iter(), out),
            Self::KeyframesCopy { clip, .. }
            | Self::KeyframesCut { clip, .. }
            | Self::KeyframesReverse { clip, .. }
            | Self::KeyframesScale { clip, .. }
            | Self::KeyframesStep { clip, .. }
            | Self::KeyframesLoop { clip, .. } => push_holder_ref(clip, out),
            Self::TitlesSet { clip, .. }
            | Self::GeneratorsSet { clip, .. }
            | Self::PictureGet { clip }
            | Self::PictureStabilize { clip, .. }
            | Self::EffectsKey { clip, .. }
            | Self::EffectsReset { clip, .. }
            | Self::EffectsRemove { clip, .. }
            | Self::EffectsMove { clip, .. }
            | Self::CompAdd { clip, .. }
            | Self::CompSet { clip, .. }
            | Self::CompConnect { clip, .. }
            | Self::CompRename { clip, .. }
            | Self::CompRemove { clip, .. }
            | Self::CompKey { clip, .. }
            | Self::CompReset { clip, .. }
            | Self::CompLoop { clip, .. }
            | Self::MotionAdd { clip, .. }
            | Self::MotionSet { clip, .. }
            | Self::MotionRemove { clip, .. }
            | Self::MotionFind { clip, .. }
            | Self::MotionTrack { clip, .. }
            | Self::PluginsSet { clip, .. }
            | Self::PluginsReset { clip, .. }
            | Self::PluginsRemove { clip, .. }
            | Self::PluginsMove { clip, .. } => push_clip_ref(clip, out),
            Self::CompPaste { clip, from, .. } => {
                push_clip_ref(clip, out);
                if let Some(from) = from {
                    push_clip_ref(from, out);
                }
            }
            Self::EffectsSet { clip, change, .. } => {
                push_clip_ref(clip, out);
                if let Some(Some(mask)) = &change.mask {
                    push_follow(&mask.follow, out);
                }
            }
            Self::PictureSet { clips, change, .. } => {
                push_clip_refs(clips.iter(), out);
                push_follow(&change.follow, out);
            }
            Self::PictureReframe { clips, .. }
            | Self::PictureAnalyzeLens { clips, .. }
            | Self::PictureClear { clips, .. }
            | Self::EffectsAdd { clips, .. }
            | Self::PluginsAdd { clips, .. } => push_clip_refs(clips.iter(), out),
            Self::MotionList {
                clips: Some(clips), ..
            } => push_clip_refs(clips.iter(), out),
            _ => {}
        }
    }
}
