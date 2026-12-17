use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    AlbumId, ClipId, ColorGroupId, CopiedNode, Ease, EffectType, Grade, GradeKeyKind, GradeWindow,
    StillId, TrackWay, VersionKind, WindowFind, WindowKind, WindowTrack,
};
use vidcut_project::time::{Rational, TimeSpec};

use crate::OneOrMany;
use crate::area::{Area, push_clip_ref, push_clip_refs, push_follow};
use crate::types::{
    ClipRef, EffectChange, GradeAdd, GradeChange, GradeClipTarget, GradeGroupTarget,
    GradeKeysTarget, GradeMaskChange, GradeMaskTarget, GradeNodeChange, GradePalette,
    GradeSizingChange, GradeTarget, GradeTargets, GradeTimelineTarget, GradeWindowChange,
};
use vidcut_project::model::PrinterColor;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
pub enum ColorCommand {
    /// The grade of a clip (`c3`, or `V2@15s`), or with `timeline` the
    /// timeline grade: its nodes, with every value of each corrector, usual
    /// ones too, their keyframes, and the node whose picture goes out.
    #[serde(rename = "grade.get")]
    GradeGet {
        #[serde(flatten)]
        target: GradeTarget,
        /// With `at`, each corrector gives the values that the picture gets
        /// at that time, and no keyframes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Change one node of the grade of clips: footage, stills, image
    /// sequences, compound clips and adjustment clips. The grade works after
    /// their effects and before their composite mode and opacity. With
    /// `timeline` in place of `clips`, change the timeline grade. It works on
    /// the picture of all tracks after they mix, before the subtitles. Each
    /// value given replaces its own. The values of the Primaries palette go
    /// to a corrector, and `mode` and `mixer` go to a mixer.
    ///
    /// On a corrector or a key mixer with keyframes, the values go to the
    /// keyframe at `at`, or the last one before it. Before the first
    /// keyframe, the node's own values change: they act as a static
    /// keyframe at the start. A static keyframe and a dynamic keyframe right after it change
    /// together: the values that change in one go to the other. Without
    /// `at`, or a playhead, that is an error. A group grade has no
    /// keyframes: its values are the same on each frame of each clip.
    #[serde(rename = "grade.set")]
    GradeSet {
        #[serde(flatten)]
        target: GradeTargets,
        /// The number of the node, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The time whose keyframe changes. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        node_change: Box<GradeNodeChange>,
        #[serde(flatten)]
        change: Box<GradeChange>,
    },
    /// Put the grade of clips, or with `timeline` the timeline grade, back
    /// at its usual value: one corrector at its usual values, with no
    /// keyframes. With `node`, only that corrector goes back to its usual
    /// values and its usual Key Output. With `keep_nodes`, each corrector
    /// does, and the nodes and their links stay. With `node` or
    /// `keep_nodes`, the keyframes stay, and the values go back where
    /// `grade.set` changes them. The palette `primaries` keeps the Auto
    /// Color tool of the corrector. The palette `magic_mask` deletes the
    /// Magic Mask of the node. Each acts on one node stack layer.
    #[serde(rename = "grade.clear")]
    GradeClear {
        #[serde(flatten)]
        target: GradeTargets,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_nodes: bool,
        /// Reset All Node Stack Layers: each layer of the clip grade goes
        /// back to one corrector at its usual values, with no keyframes.
        /// Not with `timeline`, `node`, `keep_nodes` or `layer`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        all_layers: bool,
        /// With `node`: only the values of this palette go back. Left out:
        /// all of them. `sizing` takes no `node`: the Input Sizing of the
        /// clips goes back to its usual values, at the keyframe on or before
        /// `at` when it has keyframes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        palette: Option<GradePalette>,
        /// With `node`, in place of `palette`: only the Auto Color tool of
        /// the corrector goes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        auto_color: bool,
        /// The time whose keyframe goes back. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Move the Offset of a corrector of clips, or with `timeline` of the
    /// timeline grade, by printer points. One point moves each channel by
    /// its Step Size times its Density Increment (the `color`
    /// preferences). On a corrector with keyframes, the Offset moves where
    /// `grade.set` changes the values.
    #[serde(rename = "grade.printer")]
    GradePrinter {
        #[serde(flatten)]
        target: GradeTargets,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The time whose keyframe changes. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The channels that move.
        color: PrinterColor,
        /// The points: 1 or -1 for a full point, 0.5 for a half point, 0.25
        /// for a quarter point.
        points: f64,
    },
    /// Auto Color: balance the color and exposure of a clip from one
    /// frame. By default it uses the neural model on the frame entering the
    /// corrector and writes its result to the Auto Color tool, leaving
    /// Lift and Gain untouched. With `color.use_legacy_auto_color` on and
    /// `tool` off, it uses the earlier Lift and Gain method on the frame
    /// after the corrector with Lift and Gain reset. Undo takes the change
    /// back. `grade.set` with `auto_color_on` turns the Auto Color tool off
    /// and on, and `grade.clear` with `auto_color` removes it.
    #[serde(rename = "grade.auto_color")]
    GradeAutoColor {
        #[serde(flatten)]
        target: GradeGroupTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frame that the analysis reads, and whose keyframe changes.
        /// Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The result goes to the Auto Color tool of the corrector.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tool: bool,
    },
    /// The picker of the qualifier: set or refine the qualifier of a
    /// corrector from one pixel or a drag stroke of pixels of the picture
    /// that comes into the corrector. Works in `rgb`, `lum` and `3d`.
    /// Undo takes the change back.
    #[serde(rename = "grade.qualifier.pick")]
    GradeQualifierPick {
        #[serde(flatten)]
        target: GradeGroupTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frame that the picker reads, and whose keyframe changes.
        /// Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// One pixel, `[x, y]`, from 0 to 1 across and down the frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<[f64; 2]>,
        /// A drag stroke of `[x, y]` points, each from 0 to 1 across and
        /// down the frame.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        places: Vec<[f64; 2]>,
        /// How the picked pixels change the qualifier: `pick`, `add`,
        /// `subtract`, `add_soft` or `subtract_soft`. Left out: `pick`.
        #[serde(default)]
        op: vidcut_project::model::QualifierPickOp,
    },
    /// Add a corrector to the grade of a clip, or with `timeline` to the
    /// timeline grade, as `add` says. Then the nodes get new numbers, as
    /// `made` of a link says. Returns the `node` number of the new node.
    #[serde(rename = "grade.add")]
    GradeAdd {
        #[serde(flatten)]
        target: GradeTarget,
        add: GradeAdd,
        /// The node it goes beside: for `serial`, `before`, `parallel`,
        /// `layer`, `outside`, `splitter_combiner` and `matte`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// Its place in the node editor, for `corrector`, `key_mixer`,
        /// `splitter`, `combiner` and a `matte` with no `node`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<[f64; 2]>,
        /// The first window of this kind of the new corrector is on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<WindowKind>,
        /// The pool item of the file of the new node, for `matte`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matte: Option<vidcut_project::model::MediaId>,
        /// An effect placed in the new corrector at its usual values.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effect: Option<EffectType>,
    },
    /// Put a video effect at its usual values into a corrector of a grade, in
    /// place of any effect that was there.
    #[serde(rename = "grade.effect.add")]
    GradeEffectAdd {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        kind: EffectType,
    },
    /// Change values of the effect in a corrector of a grade. Each value given
    /// replaces its own; a value the effect doesn't have is an error. A value
    /// with keyframes takes a keyframe on `at` and keeps its plain value.
    #[serde(rename = "grade.effect.set")]
    GradeEffectSet {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: Box<EffectChange>,
    },
    /// The Keyframe button of the effect in a corrector of a grade. With a
    /// keyframe on `at`, it removes each keyframe of the effect on that frame.
    /// Without one, it puts a keyframe on `at` on each value of the effect.
    /// With `ease`, it only gives the keyframes on `at` that ease.
    #[serde(rename = "grade.effect.key")]
    GradeEffectKey {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        at: TimeSpec,
        #[serde(default)]
        ease: Option<Ease>,
    },
    /// Put the effect in a corrector of a grade back at its usual values, with
    /// no keyframes. It stays on, and keeps its `render_cache`. An effect that
    /// is off does not change.
    #[serde(rename = "grade.effect.reset")]
    GradeEffectReset {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
    },
    /// Take the effect off a corrector of a grade.
    #[serde(rename = "grade.effect.remove")]
    GradeEffectRemove {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
    },
    /// Take a node out of the grade of a clip, or with `timeline` of the
    /// timeline grade. A corrector or the output that took the picture of
    /// a corrector takes the picture that came into it. A mixer input that
    /// took it takes nothing. A mixer that then has one linked input goes
    /// too, and what took its picture takes the picture of that input.
    /// What took the picture of a mixer takes nothing. The nodes after
    /// each node that goes get one number less. With `extract`, a
    /// corrector stays, joined to nothing, and each node that took its
    /// picture takes the picture that came into it.
    #[serde(rename = "grade.remove")]
    GradeRemove {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        extract: bool,
    },
    /// Join an output of node `from` (0: the picture that comes into the
    /// grade) to an input of `node` (0: the output of the grade), in place of
    /// what was there. Without `from`, the input takes nothing. Input 0 of a
    /// corrector is its RGB input, and input 1 is its key input. On a mixer,
    /// an `input` one past the last, or no `input`, adds an input. A
    /// combiner has inputs 0, 1 and 2: no `input` gives the first input with
    /// no link. The inputs of a key mixer are key inputs. A key on an RGB
    /// input is a gray picture: R, G and B are the key. A picture on a key
    /// input gives its Rec. 709 luma as the key. A splitter gives no key. A
    /// link that makes a loop is an error. Input 1 of the output is the
    /// Alpha Output of a clip grade (`grade.alpha.add`).
    #[serde(rename = "grade.connect")]
    GradeConnect {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
        /// The input of `node`, from 0. Left out: input 0 of a corrector or
        /// of the output, and a new input of a mixer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<u32>,
        /// The link leaves the key output of `from`, not its RGB output.
        /// Needs `from`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        key: bool,
        /// The RGB output of the splitter `from`: 0 red, 1 green, 2 blue.
        /// With `key`, the key output of the matte node `from`: 0 alpha, 1
        /// red, 2 green, 3 blue. Left out: 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<u8>,
    },
    /// Remove one input with no link from a mixer of the grade of a clip,
    /// or with `timeline` of the timeline grade (Remove One Input). The
    /// last input with no link goes, and the inputs after it move up one.
    /// A mixer with each input linked, or with one input, stays as it is.
    #[serde(rename = "grade.input.remove")]
    GradeInputRemove {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
    },
    /// Add an Alpha Output to the grade of a clip (Add Alpha Output). Then
    /// `grade.connect` with `node` 0 and `input` 1 links a key or a picture
    /// to it. A grade with an Alpha Output is an error.
    #[serde(rename = "grade.alpha.add")]
    GradeAlphaAdd {
        #[serde(flatten)]
        target: GradeClipTarget,
    },
    /// Remove the Alpha Output of the grade of a clip, with its link
    /// (Remove Alpha Output). A grade with no Alpha Output is an error.
    #[serde(rename = "grade.alpha.remove")]
    GradeAlphaRemove {
        #[serde(flatten)]
        target: GradeClipTarget,
    },
    /// Copy the settings of a corrector of the grade of a clip, or with
    /// `timeline` of the timeline grade (Ctrl+C on the Color page): its
    /// values, its keyframes, its label and whether it is on. Returns them
    /// as `settings`, ready for `grade.paste`. Without `node`, copy the
    /// whole clip grade of `clip`, with each node stack layer (Ctrl+C in
    /// the Thumbnail timeline). Returns it as `grade`, ready for
    /// `grade.apply`. Both come with the rate of the timeline as `fps`. The
    /// GUI also keeps them on its clipboard.
    #[serde(rename = "grade.copy")]
    GradeCopy {
        #[serde(flatten)]
        target: GradeTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
    },
    /// Give clips the whole clip grade of another clip, with each node
    /// stack layer, in place of their own (Apply Grade). Each keyframe
    /// stays on its source frame. Give one of `from`, `prior` and `grade`.
    /// With none of them: the GUI's copied grade (Ctrl+V in the Thumbnail
    /// timeline).
    #[serde(rename = "grade.apply")]
    GradeApply {
        /// The clip that gives its grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<ClipRef>,
        /// 1 or 2: the clip at the playhead takes the grade of the clip one
        /// or two places before it in the Thumbnail timeline (Apply Grade
        /// From One Clip Prior, Apply Grade From Two Clips Prior). Not with
        /// `clips`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prior: Option<u32>,
        /// A whole clip grade, as `grade.copy` without `node` gives it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grade: Option<Grade>,
        /// The frame rate that `grade` counts its frames at, as `grade.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
        /// The clips that take the grade. Left out: the clip of the
        /// Thumbnail timeline at the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The target grade level when restoring a grade directly. Left
        /// out: `clip`.
        #[serde(default)]
        level: GradeLevel,
        /// Replace the target grade without preserving nodes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        exact: bool,
    },
    /// Give a corrector of the grade of clips, or with `timeline` of the
    /// timeline grade, copied settings in place of its own (Ctrl+V on the
    /// Color page). Each keyframe goes on its frame from the start of the
    /// clip. Default: the GUI's clipboard.
    #[serde(rename = "grade.paste")]
    GradePaste {
        #[serde(flatten)]
        target: GradeTargets,
        node: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settings: Option<CopiedNode>,
        /// The frame rate that `settings` counts its frames at, as `grade.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
    },
    /// Make a corrector of a grade a shared node (Save as Shared Node), and
    /// lock it. A node with no label gets the label `Shared Node` and the
    /// number. Two shared nodes cannot have the same label. A change of a
    /// copy of a shared node goes to each copy: all its settings but its
    /// links, its place and its Magic Mask. Returns the `shared` number of
    /// the new shared node.
    #[serde(rename = "grade.share")]
    GradeShare {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
    },
    /// Make a copy of a shared node in the grade of a clip, or in the
    /// timeline grade, a usual corrector (Convert to Corrector). It keeps
    /// its settings and its lock, and its label goes.
    #[serde(rename = "grade.unshare")]
    GradeUnshare {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        node: u32,
    },
    /// Add a copy of shared node `shared` to a grade, after `node`, as
    /// `grade.add` with `serial` does. Returns the `node` number of the copy.
    #[serde(rename = "grade.shared.add")]
    GradeSharedAdd {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
        shared: u64,
    },
    /// Delete shared node `shared` (Delete Shared Node). Each copy stays in
    /// its grade, with its links and its place, as a corrector with no
    /// adjustment and no label.
    #[serde(rename = "grade.shared.delete")]
    GradeSharedDelete { shared: u64 },
    /// Ripple Node Changes to Selected Clips or Current Group: give the
    /// changes of a corrector of the grade of a clip to the corrector of
    /// the same number in the grades of other clips. A change is a setting
    /// that differs from `before`. A changed part that one of the two has
    /// at its usual value goes whole, and so do changed keyframes. A target
    /// with keyframes keeps them, and each of them takes the new values. The
    /// label and whether the node is on do not go. A clip with no corrector
    /// of that number, or with a locked one, takes nothing. Returns the
    /// clips that took the changes, as `clips`: none when nothing changed.
    #[serde(rename = "grade.ripple")]
    GradeRipple {
        /// The clip whose corrector changed.
        clip: ClipRef,
        /// The node stack layer of the grades, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        node: u32,
        /// The settings of the corrector before the changes, as
        /// `grade.copy` gives them.
        before: CopiedNode,
        /// The frame rate that `before` counts its frames at, as `grade.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
        /// The clips that take the changes. Not with `group`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// Ripple to every other clip in the active clip's color group
        /// (Ripple Node Changes to Current Group). Not with `clips`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        group: bool,
    },
    /// Append Node to Selected Clips: add a copy of a corrector of the
    /// grade of a clip to the grades of other clips. The copy takes the
    /// picture that each grade gave out, and gives the picture out. Its
    /// keyframes keep their frames.
    #[serde(rename = "grade.append_node")]
    GradeAppendNode {
        /// The clip whose corrector goes.
        clip: ClipRef,
        /// The node stack layer of the grades, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        node: u32,
        /// The clips that take the copy.
        clips: OneOrMany<ClipRef>,
    },
    /// Place the nodes of the grade of a clip, or with `timeline` of the
    /// timeline grade, in an even grid. Each node goes in the column of its
    /// longest path from the source. A chain stays on one row, and the
    /// inputs of a mixer go evenly above and below its row. Nodes that do
    /// not reach the output go in a row below.
    #[serde(rename = "grade.cleanup")]
    GradeCleanup {
        #[serde(flatten)]
        target: GradeTarget,
        /// The area for the places of the nodes, `[[x, y], [x, y]]` from
        /// its top left to its bottom right, in node places. The columns go
        /// evenly from its left to its right, and the rows from its top to
        /// its bottom. One column or one row goes to the middle. The nodes
        /// stay at least as far apart as without an area. Without it, the
        /// columns are one node place apart.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        area: Option<[[f64; 2]; 2]>,
    },
    /// Swap the settings of two correctors of the grade of a clip, or with
    /// `timeline` of the timeline grade: their values, their keyframes,
    /// their labels and whether each is on. Their places, numbers and
    /// links stay.
    #[serde(rename = "grade.swap")]
    GradeSwap {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
        with: u32,
    },
    /// Change the Input Sizing of a clip: a transform of its picture after
    /// its transform and its stabilization, before its effects and its
    /// grade. With keyframes, the change goes to the keyframe on or before
    /// `at`. Before the first keyframe, it goes to the values of the clip.
    /// Without keyframes, `at` changes nothing.
    #[serde(rename = "grade.sizing.set")]
    GradeSizingSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// Left out: the playhead. Needed with keyframes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: GradeSizingChange,
    },
    /// Add a keyframe at `at` to a corrector or a key mixer of the grade of
    /// a clip, or with `timeline` of the timeline grade. On a clip, it goes
    /// on the source frame of the clip at `at`. Without `node`, each
    /// corrector and each key mixer gets one. The node and each of its
    /// windows get one, or with `window` only that window.
    /// A new keyframe holds the values that the picture gets on its frame,
    /// with the `start` and `end` of the project's `dynamics_profile`. A
    /// keyframe already on that frame takes the `kind`. Returns the `frame`
    /// and the `nodes` that have the keyframe. With `edl`, returns the
    /// `frames` of the marks.
    #[serde(rename = "grade.keys.add")]
    GradeKeysAdd {
        #[serde(flatten)]
        target: GradeKeysTarget,
        /// The number of the corrector or the key mixer, from 1. Left out:
        /// each corrector and each key mixer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// Usual: `dynamic`.
        #[serde(default)]
        kind: GradeKeyKind,
        /// With `timeline`, in place of `at` and `kind`: Add EDL Marks on
        /// Tracks. A Static keyframe goes on each frame where a clip starts
        /// or ends on a video track, after the first frame and before the
        /// end. A node that has a keyframe on that frame keeps it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        edl: bool,
    },
    /// Change the kind, the `start` or the `end` of keyframes of the grade
    /// of a clip, or with `timeline` of the timeline grade: those on the
    /// `frames`, those at the timeline frames `at`, or, with neither, all
    /// of them. Without `node`, the keyframes of each corrector and each key
    /// mixer change.
    #[serde(rename = "grade.keys.set")]
    GradeKeysSet {
        #[serde(flatten)]
        target: GradeKeysTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frames of the keyframes: source frames on a clip, timeline
        /// frames on the timeline grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<OneOrMany<i64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<GradeKeyKind>,
        /// From 0 to 10, as the `start` of a keyframe.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<u8>,
        /// From 0 to 10, as the `end` of a keyframe.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<u8>,
    },
    /// Move keyframes of the grade of a clip, or with `timeline` of the
    /// timeline grade (those on the `frames`, those at the timeline frames
    /// `at`, or all of them) `by` timeline frames, or move the keyframes of
    /// one frame `to` a timeline frame. Without `node`, the keyframes of each
    /// corrector and each key mixer move. A node has one keyframe on a frame
    /// at most.
    #[serde(rename = "grade.keys.move")]
    GradeKeysMove {
        #[serde(flatten)]
        target: GradeKeysTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frames of the keyframes: source frames on a clip, timeline
        /// frames on the timeline grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<OneOrMany<i64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        /// Timeline frames. Negative moves them earlier.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<TimeSpec>,
    },
    /// Remove keyframes of the grade of a clip, or with `timeline` of the
    /// timeline grade: those on the `frames`, those at the timeline frames
    /// `at`, or, with neither, all of them. Without `node`, the keyframes of
    /// each corrector and each key mixer go. Before its first keyframe, a
    /// node has its own values.
    #[serde(rename = "grade.keys.remove")]
    GradeKeysRemove {
        #[serde(flatten)]
        target: GradeKeysTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frames of the keyframes: source frames on a clip, timeline
        /// frames on the timeline grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<OneOrMany<i64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        /// In place of `frames` and `at`: Delete EDL Marks on Tracks. Only
        /// the marks of `grade.keys.add` with `edl` go.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        edl: bool,
    },
    /// Add a window at its usual values to a corrector of the grade of a
    /// clip, or with `timeline` of the timeline grade. It goes last in the
    /// window list. Returns its `window` number, from 0.
    #[serde(rename = "grade.window.add")]
    GradeWindowAdd {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        shape: WindowKind,
    },
    /// Change values of a window of a corrector of the grade of a clip, or
    /// with `timeline` of the timeline grade. Each value given replaces its
    /// own, as `GradeWindow` says. With `frame_mode`, the change goes to the
    /// Frame mode keyframe of the window on `at` and blends to the keyframes
    /// next to it. A window with no Frame mode keyframe first gets one on
    /// the first frame of the clip.
    #[serde(rename = "grade.window.set")]
    GradeWindowSet {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The time whose keyframe changes. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// Frame mode: change the window on `at` only. It takes the numbers
        /// of a window: `size`, `aspect`, `pan`, `tilt`, `rotate`,
        /// `opacity`, `soft`, `inside`, `outside` and `points`. A new number
        /// of `points` acts as with Frame mode off. Off: the change acts on
        /// all frames, as in Clip mode.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        frame_mode: bool,
        #[serde(flatten)]
        change: Box<GradeWindowChange>,
    },
    /// Turn a circle, a linear window or a polygon of a corrector into a
    /// curve of the same shape, with no softness. The curve goes last in
    /// the window list, on. An added window goes away, and one of the
    /// first windows turns off. Returns the `window` number of the curve.
    #[serde(rename = "grade.window.convert")]
    GradeWindowConvert {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
    },
    /// Copy a window of a corrector of the grade of a clip, or with
    /// `timeline` of the timeline grade (Copy Window in the Window
    /// palette). Returns it as `settings`, with no track, ready for
    /// `grade.window.paste`. The GUI also keeps it on its clipboard.
    #[serde(rename = "grade.window.copy")]
    GradeWindowCopy {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The time whose keyframe gives the window. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Paste a copied window into a corrector of the grade of a clip, or
    /// with `timeline` of the timeline grade (Paste Window and Paste
    /// Append Window). Onto a window of the same shape, that window takes
    /// the copy; its name, its track and whether it is on stay. Else, or
    /// with `append`, the copy goes last in the window list, on, with no
    /// name and no track.
    /// Returns the `window` number that took it. Default: the GUI's
    /// clipboard.
    #[serde(rename = "grade.window.paste")]
    GradeWindowPaste {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The window that takes the copy, from 0. Needed without
        /// `append`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<usize>,
        /// The time whose keyframe takes the copy. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// Add the copy at the end of the window list.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        append: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settings: Option<GradeWindow>,
    },
    /// Remove a window that `grade.window.add` added to a corrector of the
    /// grade of a clip, or with `timeline` of the timeline grade. The
    /// windows after it move up. The first windows of a corrector stay.
    #[serde(rename = "grade.window.remove")]
    GradeWindowRemove {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
    },
    /// Put a track on a window of a corrector of the grade of a clip, or
    /// with `timeline` of the timeline grade. The key of the window then
    /// moves with it. The new track takes the place of the old one. The
    /// window values stay. The window gets Frame mode keyframes on the first
    /// and the last frame of the track, and on the first frame of the clip. `grade.get` shows the track of each window.
    /// A gradient window takes no track.
    #[serde(rename = "grade.window.track.set")]
    GradeWindowTrackSet {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        track: WindowTrack,
    },
    /// Add a Frame mode keyframe to a window of a corrector of the grade of
    /// a clip, or with `timeline` of the timeline grade. It keeps the values
    /// that the window has on its frame. A window with no Frame mode
    /// keyframe also gets one on the first frame of the clip.
    #[serde(rename = "grade.window.move.add")]
    GradeWindowMoveAdd {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The frame of the keyframe. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Delete the Frame mode keyframe of a window on a frame. The window
    /// values then blend between the keyframes that stay.
    #[serde(rename = "grade.window.move.remove")]
    GradeWindowMoveRemove {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The frame of the keyframe. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Take the track off a window of a corrector of the grade of a clip,
    /// or with `timeline` of the timeline grade. The Frame mode keyframes
    /// go too. The window then keeps the values of the first one on all
    /// frames. With `frames`, take off only the matrices of those frames,
    /// and keep the Frame mode keyframes. A frame in a gap then blends the
    /// matrices at the ends of the gap linearly. A track with no matrix left
    /// goes.
    #[serde(rename = "grade.window.track.clear")]
    GradeWindowTrackClear {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The first and the last source frame to clear, counted as the
        /// `first` of the track is. Left out: the whole track.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<[i64; 2]>,
    },
    /// Track a window of a corrector of the grade of a clip onto the
    /// picture of the clip before its grade. Points inside the window
    /// follow the picture from frame to frame, and each frame gets a
    /// matrix. The run starts from the matrix of its first frame, or from
    /// no move on a window with no track. It replaces the matrices of the
    /// frames that it reaches and keeps the others. It adds Frame mode
    /// keyframes on its first frame and on each frame where it stops. A
    /// stop keeps the frames that it tracked. Returns the `first` and the
    /// `last` source frame that the run reached, and `whole`, which is
    /// false after a stop.
    #[serde(rename = "grade.window.track.run")]
    GradeWindowTrackRun {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The frame where the run starts. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The ways the run goes from `at`. Usual: `both`.
        #[serde(default)]
        way: TrackWay,
        /// The most frames that the run goes in each `way`. With 1, it
        /// tracks one frame. Without it, the run goes to the end or to the
        /// start of the clip.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u32>,
        /// The moves that the run finds, at least one. A move that is not
        /// in the list stays as it is on the frame where the run starts.
        /// Left out: the boxes of the Tracker palette of the vidcut window,
        /// or all five with no window.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        finds: Option<Vec<WindowFind>>,
    },
    /// Magic Mask: click on a person or a thing in the frame, to add it to
    /// the mask of a corrector of the grade of a clip. A negative click
    /// takes the part under it away. The model reads the picture that comes
    /// into the corrector on that frame. A positive click outside the mask
    /// starts a new subject. A click on the mask of a subject changes that
    /// subject. A negative click outside the mask changes the last subject
    /// of the frame. On a frame with no click, it starts a new subject. The
    /// first click on a mask with no click gives its reference frame.
    /// Returns the `subject` and the number of the `click`.
    #[serde(rename = "grade.mask.click")]
    GradeMaskClick {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// The frame of the click. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The place of the click, `[x, y]`, from 0 to 1 across and down the
        /// frame.
        place: [f64; 2],
        /// A negative click: it takes the part under it away from its
        /// subject. Left out: a positive click, which adds the part.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        negative: bool,
        /// The subject of the click, from 1, in place of the subject under
        /// it. One more than the last subject starts a new subject.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<u32>,
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256. Without it, a missing
        /// model is an error that tells its size.
        #[serde(default)]
        download: bool,
    },
    /// Magic Mask: paint on the mask of a corrector of the grade of a clip,
    /// on one frame. An add stroke makes the mask 1 under it, and a
    /// subtract stroke makes it 0. The strokes act in their order, after
    /// the maps and before the Matte Finesse. A track keeps them. The mask
    /// needs a click first, and takes 256 strokes at most. Returns the
    /// number of the `stroke`.
    #[serde(rename = "grade.mask.paint")]
    GradeMaskPaint {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// The frame of the stroke. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The points of the middle line of the stroke, each `[x, y]` from 0
        /// to 1 across and down the frame. One point gives a dot, and 2048
        /// points are the most.
        points: Vec<[f64; 2]>,
        /// The width of the stroke, from 0 to 1, as a part of the frame
        /// width. A stroke is at least one pixel wide. The Brush Size of the
        /// palette starts at 0.0278.
        width: f64,
        /// A Subtract Paint Stroke. Left out: an Add Paint Stroke.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        subtract: bool,
    },
    /// Change the Magic Mask of a corrector of the grade of a clip: Invert
    /// Mask, Quality, the Matte Finesse, or one click. The masks of the
    /// changed click's subject come again from its clicks. A change of
    /// Quality makes the masks of all the clicks again with the other model,
    /// and deletes the paint strokes. A change of the Matte Finesse keeps
    /// the masks and the tracks.
    #[serde(rename = "grade.mask.set")]
    GradeMaskSet {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// Reset the Mask Settings: Quality `faster` and the usual Matte
        /// Finesse. All the tracked frames need a track again, also when no
        /// value changes. The other values of the request then apply.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reset: bool,
        #[serde(flatten)]
        change: Box<GradeMaskChange>,
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256.
        #[serde(default)]
        download: bool,
    },
    /// Delete one click of the Magic Mask of a corrector of the grade of a
    /// clip, the clicks and paint strokes of one frame, the clicks of a range
    /// of the timeline, or with none of them all the clicks and strokes. The
    /// clicks after a deleted click move up. The mask of its subject comes
    /// again from the clicks that stay. With no click left, the track goes,
    /// and Invert Mask, Quality and the Matte Finesse stay.
    #[serde(rename = "grade.mask.clear")]
    GradeMaskClear {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// The number of the click to delete, from 1. Left out: all the
        /// clicks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        click: Option<usize>,
        /// Delete the clicks and the paint strokes on this frame, in place
        /// of one `click`. A frame with neither is an error.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// With `to`: delete the clicks on the frames of the timeline from
        /// this time up to `to`, in place of `click` or `at`. A range with
        /// no click is an error.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<TimeSpec>,
        /// The end of the range of `from`. The click on the frame at `to`
        /// stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<TimeSpec>,
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256.
        #[serde(default)]
        download: bool,
    },
    /// Magic Mask: carry the subjects of the clicks on the reference frame
    /// through the frames before and after it. The model remembers each
    /// subject on the frames that it has seen, and finds it again on the
    /// next frame. Each frame that the track reaches gets a map of each
    /// subject. A frame with clicks of a subject keeps the map of its
    /// clicks. Past that frame, away from the reference frame, the track
    /// of the subject starts again from those clicks. A track replaces the
    /// maps of the frames that it reaches. A change of a click makes its
    /// frame and the tracked frames past it, away from the reference frame,
    /// need a track again. Returns the `subjects`, the first and the last
    /// frame of the track (`first`, `last`), and the count of the new
    /// `maps`.
    #[serde(rename = "grade.mask.track")]
    GradeMaskTrack {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// The ways the track goes from the reference frame. Usual: `both`.
        #[serde(default)]
        way: TrackWay,
        /// The most frames that the track goes in each `way`. With 0, the
        /// track reaches only the reference frame. Without it, the track
        /// goes to the start or the end of the clip.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u32>,
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256.
        #[serde(default)]
        download: bool,
    },
    /// Magic Mask: track again the frames that need a track, the red
    /// frames of the Overall Track bar. It goes through each Magic Mask of
    /// the clips of the timeline that are on. Each track starts at the
    /// reference frame of its mask and reaches the last red frame in each
    /// way. A mask with no click on its reference frame keeps its red
    /// frames. An export and a render do this first, when they make a
    /// picture. Returns the count of the `frames` that are no longer red.
    #[serde(rename = "grade.mask.retrack")]
    GradeMaskRetrack {
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256.
        #[serde(default)]
        download: bool,
    },
    /// The stills of the Gallery of the Color page, the oldest first. Each
    /// has its id, album, clip, timeline, frame, still ID (`number`), label
    /// and the path of its picture. `keyframes` tells if its clip grade has
    /// keyframes, and `timeline_keyframes` if its timeline grade has them.
    #[serde(rename = "gallery.get")]
    GalleryGet {},
    /// Grab Still: save a still of the frame `at` in the Gallery. Its
    /// picture is the frame of the timeline with all grades and the output
    /// LUT, at the size of the timeline. Its grades are those of the
    /// topmost clip there that takes a grade: each node stack layer of the
    /// clip grade, and the timeline grade, with their keyframes. The
    /// picture is a 32-bit float OpenEXR file in the `stills` folder, and
    /// stays there after an undo. Returns the id of the still as `still`.
    /// With `memory`, Save Memory: the still goes into that memory in place
    /// of an album, and replaces what the memory held. Then it returns the
    /// slot as `memory`.
    #[serde(rename = "gallery.grab")]
    GalleryGrab {
        /// The frame of the timeline. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The album that gets the still (`a1`). Left out: in a running
        /// GUI, the album that the Gallery shows; else the first album.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<AlbumId>,
        /// The mode of the node editor. With `pre_clip` or `post_clip`, the
        /// still keeps only that grade of the color group of the clip, and
        /// no timeline grade. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
        /// The slot of the memory that gets the still, from A to Z. Not
        /// with `album`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        memory: Option<char>,
    },
    /// Delete stills from the Gallery. Their pictures stay in the `stills`
    /// folder. Thus an undo gives the stills back whole.
    #[serde(rename = "gallery.remove")]
    GalleryRemove {
        /// The ids of the stills (`s1`).
        stills: OneOrMany<StillId>,
    },
    /// Move stills to another album of the Gallery.
    #[serde(rename = "gallery.move")]
    GalleryMove {
        /// The ids of the stills (`s1`).
        stills: OneOrMany<StillId>,
        /// The id of the album (`a1`).
        album: AlbumId,
    },
    /// Export Gallery stills to disk: an image file in `format` and a matching
    /// `.drx` grade sidecar (or `.drx` only when `format` is `drx`). `path` is
    /// a file path for one still or a destination folder for one or more
    /// stills. `with_display_lut` bakes the project's viewer or monitor LUT
    /// into the exported image pixels.
    #[serde(rename = "gallery.export")]
    GalleryExport {
        /// Still ids (`s1`, `pg1`). Left out, exports every still of `album`
        /// (or of the open/first album).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stills: Option<OneOrMany<StillId>>,
        /// Album to export when `stills` is empty.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<AlbumId>,
        /// Destination file path (for one still) or folder.
        path: PathBuf,
        /// Output format: `dpx`, `cin`, `tiff`, `jpeg`, `png`, `ppm`, `bmp`,
        /// `xpm`, `exr` or `drx` (grade only). Left out, taken from `path`'s
        /// extension or `dpx`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::StillFormat>,
        /// Optional filename prefix when exporting to a folder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prefix: Option<String>,
        /// Include each still's label in its filename. Left out, follows the
        /// project's `use_labels_on_still_export` setting.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        use_labels: Option<bool>,
        /// Bake the project's viewer or monitor LUT into the exported image.
        #[serde(default)]
        with_display_lut: bool,
    },
    /// Import Gallery stills from disk into `album` (default: open album in
    /// the GUI, else the first still album). Each path may be an image file, a
    /// `.drx` sidecar, or both: matching stems in the same folder pair into
    /// one still. `with_output_lut` applies a matching LUT file in the same
    /// folder (or `output_lut`) when decoding the image. Returns the imported
    /// still ids.
    #[serde(rename = "gallery.import")]
    GalleryImport {
        /// File paths to import (`.drx`, `.dpx`, `.cin`, `.tif`, `.jpg`,
        /// `.png`, `.ppm`, `.bmp`, `.xpm`, `.exr`).
        paths: OneOrMany<PathBuf>,
        /// Target still or PowerGrade album id (`a1`, `p1`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<AlbumId>,
        /// Apply a matching LUT file in the same folder (or `output_lut`) when
        /// decoding imported images.
        #[serde(default)]
        with_output_lut: bool,
        /// Explicit LUT file to bake into imported images.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_lut: Option<PathBuf>,
    },
    /// The still albums of the Gallery, in the order they were made. Each
    /// has its id, its name and its count of stills.
    #[serde(rename = "gallery.album.list")]
    GalleryAlbumList {},
    /// Add Still Album or Add PowerGrade Album: add an empty album after
    /// the others. Left out, the name is Stills or PowerGrade and the next
    /// number. Returns the id of the album as `album`.
    #[serde(rename = "gallery.album.add")]
    GalleryAlbumAdd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// `still` for a project album or `powergrade` for a shared
        /// PowerGrade album. Left out: `still`.
        #[serde(default)]
        kind: vidcut_project::model::AlbumKind,
    },
    /// Rename an album of the Gallery.
    #[serde(rename = "gallery.album.rename")]
    GalleryAlbumRename {
        /// The id of the album (`a1`).
        album: AlbumId,
        name: String,
    },
    /// Remove Current Album: delete an album and each still in it. The
    /// pictures stay in the `stills` folder. Thus an undo gives the album
    /// back whole. The last album stays.
    #[serde(rename = "gallery.album.remove")]
    GalleryAlbumRemove {
        /// The id of the album (`a1`).
        album: AlbumId,
    },
    /// Apply Grade: give clips the grade of a still. With the `clip` grade,
    /// the clip grade of the still, with each node stack layer, replaces
    /// the whole clip grade of each clip, or only `layer` when `layer` is
    /// given (Apply Active Layer). `keyframes` places its keyframes.
    /// The project's `preserve_nodes` keeps the first nodes of each clip.
    /// With `pre_clip` or `post_clip`, layer 1 of the clip grade of the
    /// still replaces that grade of the color group of each clip, with no
    /// keyframes: each corrector keeps the values of the grabbed frame.
    /// With the `timeline` grade, the timeline grade of the still
    /// replaces the timeline grade of the open timeline, using `keyframes`.
    #[serde(rename = "gallery.apply")]
    GalleryApply {
        /// The id of the still (`s1`).
        still: StillId,
        /// The clips that get the clip grade. Left out: in a running GUI,
        /// the clips selected in the Thumbnail timeline and the clip at the
        /// playhead; else the topmost clip at the playhead that takes a
        /// grade. With `current_frame`, the clip at `at`. Not with the
        /// `timeline` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The grade that changes. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
        /// Replace only this node stack layer from the still's matching
        /// layer (Apply Active Layer). Only with the `clip` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// How the keyframes of the grade go to each target. Left out:
        /// the project's `apply_keys`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keyframes: Option<vidcut_project::model::ApplyKeys>,
        /// With `current_frame`: the frame of the timeline that the grabbed
        /// frame goes on. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Append Node Graph: add the nodes of a still after the output of
    /// grades, or insert them onto a picture link (`to_node`). With
    /// `compound`, wraps the still's nodes in one Compound Node. With the
    /// `clip` grade, the nodes of the same node stack layer of the clip
    /// grade of the still go to clips. With `pre_clip` or `post_clip`, the
    /// nodes of layer 1 go to that grade of the color group of each clip,
    /// with the values of the grabbed frame and no keyframes. With the
    /// `timeline` grade, the nodes of the timeline grade of the still go to
    /// the timeline grade of the open timeline. Keyframes keep their raw
    /// frames.
    #[serde(rename = "gallery.append")]
    GalleryAppend {
        /// The id of the still (`s1`).
        still: StillId,
        /// The clips that get the nodes. Left out: the topmost clip at the
        /// playhead that takes a grade. Not with the `timeline` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The node stack layer, from 1 to the project's `node_stack_layers`
        /// count. Only with the `clip` grade. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The grade that changes. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
        /// Insert on the picture link feeding this node (`0` for the graph
        /// output) instead of appending after the output.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_node: Option<u32>,
        /// Input slot on `to_node` when inserting onto a link. Left out: 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_input: Option<usize>,
        /// Wrap the still's node graph into one Compound Node.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        compound: bool,
    },
    /// The color groups of the project, in the order they were made. Each
    /// has its id, its name and the clips of the open timeline in it.
    /// `pre_clip` and `post_clip` tell if it has that grade. `versions` has
    /// the names of its versions, and `version` the number of the version
    /// in use.
    #[serde(rename = "color_group.get")]
    ColorGroupGet {},
    /// Add into a New Group: make a color group of clips. A clip in another
    /// group leaves that group. Returns the id of the group as `group`.
    #[serde(rename = "color_group.add")]
    ColorGroupAdd {
        clips: OneOrMany<ClipRef>,
        /// Left out: the name of the newest group with its last number one
        /// higher, as H3 after H2 and T8 after T007. With no number at its
        /// end: that name, a space and 1, as Look 1 after Look. With no
        /// group: Group 1. A name that a group has gets the next number.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Assign to Group: put clips in a color group. A clip in another group
    /// leaves that group, and that group stays.
    #[serde(rename = "color_group.assign")]
    ColorGroupAssign {
        /// The id of the group (`cg1`).
        group: ColorGroupId,
        clips: OneOrMany<ClipRef>,
    },
    /// Remove from Group: take clips out of their color groups. Each clip
    /// keeps its clip grade, and each group stays.
    #[serde(rename = "color_group.unassign")]
    ColorGroupUnassign { clips: OneOrMany<ClipRef> },
    /// Rename a color group.
    #[serde(rename = "color_group.rename")]
    ColorGroupRename {
        /// The id of the group (`cg1`).
        group: ColorGroupId,
        name: String,
    },
    /// Delete a color group. Its clips, on each timeline, leave it and keep
    /// their clip grades.
    #[serde(rename = "color_group.remove")]
    ColorGroupRemove {
        /// The id of the group (`cg1`).
        group: ColorGroupId,
    },
    /// Collapse Group Grades: layer 1 of the clip grade of each clip gets
    /// the nodes of the Pre-Clip grade before its nodes, and the nodes of
    /// the Post-Clip grade after them. Each clip then leaves its group.
    #[serde(rename = "color_group.collapse")]
    ColorGroupCollapse { clips: OneOrMany<ClipRef> },
    /// Create New Version: add a version of the grades of a color group, a
    /// copy of the version in use. The group then uses the new version, the
    /// last in its list.
    #[serde(rename = "color_group.version.add")]
    ColorGroupVersionAdd {
        /// The id of the group (`cg1`).
        group: ColorGroupId,
        /// Left out: `Version` and the lowest number that gives a name that
        /// no version of the group has.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Load a version of the grades of a color group: its Pre-Clip grade
    /// and its Post-Clip grade. The version that the group leaves keeps its
    /// grades.
    #[serde(rename = "color_group.version.load")]
    ColorGroupVersionLoad {
        /// The id of the group (`cg1`).
        group: ColorGroupId,
        /// The number of the version, from 1.
        version: usize,
    },
    /// Rename a version of the grades of a color group.
    #[serde(rename = "color_group.version.rename")]
    ColorGroupVersionRename {
        /// The id of the group (`cg1`).
        group: ColorGroupId,
        /// The number of the version, from 1.
        version: usize,
        name: String,
    },
    /// Delete versions of the grades of a color group. The version in use
    /// stays.
    #[serde(rename = "color_group.version.remove")]
    ColorGroupVersionRemove {
        /// The id of the group (`cg1`).
        group: ColorGroupId,
        /// The number of the version, from 1: not the version in use. Left
        /// out: each version but the version in use, which then becomes
        /// version 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<usize>,
    },
    /// Next Version of a color group: the group loads the version after the
    /// version in use. On its last version, it loads its first version.
    #[serde(rename = "color_group.version.next")]
    ColorGroupVersionNext {
        /// The id of the group (`cg1`).
        group: ColorGroupId,
    },
    /// Previous Version of a color group: the group loads the version
    /// before the version in use. On its first version, it loads its last
    /// version.
    #[serde(rename = "color_group.version.previous")]
    ColorGroupVersionPrevious {
        /// The id of the group (`cg1`).
        group: ColorGroupId,
    },
    /// Add a version of the grade of each clip: a copy of the version in
    /// use, with its keyframes and its tracks. Each clip then uses the new
    /// version, the last in its list. Clips of one media item get one new
    /// remote version.
    #[serde(rename = "grade.version.add")]
    GradeVersionAdd {
        clips: OneOrMany<ClipRef>,
        /// Left out: `Version` and the number of versions of its kind with
        /// the new one, or the next number that no version of that kind
        /// has as its name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Copy the first mark only: each node and each window of the new
        /// version keeps only its first keyframe.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        first_mark_only: bool,
        /// The kind of the version. Left out: the kind of the version in
        /// use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
    },
    /// Load a version: each clip uses that version of its grade. The
    /// version that it leaves keeps its grade.
    #[serde(rename = "grade.version.load")]
    GradeVersionLoad {
        clips: OneOrMany<ClipRef>,
        /// The number of the version, from 1. Version 1 is the default
        /// version.
        version: usize,
        /// The kind of the version. Left out: the kind of the version in
        /// use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
    },
    /// Rename a version of the grade of each clip. A remote version gets
    /// the name for each clip of its media.
    #[serde(rename = "grade.version.rename")]
    GradeVersionRename {
        clips: OneOrMany<ClipRef>,
        /// The number of the version, from 1.
        version: usize,
        name: String,
        /// The kind of the version. Left out: the kind of the version in
        /// use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
    },
    /// Render Disabled and Enable Flat Pass of a version of the grade of
    /// each clip. A remote version has them for each clip of its media.
    #[serde(rename = "grade.version.set")]
    GradeVersionSet {
        clips: OneOrMany<ClipRef>,
        /// The number of the version, from 1.
        version: usize,
        /// The kind of the version. Left out: the kind of the version in
        /// use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
        /// Render Disabled: Commercial Workflow leaves the version out.
        /// Left out: as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        render_disabled: Option<bool>,
        /// Enable Flat Pass: with `video.flat_pass` `clip`, the version
        /// renders with no grade. Left out: as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flat_pass: Option<bool>,
    },
    /// Delete versions of the grade of each clip. The version in use stays,
    /// and so does a remote version that another clip uses.
    #[serde(rename = "grade.version.remove")]
    GradeVersionRemove {
        clips: OneOrMany<ClipRef>,
        /// The number of the version, from 1: not a version in use. Left
        /// out: each version but the versions in use. The version in use
        /// then becomes version 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<usize>,
        /// The kind of the versions. Left out: with `version`, the kind of
        /// the version in use; without it, both kinds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
    },
    /// Next Version: each clip loads the version after the version in use, of
    /// the same kind. A clip on its last version loads its first version.
    #[serde(rename = "grade.version.next")]
    GradeVersionNext { clips: OneOrMany<ClipRef> },
    /// Previous Version: each clip loads the version before the version in
    /// use, of the same kind. A clip on its first version loads its last
    /// version.
    #[serde(rename = "grade.version.previous")]
    GradeVersionPrevious { clips: OneOrMany<ClipRef> },
    /// Delete Unused Versions: delete the versions of the kind in use that
    /// no clip uses. The version in use then becomes version 1.
    #[serde(rename = "grade.version.remove_unused")]
    GradeVersionRemoveUnused { clips: OneOrMany<ClipRef> },
    /// Copy to Local: copy a remote version of each clip into its last
    /// local version, which keeps its name. Each clip then uses that local
    /// version.
    #[serde(rename = "grade.version.to_local")]
    GradeVersionToLocal {
        clips: OneOrMany<ClipRef>,
        /// The number of the remote version, from 1. Left out: the version
        /// in use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<usize>,
    },
    /// Use Local Grades or Use Remote Grades: each clip of the timeline
    /// uses version 1 of that kind. A clip with no version of that kind
    /// gets an ungraded version 1.
    #[serde(rename = "grade.version.use")]
    GradeVersionUse { kind: VersionKind },
    /// Copy Remote Grades to Local, or Copy Local Grades to Remote: each
    /// clip of the timeline copies its grade into a version of the other
    /// kind, and then uses it. A remote grade goes into the last local
    /// version. A local grade goes into the last remote version of the
    /// media, and for clips of one media item, the last clip of the
    /// timeline gives it.
    #[serde(rename = "grade.version.copy")]
    GradeVersionCopy {
        /// The kind that gets the grades.
        to: VersionKind,
    },
    /// Change Label: give a still a label. The label shows under its still
    /// ID. An empty label takes the label away.
    #[serde(rename = "gallery.label")]
    GalleryLabel {
        /// The id of the still (`s1`).
        still: StillId,
        label: String,
    },
    /// The memories of the Gallery, in the order of their slots. Each has
    /// its slot, clip, timeline, frame and the path of its picture.
    /// `keyframes` tells if its clip grade has keyframes, and
    /// `timeline_keyframes` if its timeline grade has them.
    #[serde(rename = "gallery.memory.list")]
    GalleryMemoryList {},
    /// Load Memory: give clips the grade of a memory. With the `clip` grade,
    /// the node stack layer `layer` of the memory replaces that layer of
    /// each clip, and the other layers stay. A memory of a project with one
    /// layer gives that layer. With the `timeline` grade, the timeline grade
    /// of the memory replaces the timeline grade of the open timeline. A
    /// grade with keyframes is refused.
    #[serde(rename = "gallery.memory.load")]
    GalleryMemoryLoad {
        /// The slot of the memory, from A to Z.
        memory: char,
        /// The clips that get the clip grade. Left out: in a running GUI,
        /// the clips selected in the Thumbnail timeline and the clip at the
        /// playhead; else the topmost clip at the playhead that takes a
        /// grade. Not with the `timeline` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The node stack layer, from 1 to the project's `node_stack_layers`
        /// count. Not with the `timeline` grade. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The grade that changes. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
    },
    /// Apply Grade of a memory: as `gallery.apply`, with the grades of a
    /// memory.
    #[serde(rename = "gallery.memory.apply")]
    GalleryMemoryApply {
        /// The slot of the memory, from A to Z.
        memory: char,
        /// The clips that get the clip grade. Left out: in a running GUI,
        /// the clips selected in the Thumbnail timeline and the clip at the
        /// playhead; else the topmost clip at the playhead that takes a
        /// grade. With `current_frame`, the clip at `at`. Not with the
        /// `timeline` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The grade that changes. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
        /// Replace only this node stack layer from the memory's matching
        /// layer (Apply Active Layer). Only with the `clip` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// How the keyframes of the grade go to each target. Left out:
        /// the project's `apply_keys`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keyframes: Option<vidcut_project::model::ApplyKeys>,
        /// With `current_frame`: the frame of the timeline that the grabbed
        /// frame goes on, in each clip. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Copy a still into a memory. It replaces what the memory held. The
    /// still stays in its album.
    #[serde(rename = "gallery.memory.copy")]
    GalleryMemoryCopy {
        /// The id of the still (`s1` or `pg1`).
        still: StillId,
        /// The slot of the memory, from A to Z.
        memory: char,
    },
    /// Copy a memory into a Gallery album as a still. The memory stays in
    /// its slot. Returns the id of the new still as `still`.
    #[serde(rename = "gallery.memory.to_still")]
    GalleryMemoryToStill {
        /// The slot of the memory, from A to Z.
        memory: char,
        /// The target album (`a1` or `p1`). Left out: in a running GUI, the
        /// open album; else the first still album.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<AlbumId>,
    },
    /// Clear: empty a memory. Its picture stays in the `stills` folder.
    #[serde(rename = "gallery.memory.clear")]
    GalleryMemoryClear {
        /// The slot of the memory, from A to Z.
        memory: char,
    },
}

impl Area for ColorCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::GradeGet { .. } => "grade.get",
            Self::GradeSet { .. } => "grade.set",
            Self::GradeClear { .. } => "grade.clear",
            Self::GradePrinter { .. } => "grade.printer",
            Self::GradeAutoColor { .. } => "grade.auto_color",
            Self::GradeQualifierPick { .. } => "grade.qualifier.pick",
            Self::GradeAdd { .. } => "grade.add",
            Self::GradeEffectAdd { .. } => "grade.effect.add",
            Self::GradeEffectSet { .. } => "grade.effect.set",
            Self::GradeEffectKey { .. } => "grade.effect.key",
            Self::GradeEffectReset { .. } => "grade.effect.reset",
            Self::GradeEffectRemove { .. } => "grade.effect.remove",
            Self::GradeRemove { .. } => "grade.remove",
            Self::GradeConnect { .. } => "grade.connect",
            Self::GradeInputRemove { .. } => "grade.input.remove",
            Self::GradeAlphaAdd { .. } => "grade.alpha.add",
            Self::GradeAlphaRemove { .. } => "grade.alpha.remove",
            Self::GradeCopy { .. } => "grade.copy",
            Self::GradeApply { .. } => "grade.apply",
            Self::GradePaste { .. } => "grade.paste",
            Self::GradeShare { .. } => "grade.share",
            Self::GradeUnshare { .. } => "grade.unshare",
            Self::GradeSharedAdd { .. } => "grade.shared.add",
            Self::GradeSharedDelete { .. } => "grade.shared.delete",
            Self::GradeRipple { .. } => "grade.ripple",
            Self::GradeAppendNode { .. } => "grade.append_node",
            Self::GradeCleanup { .. } => "grade.cleanup",
            Self::GradeSwap { .. } => "grade.swap",
            Self::GradeSizingSet { .. } => "grade.sizing.set",
            Self::GradeKeysAdd { .. } => "grade.keys.add",
            Self::GradeKeysSet { .. } => "grade.keys.set",
            Self::GradeKeysMove { .. } => "grade.keys.move",
            Self::GradeKeysRemove { .. } => "grade.keys.remove",
            Self::GradeWindowAdd { .. } => "grade.window.add",
            Self::GradeWindowSet { .. } => "grade.window.set",
            Self::GradeWindowConvert { .. } => "grade.window.convert",
            Self::GradeWindowCopy { .. } => "grade.window.copy",
            Self::GradeWindowPaste { .. } => "grade.window.paste",
            Self::GradeWindowRemove { .. } => "grade.window.remove",
            Self::GradeWindowTrackSet { .. } => "grade.window.track.set",
            Self::GradeWindowMoveAdd { .. } => "grade.window.move.add",
            Self::GradeWindowMoveRemove { .. } => "grade.window.move.remove",
            Self::GradeWindowTrackClear { .. } => "grade.window.track.clear",
            Self::GradeWindowTrackRun { .. } => "grade.window.track.run",
            Self::GradeMaskClick { .. } => "grade.mask.click",
            Self::GradeMaskPaint { .. } => "grade.mask.paint",
            Self::GradeMaskSet { .. } => "grade.mask.set",
            Self::GradeMaskClear { .. } => "grade.mask.clear",
            Self::GradeMaskTrack { .. } => "grade.mask.track",
            Self::GradeMaskRetrack { .. } => "grade.mask.retrack",
            Self::GalleryGet {} => "gallery.get",
            Self::GalleryGrab { .. } => "gallery.grab",
            Self::GalleryRemove { .. } => "gallery.remove",
            Self::GalleryMove { .. } => "gallery.move",
            Self::GalleryExport { .. } => "gallery.export",
            Self::GalleryImport { .. } => "gallery.import",
            Self::GalleryAlbumList {} => "gallery.album.list",
            Self::GalleryAlbumAdd { .. } => "gallery.album.add",
            Self::GalleryAlbumRename { .. } => "gallery.album.rename",
            Self::GalleryAlbumRemove { .. } => "gallery.album.remove",
            Self::GalleryApply { .. } => "gallery.apply",
            Self::GalleryAppend { .. } => "gallery.append",
            Self::ColorGroupGet {} => "color_group.get",
            Self::ColorGroupAdd { .. } => "color_group.add",
            Self::ColorGroupAssign { .. } => "color_group.assign",
            Self::ColorGroupUnassign { .. } => "color_group.unassign",
            Self::ColorGroupRename { .. } => "color_group.rename",
            Self::ColorGroupRemove { .. } => "color_group.remove",
            Self::ColorGroupCollapse { .. } => "color_group.collapse",
            Self::ColorGroupVersionAdd { .. } => "color_group.version.add",
            Self::ColorGroupVersionLoad { .. } => "color_group.version.load",
            Self::ColorGroupVersionRename { .. } => "color_group.version.rename",
            Self::ColorGroupVersionRemove { .. } => "color_group.version.remove",
            Self::ColorGroupVersionNext { .. } => "color_group.version.next",
            Self::ColorGroupVersionPrevious { .. } => "color_group.version.previous",
            Self::GradeVersionAdd { .. } => "grade.version.add",
            Self::GradeVersionLoad { .. } => "grade.version.load",
            Self::GradeVersionRename { .. } => "grade.version.rename",
            Self::GradeVersionSet { .. } => "grade.version.set",
            Self::GradeVersionRemove { .. } => "grade.version.remove",
            Self::GradeVersionNext { .. } => "grade.version.next",
            Self::GradeVersionPrevious { .. } => "grade.version.previous",
            Self::GradeVersionRemoveUnused { .. } => "grade.version.remove_unused",
            Self::GradeVersionToLocal { .. } => "grade.version.to_local",
            Self::GradeVersionUse { .. } => "grade.version.use",
            Self::GradeVersionCopy { .. } => "grade.version.copy",
            Self::GalleryLabel { .. } => "gallery.label",
            Self::GalleryMemoryList {} => "gallery.memory.list",
            Self::GalleryMemoryLoad { .. } => "gallery.memory.load",
            Self::GalleryMemoryApply { .. } => "gallery.memory.apply",
            Self::GalleryMemoryCopy { .. } => "gallery.memory.copy",
            Self::GalleryMemoryToStill { .. } => "gallery.memory.to_still",
            Self::GalleryMemoryClear { .. } => "gallery.memory.clear",
        }
    }

    fn reads(&self) -> bool {
        matches!(
            self,
            Self::GradeCopy { .. }
                | Self::GradeWindowCopy { .. }
                | Self::GalleryGet {}
                | Self::GalleryExport { .. }
                | Self::GalleryAlbumList {}
                | Self::ColorGroupGet {}
                | Self::GalleryMemoryList {}
                | Self::GradeGet { .. }
        )
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::GalleryExport { path, .. } => vec![path],
            Self::GalleryImport {
                paths, output_lut, ..
            } => paths
                .iter_mut()
                .chain(output_lut.iter_mut().filter(|p| !p.as_os_str().is_empty()))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn clip_ids(&self, out: &mut Vec<ClipId>) {
        match self {
            Self::GradeGet { target, .. }
            | Self::GradeAdd { target, .. }
            | Self::GradeEffectAdd { target, .. }
            | Self::GradeEffectKey { target, .. }
            | Self::GradeEffectReset { target, .. }
            | Self::GradeEffectRemove { target, .. }
            | Self::GradeRemove { target, .. }
            | Self::GradeConnect { target, .. }
            | Self::GradeInputRemove { target, .. }
            | Self::GradeCopy { target, .. }
            | Self::GradeShare { target, .. }
            | Self::GradeSharedAdd { target, .. }
            | Self::GradeCleanup { target, .. }
            | Self::GradeSwap { target, .. }
            | Self::GradeWindowAdd { target, .. }
            | Self::GradeWindowConvert { target, .. }
            | Self::GradeWindowCopy { target, .. }
            | Self::GradeWindowPaste { target, .. }
            | Self::GradeWindowRemove { target, .. } => {
                if let Some(clip) = &target.clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::GradeEffectSet { target, change, .. } => {
                if let Some(clip) = &target.clip {
                    push_clip_ref(clip, out);
                }
                if let Some(Some(mask)) = &change.mask {
                    push_follow(&mask.follow, out);
                }
            }
            Self::GradeWindowSet { target, change, .. } => {
                if let Some(clip) = &target.clip {
                    push_clip_ref(clip, out);
                }
                push_follow(&change.follow, out);
            }
            Self::GradeSet { target, .. }
            | Self::GradeClear { target, .. }
            | Self::GradePrinter { target, .. }
            | Self::GradePaste { target, .. } => {
                if let Some(clips) = &target.clips {
                    push_clip_refs(clips.iter(), out);
                }
            }
            Self::GradeAutoColor { target, .. } | Self::GradeQualifierPick { target, .. } => {
                if let Some(clip) = &target.clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::GradeAlphaAdd { target } | Self::GradeAlphaRemove { target } => {
                if let Some(clip) = &target.clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::GradeUnshare { target, .. }
            | Self::GradeWindowTrackSet { target, .. }
            | Self::GradeWindowMoveAdd { target, .. }
            | Self::GradeWindowMoveRemove { target, .. }
            | Self::GradeWindowTrackClear { target, .. } => {
                if let Some(clip) = &target.clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::GradeKeysAdd { target, .. }
            | Self::GradeKeysSet { target, .. }
            | Self::GradeKeysMove { target, .. }
            | Self::GradeKeysRemove { target, .. } => {
                if let Some(clip) = &target.clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::GradeMaskClick { target, .. }
            | Self::GradeMaskPaint { target, .. }
            | Self::GradeMaskSet { target, .. }
            | Self::GradeMaskClear { target, .. }
            | Self::GradeMaskTrack { target, .. } => {
                if let Some(clip) = &target.clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::GradeSizingSet {
                clip: Some(clip), ..
            }
            | Self::GradeWindowTrackRun {
                clip: Some(clip), ..
            } => push_clip_ref(clip, out),
            Self::GradeApply { from, clips, .. } => {
                if let Some(from) = from {
                    push_clip_ref(from, out);
                }
                if let Some(clips) = clips {
                    push_clip_refs(clips.iter(), out);
                }
            }
            Self::GradeRipple { clip, clips, .. } => {
                push_clip_ref(clip, out);
                if let Some(clips) = clips {
                    push_clip_refs(clips.iter(), out);
                }
            }
            Self::GradeAppendNode { clip, clips, .. } => {
                push_clip_ref(clip, out);
                push_clip_refs(clips.iter(), out);
            }
            Self::GalleryApply {
                clips: Some(clips), ..
            }
            | Self::GalleryAppend {
                clips: Some(clips), ..
            }
            | Self::GalleryMemoryLoad {
                clips: Some(clips), ..
            }
            | Self::GalleryMemoryApply {
                clips: Some(clips), ..
            } => push_clip_refs(clips.iter(), out),
            Self::ColorGroupAdd { clips, .. }
            | Self::ColorGroupAssign { clips, .. }
            | Self::ColorGroupUnassign { clips }
            | Self::ColorGroupCollapse { clips }
            | Self::GradeVersionAdd { clips, .. }
            | Self::GradeVersionLoad { clips, .. }
            | Self::GradeVersionRename { clips, .. }
            | Self::GradeVersionSet { clips, .. }
            | Self::GradeVersionRemove { clips, .. }
            | Self::GradeVersionNext { clips }
            | Self::GradeVersionPrevious { clips }
            | Self::GradeVersionRemoveUnused { clips }
            | Self::GradeVersionToLocal { clips, .. } => push_clip_refs(clips.iter(), out),
            _ => {}
        }
    }
}
