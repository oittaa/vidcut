use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::BlendMode;

use super::*;

patch_struct! {
    pub struct GradeTarget {
        clip: ClipRef,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        layer: usize,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        group: GroupGrade,
        ;
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
    }

    pub struct GradeTargets {
        clips: OneOrMany<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        layer: usize,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `timeline` or `layer`.
        group: GroupGrade,
        ;
        /// The timeline grade of the open timeline, in place of clips.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
    }

    pub struct GradeTimelineTarget {
        clip: ClipRef,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        layer: usize,
        ;
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
    }

    pub struct GradeKeysTarget {
        clip: ClipRef,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Not with `timeline`. Left out: layer 1.
        layer: usize,
        /// With `node`: only the keyframes of this window of the node, in
        /// its own track. Left out: the keyframes of the node and of each of
        /// its windows.
        window: usize,
        ;
        /// The timeline grade of the open timeline, in place of a clip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timeline: bool,
        /// The Input Sizing keyframes of the clip, in the Sizing track, in
        /// place of the keyframes of the nodes. Not with `timeline`, `layer`,
        /// `node` or `window`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sizing: bool,
    }

    pub struct GradeClipTarget {
        clip: ClipRef,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        layer: usize,
    }

    pub struct GradeMaskTarget {
        clip: ClipRef,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        layer: usize,
        /// The number of the corrector, from 1. Left out: node 1.
        node: u32,
    }

    pub struct GradeGroupTarget {
        clip: ClipRef,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        layer: usize,
        /// The Pre-Clip or Post-Clip grade of the color group of the clip,
        /// in place of its clip grade. Not with `layer`.
        group: GroupGrade,
    }

    #[derive(Copy)]
    pub struct GradeSizingChange {
        /// How far the picture moves to the right, in widths of the frame,
        /// from -4 to 4.
        pan: f64,
        /// How far the picture moves up, in heights of the frame, from -4 to
        /// 4.
        tilt: f64,
        /// From 0.25 to 4, about the middle of the frame.
        zoom: f64,
        /// Degrees clockwise about the middle of the frame.
        rotate: f64,
        /// From 0.25 to 4.
        width: f64,
        /// From 0.25 to 4.
        height: f64,
        /// Forward and backward lean about the horizontal middle, from -1.5 to
        /// 1.5. Positive pitch puts the top farther away.
        pitch: f64,
        /// Side-to-side lean about the vertical middle, from -1.5 to 1.5.
        /// Positive yaw puts the left closer.
        yaw: f64,
        flip_horizontal: bool,
        flip_vertical: bool,
    }

    pub struct GradeWindowChange {
        on: bool,
        name: String,
        invert: bool,
        mask: bool,
        size: f64,
        aspect: f64,
        pan: f64,
        tilt: f64,
        rotate: f64,
        opacity: f64,
        /// One value for a circle, a curve or a gradient. Four for a linear
        /// window: left, top, right and bottom.
        soft: Vec<f64>,
        /// A polygon or a curve only.
        inside: f64,
        /// A polygon or a curve only.
        outside: f64,
        /// The corners of a polygon, 3 to 128. The four corners of a
        /// linear window: bottom left, top left, top right, bottom right.
        /// Three for each point of a curve: the in handle, the point and
        /// the out handle.
        points: Vec<[f64; 2]>,
        /// A curve only: the inner softness point of each point, as a move
        /// from that point. `inside` puts them back on an even edge, and so
        /// does a new number of `points` without `inner`.
        inner: Vec<[f64; 2]>,
        /// A curve only: the outer softness point of each point, as
        /// `inner`. `outside` puts them back on an even edge.
        outer: Vec<[f64; 2]>,
        /// Auto-Keyframe of the window: on, a change on a frame where the
        /// window has no keyframe first adds a Dynamic keyframe there. Not
        /// with `frame_mode`.
        auto_key: bool,
        ;
        /// Follow a tracked motion path on this clip or another clip; null
        /// takes it off. Not on a gradient window, and not with `frame_mode`.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        follow: Option<Option<Box<PathFollowSet>>>,
    }

    pub struct GradeMaskChange {
        /// Invert Mask: the mask is where the subjects are not.
        invert: bool,
        /// Quality: `faster` gives a looser mask quickly, `better` more
        /// detail.
        quality: crate::model::MaskQuality,
        /// Matte Finesse Mode: `shrink`, `grow`, `opening` or `closing`.
        mode: crate::model::MorphMode,
        /// Matte Finesse Shape: `square`, `circle` or `diamond`.
        shape: crate::model::MorphShape,
        /// Matte Finesse Radius, from 0 to 5.
        radius: u32,
        /// Matte Finesse Iterations, from 1 to 30.
        iterations: u32,
        /// Matte Finesse Blur Radius, from 0 to 2000, in steps of 0.1.
        blur_radius: f64,
        /// Matte Finesse In/Out Ratio, from -100 to 100, in steps of 0.1.
        in_out_ratio: f64,
        /// Matte Finesse Black Clip, from 0 to 100, in steps of 0.1.
        black_clip: f64,
        /// Matte Finesse White Clip, from 0 to 100, in steps of 0.1.
        white_clip: f64,
        /// The number of the click that changes, from 1, in the order of the
        /// clicks.
        click: usize,
        /// With `click`: the click on or off.
        on: bool,
        /// With `click`: the new place of the click, `[x, y]`, from 0 to 1.
        place: [f64; 2],
        /// With `click`: a negative or a positive click.
        negative: bool,
    }
}

patch_struct! {
    /// The values of a primary correction to change. Each value given replaces
    /// its own.
    pub struct GradeChange {
        /// Lift of red, green, blue and the master.
        lift: [f64; 4],
        /// Gamma of red, green, blue and the master.
        gamma: [f64; 4],
        /// Gain of red, green, blue and the master.
        gain: [f64; 4],
        /// Offset of red, green and blue. 25 for none.
        offset: [f64; 3],
        /// Contrast about the pivot, from 0 to 2. 1 for none.
        contrast: f64,
        /// The pivot of the contrast, from 0 to 1.
        pivot: f64,
        /// Saturation, from 0 to 100. 50 for none.
        saturation: f64,
        /// Hue, from 0 to 100. 50 for none.
        hue: f64,
        /// How much the luma stays, from 0 to 100.
        lum_mix: f64,
        /// Temp, from -4000 to 4000. 0 for none.
        temp: f64,
        /// Tint, from -100 to 100. 0 for none.
        tint: f64,
        /// Color Boost, from -100 to 100. 0 for none.
        color_boost: f64,
        /// Shadows, from -100 to 100. 0 for none.
        shadows: f64,
        /// Highlights, from -100 to 100. 0 for none.
        highlights: f64,
        /// Midtone Detail, from -100 to 100. 0 for none.
        midtone_detail: f64,
        /// The Log Shadow wheel, red, green and blue.
        log_shadow: [f64; 3],
        /// The Log Midtone wheel, red, green and blue.
        log_midtone: [f64; 3],
        /// The Log Highlight wheel, red, green and blue.
        log_highlight: [f64; 3],
        /// Where the Log Shadow range ends, above 0 and below the high range.
        low_range: f64,
        /// Where the Log Highlight range starts, below 1.
        high_range: f64,
        /// The Custom curves of red, green, blue and luma. Each curve is a list
        /// of points `[input, output]`, from 0 to 1, with inputs that go up. A
        /// curve has 2 points at least: the black point and the white point.
        /// It has 1024 points at most.
        curves: crate::model::CustomCurves,
        /// Custom Bezier handle offsets of the Custom curves (`Editable
        /// Splines`). Per channel, empty for automatic handles or one
        /// `[[dx_in, dy_in], [dx_out, dy_out]]` pair per anchor in `curves`.
        curve_handles: crate::model::CustomCurveHandles,
        /// The Intensity of each Custom curve, red, green, blue and luma, from 0
        /// to 100. 100 for the whole curve.
        curve_intensity: [f64; 4],
        /// Soft Clip low clip threshold for red, green and blue, from 0 to 1.
        /// 0.5 maps to 0.0.
        soft_clip_low: [f64; 3],
        /// Soft Clip low soft knee for red, green and blue, from 0 to 2.
        /// 0 for a hard clip.
        soft_clip_low_soft: [f64; 3],
        /// Soft Clip high clip threshold for red, green and blue, from 0 to 1.
        /// 0.5 maps to 1.0.
        soft_clip_high: [f64; 3],
        /// Soft Clip high soft knee for red, green and blue, from 0 to 2.
        /// 0 for a hard clip.
        soft_clip_high_soft: [f64; 3],
        /// The Hue vs Hue curve: points `[hue, rotate]`, with hues from 0 to
        /// below 1 that go up (0 red, 1/6 yellow, 1/3 green, 1/2 cyan, 2/3 blue,
        /// 5/6 magenta) and rotates from -180 to 180 degrees. `[]` for no point.
        /// It has 1024 points at most, as each curve below.
        hue_vs_hue: Vec<[f64; 2]>,
        /// The Hue vs Sat curve: points `[hue, saturation]`, with gains from 0
        /// to 2. `[]` for no point.
        hue_vs_sat: Vec<[f64; 2]>,
        /// The Hue vs Lum curve: points `[hue, lum]`, with gains of the luma
        /// from 0 to 2. `[]` for no point.
        hue_vs_lum: Vec<[f64; 2]>,
        /// The Lum vs Sat curve: points `[luma, saturation]`, with lumas from 0
        /// to 1 that go up, the first at 0 and the last at 1, and gains from 0
        /// to 2.
        lum_vs_sat: Vec<[f64; 2]>,
        /// The Sat vs Sat curve: points `[saturation, gain]`, with saturations
        /// from 0 to 1 that go up, the first at 0 and the last at 1, and gains
        /// from 0 to 2. A primary or a secondary color has the saturation 1.
        sat_vs_sat: Vec<[f64; 2]>,
        /// The Sat vs Lum curve: points `[saturation, lum]`, as `sat_vs_sat`,
        /// with gains of the luma from 0 to 2.
        sat_vs_lum: Vec<[f64; 2]>,
        /// The Auto Color tool of the corrector changes the picture (true), or
        /// keeps its values and does nothing (false). The corrector needs the
        /// tool (`grade.auto_color` with `tool`).
        auto_color_on: bool,
    }

    /// What changes on a node of a grade, apart from the values of a corrector.
    pub struct GradeNodeChange {
        /// Off, a corrector passes on the picture that comes into it, and a
        /// layer mixer mixes in `normal`. A parallel mixer mixes the same way
        /// off and on.
        on: bool,
        /// Its place in the node editor, `[x, y]` in node widths across and
        /// node heights down.
        place: [f64; 2],
        /// The composite mode of a layer mixer.
        mode: BlendMode,
        /// A mixer becomes this kind of mixer. A layer mixer starts at `normal`.
        mixer: GradeMixer,
        /// The label above it in the node editor. An empty text removes it.
        label: String,
        /// The gain of the key that a corrector or a key mixer gives out, from
        /// 0 to 2.
        key_gain: f64,
        /// The offset of the key that a corrector or a key mixer gives out,
        /// from -1 to 1.
        key_offset: f64,
        /// The key that a corrector or a key mixer gives out is turned over: 1
        /// minus it.
        key_invert: bool,
        /// The key that comes into a corrector is turned over: 1 minus it.
        key_input_invert: bool,
        /// The key that comes into a corrector adds to the key of its windows.
        /// Off, it is Matte: the key is where both keys are.
        key_input_mask: bool,
        /// The gain of the key that comes into a corrector, from 0 to 2.
        key_input_gain: f64,
        /// The offset of the key that comes into a corrector, from -1 to 1.
        key_input_offset: f64,
        /// The blur of the key that comes into a corrector, from -1 to 1.
        key_input_blur: f64,
        /// The ratio of the blur of the key that comes into a corrector, from
        /// -1 to 1. Above 0 the blur is less high, and below 0 less wide.
        key_input_blur_ratio: f64,
        /// The mode of the qualifier of a corrector: `hsl`, `rgb`, `lum` or
        /// `3d`.
        qualifier_mode: crate::model::QualifierMode,
        /// The Hue Center of the HSL qualifier of a corrector, from 0 to 100.
        qualifier_hue_center: f64,
        /// The Hue Width of the HSL qualifier, from 0 to 100. A width below half
        /// the Hue Soft lowers the Hue Soft to 2 times the width.
        qualifier_hue_width: f64,
        /// The Hue Soft of the HSL qualifier, from 0 to 100. A soft above 2
        /// times the Hue Width raises the Hue Width to half the soft.
        qualifier_hue_soft: f64,
        /// The Hue Symmetry of the HSL qualifier, from 0 to 100.
        qualifier_hue_sym: f64,
        /// The Sat Low of the HSL qualifier, from 0 to 100.
        qualifier_sat_low: f64,
        /// The Sat High of the HSL qualifier, from 0 to 100.
        qualifier_sat_high: f64,
        /// The Sat Low Soft of the HSL qualifier, from 0 to 100.
        qualifier_sat_low_soft: f64,
        /// The Sat High Soft of the HSL qualifier, from 0 to 100.
        qualifier_sat_high_soft: f64,
        /// The Lum Low of the HSL qualifier, from 0 to 100.
        qualifier_lum_low: f64,
        /// The Lum High of the HSL qualifier, from 0 to 100.
        qualifier_lum_high: f64,
        /// The Lum Low Soft of the HSL qualifier, from 0 to 100.
        qualifier_lum_low_soft: f64,
        /// The Lum High Soft of the HSL qualifier, from 0 to 100.
        qualifier_lum_high_soft: f64,
        /// The Red Low of the RGB qualifier, from 0 to 100.
        qualifier_red_low: f64,
        /// The Red High of the RGB qualifier, from 0 to 100.
        qualifier_red_high: f64,
        /// The Red Low Soft of the RGB qualifier, from 0 to 100.
        qualifier_red_low_soft: f64,
        /// The Red High Soft of the RGB qualifier, from 0 to 100.
        qualifier_red_high_soft: f64,
        /// The Green Low of the RGB qualifier, from 0 to 100.
        qualifier_green_low: f64,
        /// The Green High of the RGB qualifier, from 0 to 100.
        qualifier_green_high: f64,
        /// The Green Low Soft of the RGB qualifier, from 0 to 100.
        qualifier_green_low_soft: f64,
        /// The Green High Soft of the RGB qualifier, from 0 to 100.
        qualifier_green_high_soft: f64,
        /// The Blue Low of the RGB qualifier, from 0 to 100.
        qualifier_blue_low: f64,
        /// The Blue High of the RGB qualifier, from 0 to 100.
        qualifier_blue_high: f64,
        /// The Blue Low Soft of the RGB qualifier, from 0 to 100.
        qualifier_blue_low_soft: f64,
        /// The Blue High Soft of the RGB qualifier, from 0 to 100.
        qualifier_blue_high_soft: f64,
        /// The hue part of the HSL qualifier is on.
        qualifier_hue: bool,
        /// The saturation part of the HSL qualifier is on.
        qualifier_sat: bool,
        /// The luminance part of the HSL qualifier is on.
        qualifier_lum: bool,
        /// The red part of the RGB qualifier is on.
        qualifier_red: bool,
        /// The green part of the RGB qualifier is on.
        qualifier_green: bool,
        /// The blue part of the RGB qualifier is on.
        qualifier_blue: bool,
        /// The key of the qualifier is turned over: 1 minus it.
        qualifier_invert: bool,
        /// The gain of the key of the qualifier in the key of the corrector,
        /// from 0 to 2.
        qualifier_gain: f64,
        /// The offset of the key of the qualifier in the key of the corrector,
        /// from -1 to 1.
        qualifier_offset: f64,
        /// The key of the qualifier, after its gain and offset, is turned over:
        /// 1 minus it.
        qualifier_key_invert: bool,
        /// The key of the qualifier adds to the key of the windows. Off, it is
        /// Matte: the key is where both keys are.
        qualifier_mask: bool,
        /// The color space of the 3D qualifier: `yuv`, `hsl`, `hsp` or `lab`.
        qualifier_space_3d: crate::model::Qualifier3dSpace,
        /// The falloff mode of the 3D qualifier: `soft`, `flat`, `tight` or
        /// `luma`.
        qualifier_mode_3d: crate::model::Qualifier3dMode,
        /// The spill suppression of the 3D qualifier, from 0 to 1.
        qualifier_despill: f64,
        /// The chroma tolerance of the 3D qualifier, from -160 to 160.
        qualifier_chroma_tolerance: f64,
        /// The chroma softness of the 3D qualifier, from 0 to 100.
        qualifier_chroma_softness: f64,
        /// Scale chroma softness of the 3D qualifier with stroke spread.
        qualifier_adaptive_softness: bool,
        /// Horizontal chroma shift of the 3D qualifier, from -2 to 2.
        qualifier_chroma_x: f64,
        /// Vertical chroma shift of the 3D qualifier, from -2 to 2.
        qualifier_chroma_y: f64,
        /// Chroma rotation of the 3D qualifier in degrees, from -360 to 360.
        qualifier_chroma_angle: f64,
        /// Low luma offset of the 3D qualifier, from -1 to 1.
        qualifier_luma_low_3d: f64,
        /// High luma offset of the 3D qualifier, from -1 to 1.
        qualifier_luma_high_3d: f64,
        /// Low luma softness of the 3D qualifier, from 0 to 100.
        qualifier_luma_low_soft_3d: f64,
        /// High luma softness of the 3D qualifier, from 0 to 100.
        qualifier_luma_high_soft_3d: f64,
        /// Replace the stroke list of the 3D qualifier.
        qualifier_strokes: Vec<crate::model::QualifierStroke>,
        /// Matte Finesse Blur Radius of the qualifier, from 0 to 2000.
        qualifier_blur_radius: f64,
        /// Matte Finesse Clean Black of the qualifier, from 0 to 100.
        qualifier_clean_black: f64,
        /// Matte Finesse Clean White of the qualifier, from 0 to 100.
        qualifier_clean_white: f64,
        /// Matte Finesse Morph Operation of the qualifier: `shrink`, `grow`,
        /// `opening` or `closing`.
        qualifier_morph_mode: crate::model::MorphMode,
        /// Matte Finesse Morph Radius of the qualifier, from 0 to 100.
        qualifier_morph_radius: f64,
        /// The input of a key mixer, from 0, that the `mix_` values change.
        input: u32,
        /// The key of `input` is turned over: 1 minus it.
        mix_invert: bool,
        /// The key of `input` limits the mix to where it is. Off, it is Mask:
        /// the key adds to the mix.
        mix_matte: bool,
        /// The gain of the key of `input`, from 0 to 2.
        mix_gain: f64,
        /// The offset of the key of `input`, from -1 to 1.
        mix_offset: f64,
        /// Locked, the node keeps its grade: the values, the keyframes and the
        /// Key Output of a corrector, and the kind and mode of a mixer.
        locked: bool,
        /// Auto-Keyframe of a corrector or a key mixer. On, a change on a frame
        /// where the node has no keyframe first adds a Dynamic keyframe there.
        auto_key: bool,
        /// The pool item of the file of a matte node (Select Matte): the clip's
        /// own item, a clip matte of it, or a timeline matte. The label becomes
        /// the name of the item. `lum` turns on for a file with no alpha, and
        /// off for a file with alpha. The Key palette settings stay.
        matte: String,
        /// The alpha output of a matte node gives the Rec. 709 luma of the
        /// colors (Use Lum for Alpha Output). Off, it gives the alpha of the
        /// file.
        lum: bool,
        /// Lock Matte of a matte node. On, the matte follows the clip's Edit
        /// transform and keeps its own transform inactive. Off, the matte
        /// ignores the Edit transform and applies its own transform.
        matte_lock: bool,
        /// Frame offset of a matte node, in whole frames.
        matte_offset: i64,
        /// Loop of a matte node. On, frames wrap modulo the matte length. Off,
        /// frames outside the matte length give 0 on every output.
        matte_loop: bool,
        /// Freeze of a matte node. On, every clip frame reads the matte at
        /// `matte_offset`.
        matte_freeze: bool,
        /// Horizontal pan of an unlocked matte node, in 1/4096 of the frame
        /// width; positive moves right.
        matte_pan: f64,
        /// Vertical tilt of an unlocked matte node, in 1/4096 of the frame
        /// height; positive moves up.
        matte_tilt: f64,
        /// Uniform zoom of an unlocked matte node about the frame center,
        /// from 0.25 to 4.
        matte_zoom: f64,
        /// Clockwise rotation of an unlocked matte node about the frame
        /// center, in degrees.
        matte_rotate: f64,
        /// Horizontal scale of an unlocked matte node about the frame center,
        /// from 0.25 to 4.
        matte_width: f64,
        /// Vertical scale of an unlocked matte node about the frame center,
        /// from 0.25 to 4.
        matte_height: f64,
        /// Mirror an unlocked matte node left to right.
        matte_flip_horizontal: bool,
        /// Turn an unlocked matte node upside down.
        matte_flip_vertical: bool,
    }
}

/// A palette of a corrector on the Color page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradePalette {
    /// The values of the corrector: Primaries and Log.
    #[default]
    Primaries,
    /// The windows of the corrector.
    Window,
    /// The Tracker of the windows of the corrector: the moves that a track
    /// finds, the track buttons, and Clip and Frame. It has no values to
    /// clear.
    Tracker,
    /// The Key Input, the Qualifier controls and the Key Output, the values
    /// of a key mixer, or the Key palette of a matte node.
    Key,
    /// The qualifier of the corrector: its mode and its ranges.
    Qualifier,
    /// The Custom curves of the corrector and their Intensity, and the Hue
    /// and Sat curves.
    Curves,
    /// The Magic Mask of the corrector: its clicks, their tracks, Invert
    /// Mask and Quality.
    MagicMask,
    /// The Input Sizing of the clip.
    Sizing,
    /// The Camera Raw palette of a RAW clip.
    CameraRaw,
    /// The video effect in the corrector: library and settings.
    Effects,
}

/// Sidecar file operation for a Blackmagic RAW clip (`raw.sidecar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SidecarAction {
    /// Write the clip's current resolved settings to `<clip>.sidecar`.
    Save,
    /// Reload settings from `<clip>.sidecar` into the clip's metadata defaults.
    Reload,
}

/// The Custom curve that the Curves palette shows, and its link.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CurveEdit {
    /// The link is on: an edit gives the curves of luma, red, green and
    /// blue the same points.
    #[default]
    All,
    /// The link is off, and the luma curve changes alone.
    Luma,
    /// The link is off, and the red curve changes alone.
    Red,
    /// The link is off, and the green curve changes alone.
    Green,
    /// The link is off, and the blue curve changes alone.
    Blue,
}

/// The Soft Clip channel that the Curves palette edits, and its link.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SoftClipEdit {
    /// The link is on: an edit changes red, green and blue together.
    #[default]
    All,
    /// The link is off, and red changes alone.
    Red,
    /// The link is off, and green changes alone.
    Green,
    /// The link is off, and blue changes alone.
    Blue,
}

/// Which histogram the Curves palette draws behind the curve editor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CurveHistogram {
    /// Draw no histogram behind the curve editor.
    Off,
    /// Draw the histogram of the picture entering the current node.
    #[default]
    Input,
    /// Draw the histogram of the picture leaving the current node.
    Output,
}

/// The curve that the Curves palette shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CurveMode {
    /// The Custom curves and their Intensity.
    #[default]
    Custom,
    /// The Hue vs Hue curve.
    HueVsHue,
    /// The Hue vs Sat curve.
    HueVsSat,
    /// The Hue vs Lum curve.
    HueVsLum,
    /// The Lum vs Sat curve.
    LumVsSat,
    /// The Sat vs Sat curve.
    SatVsSat,
    /// The Sat vs Lum curve.
    SatVsLum,
}

impl CurveMode {
    pub fn hsl(self) -> Option<crate::model::HslCurve> {
        use crate::model::HslCurve;
        match self {
            CurveMode::Custom => None,
            CurveMode::HueVsHue => Some(HslCurve::HueVsHue),
            CurveMode::HueVsSat => Some(HslCurve::HueVsSat),
            CurveMode::HueVsLum => Some(HslCurve::HueVsLum),
            CurveMode::LumVsSat => Some(HslCurve::LumVsSat),
            CurveMode::SatVsSat => Some(HslCurve::SatVsSat),
            CurveMode::SatVsLum => Some(HslCurve::SatVsLum),
        }
    }
}

/// How the Primaries palette shows the values of a corrector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrimariesView {
    /// Lift, Gamma, Gain and Offset as color wheels.
    #[default]
    Wheels,
    /// Lift, Gamma, Gain and Offset as bars.
    Bars,
    /// Shadow, Midtone, Highlight and Offset as color wheels.
    Log,
}

/// A kind of mixer of a grade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradeMixer {
    /// It adds the changes of its inputs.
    ParallelMixer,
    /// Each input goes over the inputs before it.
    LayerMixer,
}

/// Where a new corrector of a grade goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradeAdd {
    /// After `node`: it takes the picture of `node`, and the input that took
    /// that picture by the oldest link takes its picture. After a key mixer,
    /// it takes the key of the mixer as a gray picture, and the input that
    /// took that key by the oldest link takes its picture.
    Serial,
    /// Before `node`: it takes what came into `node`, and `node` takes its
    /// picture. For a mixer, that is the first input of the mixer.
    Before,
    /// Beside the corrector `node`: it takes what comes into `node`. When
    /// `node` goes only into a mixer, of either kind, the mixer gets a new
    /// last input for it. Else a new parallel mixer takes both, and what
    /// took the picture of `node` takes the picture of the mixer.
    Parallel,
    /// As `parallel`, with a new layer mixer.
    Layer,
    /// After the node whose picture goes out. Its picture then goes out.
    Append,
    /// A corrector that joins nothing, at `place`.
    Corrector,
    /// As `serial` after the corrector `node`. Its key input takes the key
    /// of `node`, turned over.
    Outside,
    /// A key mixer with two inputs that take nothing, at `place`.
    KeyMixer,
    /// As `serial` after `node`: a splitter, a corrector on each of its
    /// three outputs, and a combiner that joins the three correctors. The
    /// returned `node` is the corrector of blue.
    SplitterCombiner,
    /// A splitter whose input takes nothing, at `place`.
    Splitter,
    /// A combiner whose three inputs take nothing, at `place`.
    Combiner,
    /// A matte node of the pool item `matte`, as `grade.set` with `matte`
    /// makes it. With `node`, a corrector, it goes below and to the left
    /// of `node`, and its alpha output goes to the key input of `node`.
    /// Without `node`, it joins nothing and goes at `place`. Only a clip
    /// grade takes it.
    Matte,
}

/// The channels of a printer point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrinterColor {
    /// Red.
    Red,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Green and blue.
    Cyan,
    /// Red and blue.
    Magenta,
    /// Red and green.
    Yellow,
    /// Red, green and blue.
    Master,
}

/// Which grade the Color page shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradeLevel {
    /// The grade of the topmost clip at the playhead that takes one.
    #[default]
    Clip,
    /// The Pre-Clip grade of the color group of that clip.
    PreClip,
    /// The Post-Clip grade of the color group of that clip.
    PostClip,
    /// The timeline grade, on the picture of all tracks.
    Timeline,
}

impl GradeLevel {
    pub fn group(self) -> Option<GroupGrade> {
        match self {
            Self::PreClip => Some(GroupGrade::Pre),
            Self::PostClip => Some(GroupGrade::Post),
            Self::Clip | Self::Timeline => None,
        }
    }
}

/// A grade of a color group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupGrade {
    /// The Pre-Clip grade: before the clip grade.
    Pre,
    /// The Post-Clip grade: after the clip grade.
    Post,
}

impl GroupGrade {
    pub fn level(self) -> GradeLevel {
        match self {
            Self::Pre => GradeLevel::PreClip,
            Self::Post => GradeLevel::PostClip,
        }
    }
}
