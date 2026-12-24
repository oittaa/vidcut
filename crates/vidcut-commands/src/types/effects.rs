use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::{
    AdaptiveMode, Appearance, ApplyMode, BackgroundFill, BlendMode, BlurClipping, BlurFilter,
    Border, BorderLevel, BrushImage, CellShape, CircleShape, ClipExtend, ColorType, CompositeMode,
    Connect, CurvePoint, DynamicZoom, Ease, EffectMaskShape, FillMethod, FilterMethod, FindValues,
    FitCharacters, GlowAlpha, GlowFraming, GlowOutput, GradientRepeat, GradientStop, GradientType,
    GrainComposite, GrainPreset, ImageColorSpace, ImageDepth, ImageEdges, ImageSampling,
    ImageSource, InterpolationSpace, JoinStyle, KeyerOutput, MandelbrotGradient, MappingLevel,
    MappingType, MaskChannel, MergeEdges, MergeOperator, MorphMode, NoiseColoring, NumberConnect,
    PaintMode, PathCenter, PatternChannel, PivotType, PlasmaOperation, ProcessMode,
    QualifierStroke, ReferenceTime, RotationOrder, ShadingMapping, SortBy, Stabilization,
    StabilizeMode, Stabilizing, SubPixel, TabStop, TextLayout, TextModifier, TrackerMerge,
    TrackerOperation, TransformGamma, TransformGamutMapping, TransformSpace, TransformToneMapping,
    VignetteMode, VignetteShape, WindowMethod, ZoomBox,
};
use vidcut_project::patch::given;
use vidcut_project::time::TimeSpec;

use crate::OneOrMany;
use crate::types::ClipRef;

vidcut_project::patch_struct! {
    default:
    pub struct PictureChange {
        /// Where the middle of the whole picture goes before the zoom and
        /// the rotation, `[x, y]`, each from -3.5 to 4.5, or `[]` for the
        /// middle of the frame, `[0.5, 0.5]`. Each 1 from there moves the
        /// picture by its own width or height as its scaling maps it, before
        /// the zoom, with Y down.
        position: Vec<f64>,
        /// How much larger it is drawn about its anchor, from 0 to 100: one
        /// number for both ways, or `[x, y]` across and down. 1 for its
        /// usual size.
        zoom: OneOrMany<f64>,
        /// The Zoom link: on or off. Off, Zoom X and Zoom Y change apart in
        /// the Inspector. It changes no zoom.
        zoom_link: bool,
        /// Degrees turned counterclockwise about its anchor, from -100000
        /// to 100000; 0 for none.
        rotation: f64,
        /// The point of the picture that the zoom and the rotation work
        /// about, `[x, y]` as fractions of the picture from its top left, as
        /// it shows after the flips, each from -3.5 to 4.5, or `[]` for the
        /// middle.
        anchor: Vec<f64>,
        /// Pitch about the middle of the picture, in its own axes, before
        /// the zoom and the rotation, from -1.5 to 1.5. Positive puts the
        /// top farther away. 0 for none.
        pitch: f64,
        /// Yaw about the middle of the picture, in its own axes, before
        /// the zoom and the rotation, from -1.5 to 1.5. Positive puts the
        /// left closer. 0 for none.
        yaw: f64,
        /// Mirrored left to right.
        flip_horizontal: bool,
        /// Mirrored top to bottom.
        flip_vertical: bool,
        /// True turns the transform off: the position, zoom, rotation,
        /// anchor, pitch, yaw and flips stay and do nothing. False turns
        /// it on again.
        transform_off: bool,
        /// True turns the crop off: the crop and its softness stay and do
        /// nothing. False turns it on again.
        crop_off: bool,
        /// What is cut off its left side, as a fraction of its width, from
        /// 0 to 1. When it meets `crop_right`, the picture does not show.
        crop_left: f64,
        /// What is cut off its right side, as a fraction of its width.
        crop_right: f64,
        /// What is cut off its top, as a fraction of its height, from 0 to
        /// 1. When it meets `crop_bottom`, the picture does not show.
        crop_top: f64,
        /// What is cut off its bottom, as a fraction of its height.
        crop_bottom: f64,
        /// How soft the edges of the crop are, from -100 to 100; 0 for
        /// hard edges. Above 0, each cropped edge fades out over what it
        /// cuts off. Below 0, all four edges fade in over the picture.
        crop_softness: f64,
        /// Radial lens distortion correction, from -1 to 1; 0 for none.
        /// Negative corrects pincushion distortion; positive corrects barrel
        /// distortion.
        distortion: f64,
        /// True turns Lens Correction off: the distortion stays and does
        /// nothing. False turns it on again.
        lens_correction_off: bool,
        /// How it mixes with the tracks below; `normal` for its usual mix.
        composite_mode: CompositeMode,
        /// How much of it shows over the tracks below, from 0 (none) to 1
        /// (all of it).
        opacity: f64,
        /// How it goes into the frame before its crop and its transform:
        /// `project` (the scaling of the timeline), `crop` (at its own
        /// size), `fit`, `fill` or `stretch`.
        scaling: vidcut_project::model::ClipScaling,
        /// The resize filter for this clip's scaled picture: `project` (the
        /// filter of the timeline), `sharper`, `smoother`, `bicubic`,
        /// `bilinear`, `box`, `lanczos`, `mitchell`, `nearest_neighbor`,
        /// `quadratic` or `sinc`.
        resize_filter: vidcut_project::model::ClipResizeFilter,
        ;
        /// A slow push or pull and pan across the clip, from a start box to
        /// an end box; null takes it off. `{}` turns it on as it starts.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        dynamic_zoom: Option<Option<DynamicZoomSet>>,
        /// The values of the stabilization and its switch. A new value
        /// changes the picture only when `picture.stabilize` runs again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stabilization: Option<StabilizationSet>,
        /// Follow a tracked motion path on another clip; null takes it off.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        follow: Option<Option<Box<PathFollowSet>>>,
    }
}

vidcut_project::patch_struct! {
    /// A change to an effect: each value given replaces its own. Every value of
    /// every kind of effect is here, and each kind takes its own
    /// (`ops::effect::set`).
    pub struct EffectChange {
        /// Off, the effect stays on the clip and does nothing.
        on: bool,
        /// How much of the effect shows, from 0 (the picture as it comes in) to
        /// 1 (all of the effect).
        blend: f64,
        /// Off, the picture keeps its own shape, and the clear area around it
        /// counts as black.
        use_alpha: bool,
        /// On, the render cache renders the frames of the effect, in its Smart
        /// mode and in its User mode.
        render_cache: bool,
        ;
        /// A mask window that limits where the effect applies, optionally
        /// following a tracked motion path; null removes it.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        mask: Option<Option<Box<EffectMaskSet>>>,
        #[serde(flatten)]
        values: KindChange,
    }

    /// A change to a node of a composition: each value given replaces its own.
    /// Every value of every tool is here, and each tool takes its own
    /// (`ops::comp::set`).
    pub struct NodeChange {
        /// On, the node does nothing: it passes on what comes in.
        pass_through: bool,
        /// On, the values of the node do not change until it is unlocked.
        locked: bool,
        /// How much of a `blur`, an `effect`, a `merge` or a `tracker` shows,
        /// from 0 to 1.
        blend: f64,
        /// On, a Color Space Transform node divides RGB by alpha before the
        /// transform and multiplies by alpha afterward. Off, it transforms raw
        /// premultiplied RGB.
        pre_divide_post_multiply: bool,
        /// On, with a mask on its effect mask, a tool works on the full picture,
        /// and its picture is then multiplied by the masks and by its `blend`:
        /// outside the masks, it is clear. With no mask, and on a `tracker`, it
        /// changes nothing.
        multiply_by_mask: bool,
        /// The channel of a picture on the effect mask input of a tool, or on
        /// the `input` of a `bitmap` mask, that gives the mask.
        mask_channel: MaskChannel,
        /// `[low, high]` for a picture mask or a `bitmap` mask. On a picture
        /// mask, low is at most high; on a `bitmap` mask, low above high
        /// reverses the ramp. The mask is `(level - low) / (high - low)`.
        mask_range: [f64; 2],
        /// `[black, white]` for a picture mask or a `bitmap` mask. Black on
        /// keeps a `bitmap` mask at 0 at least; white on keeps it at 1 at
        /// most.
        mask_clip: [bool; 2],
        /// Its place in the node editor, `[x, y]` in node widths and heights.
        place: [f64; 2],
        /// A blur's shape, or how a mask's soft edge blurs.
        filter: BlurFilter,
        /// Off, a blur's `y_size` sets the blur down, and the `y_scale` of a
        /// `fast_noise` sets how fine it is down.
        lock_xy: bool,
        /// Without `lock_xy`, how much a blur blurs down, from 0 to 1000000.
        y_size: f64,
        /// How many boxes a `multi_box` blur or soft edge uses, from 1 to 64.
        passes: u32,
        /// What a blur takes from beyond the edges of the picture, or where a
        /// mask is made: `none` or `frame`.
        clipping: BlurClipping,
        /// Which of red, green, blue and alpha a blur blurs, `[r, g, b, a]`.
        channels: [bool; 4],
        /// How strong a mask is, from 0 to 1.
        level: f64,
        /// How soft a mask's edge is, from 0 to 1.
        soft_edge: f64,
        /// How far a mask's edge moves out, from -1 to 1.
        border_width: f64,
        /// How a mask joins its own mask with the masks on its effect mask input.
        paint_mode: PaintMode,
        /// Off, a mask is only a band about its edge.
        solid: bool,
        /// Off, the viewer shows no handles of a mask.
        show_view_controls: bool,
        /// The width of an ellipse or a rectangle mask, or of the text box or
        /// the circle of a `text_plus`, as a part of the width of the picture.
        width: f64,
        /// The height of an ellipse or a rectangle mask, or of the text box of
        /// a `text_plus`, as a part of the height of the picture.
        height: f64,
        /// Degrees an ellipse or a rectangle mask, the foreground of a merge,
        /// the text of a `text_plus` or the noise of a `fast_noise` is turned
        /// counterclockwise.
        angle: f64,
        /// On, a merge mirrors its foreground left to right.
        flip_horizontal: bool,
        /// On, a merge mirrors its foreground top to bottom.
        flip_vertical: bool,
        /// On, a merge moves, turns and sizes its foreground the other way.
        invert_transform: bool,
        /// On, a merge or a tracker gives its picture as made. Off, the next
        /// merge or tracker reads its moved picture through the two transforms.
        flatten_transform: bool,
        /// What lies around the foreground of a merge, or around the moved
        /// picture of a tracker.
        edges: MergeEdges,
        /// How a merge reads its foreground between its pixels, or a tracker
        /// its moved picture.
        filter_method: FilterMethod,
        /// The window of a `sinc` or a `bessel` filter of a merge or a tracker.
        window_method: WindowMethod,
        /// The math that a merge or a tracker puts its foreground on its
        /// background with.
        apply_mode: ApplyMode,
        /// Which parts of the two pictures a `normal` or `screen` merge keeps.
        operator: MergeOperator,
        /// From 0 to 1. At 0, a merge or a tracker multiplies the colors of its
        /// foreground by its alpha first.
        subtractive_additive: f64,
        /// What a merge multiplies the alpha of its foreground by, from 0 to 1.
        alpha_gain: f64,
        /// How much less the alpha of the foreground of a merge covers its
        /// background, from 0 to 1.
        burn_in: f64,
        /// On, a `normal` or a `screen` merge counts an alpha above 1 as 1
        /// where the foreground covers the background.
        clamp_coverage: bool,
        /// The width that the center of a merge is shown in.
        reference_width: f64,
        /// The height that the center of a merge is shown in.
        reference_height: f64,
        /// On, the reference size of a merge is the size of the picture of the
        /// clip. Turned off, the reference width and height keep that size,
        /// unless this change gives them.
        auto_resolution: bool,
        /// On, a merge orders its two pictures by their depth channels.
        depth_merge: bool,
        /// What the depth merge of a merge adds to the depth of its foreground.
        foreground_z_offset: f64,
        /// As `subtractive_additive`, for the background pixels in front in the
        /// depth merge of a merge, from 0 to 1.
        background_subtractive_additive: f64,
        /// The text of a `text_plus`. A line break starts a new line.
        text: String,
        /// The font family of a `text_plus`. An empty name gives the usual font.
        font: String,
        /// The face of the font family of a `text_plus`, for example `Bold
        /// Italic`. An empty name gives the usual face, `Bold`.
        style: String,
        /// The space between two characters of a `text_plus` grows by
        /// (tracking - 1) x its size x the width of the picture, from -1000000
        /// to 1000000.
        tracking: f64,
        /// How far apart the lines of a `text_plus` are, as a part of the line
        /// height of its font, from -1000000 to 1000000.
        line_spacing: f64,
        /// The point of the text of a `text_plus` that goes on its center, down:
        /// -1 the top of the block, 0 its middle, 1 the last baseline. In a text
        /// box, where the lines lie down the box: -1 at its top, 1 at its bottom.
        vertical_anchor: f64,
        /// The point of each line of a `text_plus` that goes on its center,
        /// across: -1 its start, 0 its middle, 1 its end. In a text box, where
        /// each line lies across the box: -1 at its left side, 1 at its right.
        horizontal_anchor: f64,
        /// How far the lines of a `text_plus` in a text box spread down to
        /// fill the box, from -1000000 to 1000000.
        vertical_justify: f64,
        /// How far each line of a `text_plus` in a text box spreads across to
        /// fill the box, from -1000000 to 1000000.
        horizontal_justify: f64,
        /// How the lines of a `text_plus` lie.
        layout_type: TextLayout,
        /// On, the lines of a `text_plus` in a text box break at spaces to fit
        /// its width. A word wider than the box breaks between its letters.
        wrap_to_box: bool,
        /// On, a `text_plus` in a text box draws only the characters that are
        /// fully inside the box.
        clip_to_box: bool,
        /// How the characters of a `text_plus` fit along its circle.
        fit_characters: FitCharacters,
        /// How large the laid out text of a `text_plus` is, about its center,
        /// from -1000000 to 1000000.
        layout_size: f64,
        /// The points of the path of a `text_plus`, each `[in handle, point,
        /// out handle]`, each `[x, y]` in picture widths and heights from its
        /// center, y up, at most 128 points. An empty list removes the path.
        path: Vec<CurvePoint>,
        /// Where the anchor of a `text_plus` lies along its path, as a part of
        /// the length of the path, from -1000000 to 1000000.
        position_on_path: f64,
        /// Each space between two words of a `text_plus` grows by (word spacing
        /// - 1) × its own width, from -1000000 to 1000000.
        word_spacing: f64,
        /// The move of the axis of each character of a `text_plus`, `[x, y]` in
        /// picture widths, y up.
        character_pivot: [f64; 2],
        /// Degrees each character of a `text_plus` turns counterclockwise about its
        /// axis.
        character_angle: f64,
        /// How far each character of a `text_plus` slants to the left, per its
        /// height above its axis.
        character_shear_x: f64,
        /// How far each character of a `text_plus` slants down, per its distance to
        /// the right of its axis.
        character_shear_y: f64,
        /// How wide each character of a `text_plus` is, about its axis.
        character_size_x: f64,
        /// How high each character of a `text_plus` is, about its axis.
        character_size_y: f64,
        /// The move of the axis of each word of a `text_plus`, `[x, y]` in picture
        /// widths, y up.
        word_pivot: [f64; 2],
        /// Degrees each word of a `text_plus` turns counterclockwise about its
        /// axis.
        word_angle: f64,
        /// How far each word of a `text_plus` slants to the left, per its height
        /// above its axis.
        word_shear_x: f64,
        /// How far each word of a `text_plus` slants down, per its distance to the
        /// right of its axis.
        word_shear_y: f64,
        /// How wide each word of a `text_plus` is, about its axis.
        word_size_x: f64,
        /// How high each word of a `text_plus` is, about its axis.
        word_size_y: f64,
        /// The move of the axis of each line of a `text_plus`, `[x, y]` in picture
        /// widths, y up.
        line_pivot: [f64; 2],
        /// Degrees each line of a `text_plus` turns counterclockwise about its
        /// axis.
        line_angle: f64,
        /// How far each line of a `text_plus` slants to the left, per its height
        /// above its axis.
        line_shear_x: f64,
        /// How far each line of a `text_plus` slants down, per its distance to the
        /// right of its axis.
        line_shear_y: f64,
        /// How wide each line of a `text_plus` is, about its axis.
        line_size_x: f64,
        /// How high each line of a `text_plus` is, about its axis.
        line_size_y: f64,
        /// How far a `text_plus` goes away from the viewer, in picture widths.
        center_z: f64,
        /// The viewer looks at the center of a `text_plus` from 1 / perspective
        /// picture widths in front of it. At 0 the depth of a point does not
        /// move it.
        perspective: f64,
        /// The order of the three turns of a `text_plus`.
        rotation_order: RotationOrder,
        /// The order in which the shading elements of a `text_plus` draw.
        sort_by: SortBy,
        /// The tab stops of a `text_plus`, at most 8. Each stop holds
        /// `position` (in picture widths from center) and `alignment` (`left`,
        /// `center` or `right`). An empty list clears all tab stops.
        tabs: Vec<TabStop>,
        /// The text modifiers of a `text_plus`, at most 16, evaluated in list
        /// order. An empty list clears all modifiers.
        modifiers: Vec<TextModifier>,
        /// The 1-based modifier index of a `text_plus` targeted by incremental
        /// modifier edits (`randomness`, `char_range`, `clear_char_styling`,
        /// `underline`, `strikeout`, `character_offset`, `character_offset_z`,
        /// and follower or character style values).
        modifier: u32,
        /// Scramble fraction of a `text_scramble` modifier, from 0 to 1000000.
        randomness: f64,
        /// Half-open 0-based Unicode character range `[start, end)` for
        /// `character_level_styling`.
        char_range: [usize; 2],
        /// On, clears styling on `char_range` of a `character_level_styling`
        /// modifier, or clears all character styling when `char_range` is left
        /// out.
        clear_char_styling: bool,
        /// Underline override on `character_level_styling`.
        underline: bool,
        /// Strikeout override on `character_level_styling`.
        strikeout: bool,
        /// Per-character position offset `[x, y]` in units of S × W, y up, on
        /// `character_level_styling` or `follower`.
        character_offset: [f64; 2],
        /// Per-character depth offset away from the viewer in units of S × W,
        /// on `character_level_styling` or `follower`.
        character_offset_z: f64,
        /// How far the axis of each character of a `text_plus` moves away from the
        /// viewer, in picture widths.
        character_pivot_z: f64,
        /// Degrees each character of a `text_plus` turns about the line across its
        /// axis. At 90 its top goes away from the viewer.
        character_x_rotation: f64,
        /// Degrees each character of a `text_plus` turns about the line up through
        /// its axis. At 90 its right side comes toward the viewer.
        character_y_rotation: f64,
        /// The order of the three turns of each character of a `text_plus`.
        character_rotation_order: RotationOrder,
        /// How far the axis of each word of a `text_plus` moves away from the
        /// viewer, in picture widths.
        word_pivot_z: f64,
        /// Degrees each word of a `text_plus` turns about the line across its
        /// axis. At 90 its top goes away from the viewer.
        word_x_rotation: f64,
        /// Degrees each word of a `text_plus` turns about the line up through
        /// its axis. At 90 its right side comes toward the viewer.
        word_y_rotation: f64,
        /// The order of the three turns of each word of a `text_plus`.
        word_rotation_order: RotationOrder,
        /// How far the axis of each line of a `text_plus` moves away from the
        /// viewer, in picture widths.
        line_pivot_z: f64,
        /// Degrees each line of a `text_plus` turns about the line across its
        /// axis. At 90 its top goes away from the viewer.
        line_x_rotation: f64,
        /// Degrees each line of a `text_plus` turns about the line up through
        /// its axis. At 90 its right side comes toward the viewer.
        line_y_rotation: f64,
        /// The order of the three turns of each line of a `text_plus`.
        line_rotation_order: RotationOrder,
        /// The shading element of a `text_plus` that `color`, `opacity` and the
        /// values of its element change, from 1 to 8. Usual: 1.
        element: u8,
        /// On, the shading element draws.
        enabled: bool,
        /// The name of the shading element. An empty name gives its usual name.
        element_name: String,
        /// What the shading element draws.
        appearance: Appearance,
        /// The width of the outline of the shading element, as a part of the
        /// size of the text x the width of the picture, from 0 to 1000000.
        thickness: f64,
        /// On, the outline of the shading element keeps only its half outside
        /// the edge.
        outside_only: bool,
        /// How the corners of the outline of the shading element, or the sharp
        /// corners of a rectangle mask whose edge moves out, are drawn.
        join_style: JoinStyle,
        /// What one border of the shading element goes around.
        border_level: BorderLevel,
        /// How far the left and the right side of each border of the shading
        /// element move out, from -1000000 to 1000000.
        extend_horizontal: f64,
        /// How far the top and the bottom of each border of the shading element
        /// move out, from -1000000 to 1000000.
        extend_vertical: f64,
        /// How round the corners of each border of the shading element are,
        /// from 0 to 1000000.
        round: f64,
        /// How soft the shading element is across, from 0 to 1000000.
        softness_x: f64,
        /// How soft the shading element is down, from 0 to 1000000.
        softness_y: f64,
        /// Makes the soft shading element brighter, × 1 ÷ (1 − this), from 0
        /// to 1.
        softness_glow: f64,
        /// How much of the soft shading element shows over the sharp one, from
        /// 0 to 1.
        softness_blend: f64,
        /// On, softness blurs the picture of an `image` shading element with its
        /// alpha.
        softness_on_fill: bool,
        /// How far the shading element moves, `[x, y]` as parts of the size of
        /// the text x the width of the picture, up, each from -1000000 to
        /// 1000000.
        shading_offset: [f64; 2],
        /// How far the shading element moves away from the viewer, as a part of
        /// the size of the text x the width of the picture.
        shading_offset_z: f64,
        /// The move of the axis of each character of the shading element, `[x,
        /// y]` as parts of the size of the text x the width of the picture, up.
        shading_pivot: [f64; 2],
        /// How far the axis of each character of the shading element moves away
        /// from the viewer, as a part of the size of the text x the width of the
        /// picture.
        shading_pivot_z: f64,
        /// Degrees each character of the shading element turns counterclockwise
        /// about its axis.
        shading_angle: f64,
        /// Degrees each character of the shading element turns about the line
        /// across its axis. At 90 its top goes away from the viewer.
        shading_x_rotation: f64,
        /// Degrees each character of the shading element turns about the line up
        /// through its axis. At 90 its right side comes toward the viewer.
        shading_y_rotation: f64,
        /// How far each character of the shading element slants to the left, per
        /// its height above its axis.
        shading_shear_x: f64,
        /// How far each character of the shading element slants down, per its
        /// distance to the right of its axis.
        shading_shear_y: f64,
        /// How wide each character of the shading element is, about its axis.
        shading_size_x: f64,
        /// How high each character of the shading element is, about its axis.
        shading_size_y: f64,
        /// How the shading element is colored.
        color_type: ColorType,
        /// What one gradient of the shading element spans.
        mapping_level: MappingLevel,
        /// Turns the gradient of the shading element counterclockwise about the
        /// middle of its box, in degrees.
        mapping_angle: f64,
        /// Makes the gradient of the shading element longer about the middle of
        /// its box.
        mapping_size: f64,
        /// Makes the gradient of the shading element longer along its own line,
        /// or its image higher.
        mapping_aspect: f64,
        /// How the picture of an image shading element fits its box.
        shading_mapping: ShadingMapping,
        /// How an image shading element reads its picture.
        image_sampling: ImageSampling,
        /// What an image shading element shows past the edges of its picture.
        image_edges: ImageEdges,
        /// Where an image shading element gets its picture (`tool`, `clip` or
        /// `brush`).
        image_source: ImageSource,
        /// File path of a `clip` image shading element. An empty path clears
        /// it.
        image_file: PathBuf,
        /// Frame offset added to the composition frame when reading a `clip`
        /// image shading element, from -1000000 to 1000000.
        clip_offset: i64,
        /// What a `clip` image shading element shows outside its frame range.
        clip_extend: ClipExtend,
        /// Which built-in brush picture a `brush` image shading element uses.
        brush: BrushImage,
        /// The place of the shading element in the stack, from -1000000 to
        /// 1000000. A higher priority draws over a lower one.
        priority: f64,
        /// Degrees a polygon mask is turned counterclockwise, first.
        z_rotation: f64,
        /// Degrees a polygon mask is tilted about its horizontal axis, second.
        /// Degrees a `text_plus` turns about the line across its center: at 90
        /// its top goes away from the viewer.
        x_rotation: f64,
        /// Degrees a polygon mask is tilted about its vertical axis, last.
        /// Degrees a `text_plus` turns about the line up through its center: at
        /// 90 its right side comes toward the viewer.
        y_rotation: f64,
        /// How round the corners of a rectangle mask are, from 0 to 1.
        corner_radius: f64,
        /// Which parts a polygon mask whose sides cross covers.
        fill_method: FillMethod,
        /// The corners of a polygon mask, each `[x, y]` from its middle.
        points: Vec<[f64; 2]>,
        /// The numbers of the node that follow outputs of trackers, as
        /// `[{"value": "angle", "tracker": "Tracker1", "output":
        /// "steady_angle"}]`. The list takes the place of the old one. Each new
        /// number goes to its usual value, and a number with keyframes is an
        /// error. A number that leaves the list needs `frame`: it keeps its
        /// value on that frame.
        connect_numbers: Vec<NumberConnect>,
        /// The pattern of a tracker that the pattern values change, from 1.
        /// Usual: 1.
        pattern: u32,
        /// The new name of the pattern.
        pattern_name: String,
        /// Off, the track buttons of the effects page pass over the pattern.
        pattern_enabled: bool,
        /// The middle of the box of the pattern, `[x, y]` as fractions of the
        /// picture from its bottom left. On a `frame` where the path of the
        /// pattern has a box, it changes the path on that frame only. Before
        /// or after a tracked path, it changes the first or the last sample.
        /// Elsewhere, it moves the own box of the pattern.
        pattern_center: [f64; 2],
        /// The width of the box of the pattern, from 0.001 to 0.5. It changes
        /// the box in the same way as `pattern_center`.
        pattern_width: f64,
        /// The height of the box of the pattern, from 0.001 to 0.5. It changes
        /// the box in the same way as `pattern_center`.
        pattern_height: f64,
        /// How far the point that a node follows is from the middle of the
        /// pattern, `[x, y]` as fractions of the picture, up. Each from -1000000
        /// to 1000000.
        pattern_offset: [f64; 2],
        /// The width of the search area of a `point` pattern, from 0.001 to 1.
        search_width: f64,
        /// The height of the search area of a `point` pattern, from 0.001 to 1.
        search_height: f64,
        /// The channel in which a track of a `point` pattern looks.
        pattern_channel: PatternChannel,
        /// What a tracker does with its pictures. A `corner_positioning` or a
        /// `perspective_positioning` adds `model` patterns to a tracker with
        /// fewer than four, until it has four.
        operation: TrackerOperation,
        /// Which pictures the `match_move` of a tracker moves and gives.
        merge: TrackerMerge,
        /// Off, the `match_move` of a tracker does not follow the move of the
        /// pivot.
        match_position: bool,
        /// Off, the `match_move` of a tracker does not follow the turn of the
        /// patterns about the pivot.
        match_rotation: bool,
        /// Off, the `match_move` of a tracker does not follow the change of the
        /// distances of the patterns from the pivot.
        match_scaling: bool,
        /// How the `corner_positioning` or the `perspective_positioning` of a
        /// tracker maps the foreground.
        mapping_type: MappingType,
        /// The patterns at the top left, top right, bottom left and bottom
        /// right corner of the `corner_positioning` or the
        /// `perspective_positioning` of a tracker, by their numbers in the list,
        /// from 1 to 256.
        corners: [u32; 4],
        /// The point that the `match_move` of a tracker turns and sizes about.
        pivot_type: PivotType,
        /// The pattern of a `selected` pivot, by its number in the list, from 1.
        pivot_tracker: u32,
        /// A `manual` pivot, `[x, y]` as fractions of the picture from its
        /// bottom left, each from -10 to 10.
        pivot: [f64; 2],
        /// Where the `match_move` of a tracker leaves the pictures where they
        /// are.
        reference_time: ReferenceTime,
        /// The frame of the composition of a `custom` reference time, from
        /// -1000000 to 1000000.
        custom_time: f64,
        /// How many places between the ends of a path the smooth path of a
        /// `start_end` reference time goes through, from 0 to 1000.
        intermediate_points: u32,
        /// Over how many frames the weight of a pattern with a shorter path
        /// goes from 0 to 1, from 0 to 1000000.
        fade_frames: f64,
        /// How a track of a tracker takes the picture of a `point` pattern
        /// again.
        adaptive_mode: AdaptiveMode,
        /// The most that the picture of a `point` pattern can change on a frame
        /// for `best_match` to take it again, from 0 to 1.
        match_tolerance: f64,
        /// Where a track of a tracker puts the new part of a path.
        path_center: PathCenter,
        /// The values of Find of a tracker, in place of those it has, as
        /// `{"subject": "person", "start": 0.6}`. `motion.find` takes each value
        /// that its request leaves out from them. `{}` gives the usual values.
        find: FindValues,
        /// Take the tracked samples of the pattern off: `start` takes those
        /// before `frame`, `end` those after `frame`, and `all` takes each.
        /// The box on `frame` stays as it was. With no sample left, the pattern
        /// has no path, and it goes back to its own box. `all` with `frame`
        /// first moves the middle of the own box to the path on `frame`.
        pattern_trim: PatternTrim,
        /// How the colors of a `background` fill its picture.
        fill: BackgroundFill,
        /// The top left color of a `background`, `[r, g, b, a]`, each from
        /// -1000000 to 1000000. It is the color of `solid_color`.
        top_left: [f64; 4],
        /// The top right color of a `background`, as `top_left`.
        top_right: [f64; 4],
        /// The bottom left color of a `background`, as `top_left`.
        bottom_left: [f64; 4],
        /// The bottom right color of a `background`, as `top_left`.
        bottom_right: [f64; 4],
        /// The form of the gradient of a `background`.
        gradient_type: GradientType,
        /// Where the gradient of a `background` starts, `[x, y]` as fractions
        /// of the picture from its bottom left, each from -10 to 10.
        start: [f64; 2],
        /// Where the gradient of a `background` ends, as `start`.
        end: [f64; 2],
        /// The colors of the gradient of a `background`, a `fast_noise` or a
        /// shading element of a `text_plus`, from 2 to 64 stops. They replace all
        /// the stops. An empty list resets the stops and removes any gradient
        /// keyframes.
        stops: Vec<GradientStop>,
        /// How the gradient of a `background` or a `fast_noise` blends the
        /// colors between two stops.
        interpolation_space: InterpolationSpace,
        /// What the gradient of a `background` or a `fast_noise` shows past
        /// its ends.
        repeat: GradientRepeat,
        /// The samples of the gradient of a `background` or a `fast_noise` in
        /// each pixel.
        sub_pixel: SubPixel,
        /// The Image tab settings of a generator (`background`, `fast_noise`,
        /// `plasma`, `mandelbrot` or `day_sky`). Each value given replaces its
        /// own.
        image: ImageChange,
        /// On, a `fast_noise` has hard lines along some of its contours.
        discontinuous: bool,
        /// On, the level of a `fast_noise` before `brightness` is taken from 1.
        inverted: bool,
        /// The layers of finer noise of a `fast_noise`, from 0 to 10.
        detail: f64,
        /// Half of it is added to the level of a `fast_noise`, from -1000 to 1000.
        brightness: f64,
        /// Scales the noise of a `fast_noise` before `brightness`, from -1000 to 1000.
        contrast: f64,
        /// How fine a `fast_noise` is: its cells across the width of the
        /// picture, from 0 to 1000000. With `lock_xy`, the cells are square.
        /// On a `plasma`, it is the size of all its rings, from 0 to 1000000.
        scale: f64,
        /// Without `lock_xy`, the cells of a `fast_noise` up a distance of one
        /// width of the picture, from 0 to 1000000.
        y_scale: f64,
        /// Moves a `fast_noise` along a third axis, from -1000000 to 1000000.
        seethe: f64,
        /// Added to the `seethe` of a `fast_noise` on each frame, from -1000000
        /// to 1000000.
        seethe_rate: f64,
        /// How the level of a `fast_noise` becomes a color.
        coloring: NoiseColoring,
        /// The color at level 0 of a `two_color` `fast_noise`, as `top_left`.
        color1: [f64; 4],
        /// The color at level 1 of a `two_color` `fast_noise`, as `top_left`.
        color2: [f64; 4],
        /// How a `plasma` joins the values of its circles.
        circle_operation: PlasmaOperation,
        /// The form of the rings of circle 1 of a `plasma`.
        circle1_shape: CircleShape,
        /// The middle of circle 1 of a `plasma`, as `start`.
        circle1_center: [f64; 2],
        /// The size of the rings of circle 1 of a `plasma`: 2 makes them twice
        /// as wide. From 0 to 1000000.
        circle1_scale: f64,
        /// The form of the rings of circle 2 of a `plasma`.
        circle2_shape: CircleShape,
        /// The middle of circle 2 of a `plasma`, as `start`.
        circle2_center: [f64; 2],
        /// The size of the rings of circle 2 of a `plasma`: 2 makes them twice
        /// as wide. From 0 to 1000000.
        circle2_scale: f64,
        /// The form of the rings of circle 3 of a `plasma`.
        circle3_shape: CircleShape,
        /// The middle of circle 3 of a `plasma`, as `start`.
        circle3_center: [f64; 2],
        /// The size of the rings of circle 3 of a `plasma`: 2 makes them twice
        /// as wide. From 0 to 1000000.
        circle3_scale: f64,
        /// The form of the rings of circle 4 of a `plasma`.
        circle4_shape: CircleShape,
        /// The middle of circle 4 of a `plasma`, as `start`.
        circle4_center: [f64; 2],
        /// The size of the rings of circle 4 of a `plasma`: 2 makes them twice
        /// as wide. From 0 to 1000000.
        circle4_scale: f64,
        /// Added to the phase of each channel of a `plasma`, from -1000000 to
        /// 1000000.
        phase: f64,
        /// The phase of red of a `plasma` or a `mandelbrot`, from -1000000 to
        /// 1000000.
        red_phase: f64,
        /// The phase of green, as `red_phase`.
        green_phase: f64,
        /// The phase of blue, as `red_phase`.
        blue_phase: f64,
        /// The phase of the alpha, as `red_phase`.
        alpha_phase: f64,
        /// The point of the plane at the middle of a `mandelbrot` across, from
        /// -3 to 2.
        x_position: f64,
        /// The point of the plane at the middle of a `mandelbrot` up, from -2.1
        /// to 2.1.
        y_position: f64,
        /// How large a `mandelbrot` shows, from 1 to 1000000.
        zoom: f64,
        /// The distance from 0 at which a point leaves a `mandelbrot`, from 2 to
        /// 1000000.
        escape_limit: f64,
        /// The most steps of a point of a `mandelbrot`, from 1 to 1000000.
        iterations: f64,
        /// How the steps of a point of a `mandelbrot` become its level.
        gradient_method: MandelbrotGradient,
        /// How wide the blend of a `mandelbrot` from the set to the outside is,
        /// from 0 to 1.
        gradient_curve: f64,
        /// How many times red of a `mandelbrot` repeats over the levels, from
        /// -1000000 to 1000000.
        red_repetitions: f64,
        /// How many times green repeats, as `red_repetitions`.
        green_repetitions: f64,
        /// How many times blue repeats, as `red_repetitions`.
        blue_repetitions: f64,
        /// How many times the alpha repeats, as `red_repetitions`.
        alpha_repetitions: f64,
        /// The latitude of a `day_sky`, in degrees north, from 0 to 1000000.
        latitude: f64,
        /// The longitude of a `day_sky`, in degrees, from 0 to 1000000.
        longitude: f64,
        /// The hour of the day of a `day_sky`, from 0 to 1000000.
        time: f64,
        /// How hazy the air of a `day_sky` is: 0 is clear and 1 is hazy. From 0
        /// to 1000000.
        turbidity: f64,
        /// The mean light of a `day_sky` before its tone map, from 0 to 1000000.
        exposure: f64,
        /// Multiplies the light of a `day_sky` near the horizon, from 0 to
        /// 1000000.
        horizon_brightness: f64,
        /// Multiplies how fast the light of a `day_sky` changes toward the
        /// horizon, from 0 to 1000000.
        horizon_luminance: f64,
        /// Multiplies the light of a `day_sky` near the sun, from 0 to
        /// 1000000.
        circumsolar_intensity: f64,
        /// Multiplies the width of the light of a `day_sky` near the sun, from
        /// 0 to 1000000.
        circumsolar_width: f64,
        /// Multiplies the backscattered light of a `day_sky`, from 0 to
        /// 1000000.
        backscattered_light: f64,
        /// The day of the month of a `day_sky`, from 1 to 31.
        day: u8,
        /// The month of a `day_sky`, from 1 (January) to 12.
        month: u8,
        /// On, a tone map brings the light of a `day_sky` into 0 to 1.
        tone_mapping: bool,
        ;
        /// The output of a tracker that the node's center follows, as
        /// `{"tracker": "Tracker1", "pattern": 1}` for the offset position of a
        /// pattern, or `{"tracker": "Tracker1", "output": "steady_position"}`
        /// for an output of the whole tracker. With `"size": true`, a mask also
        /// grows, shrinks and turns with the box of the pattern. The node's own
        /// center goes to its usual value. A node with keyframes on its center
        /// is an error. Null stops it, with `frame`: the center then keeps the
        /// point that it follows on that frame.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        connect: Option<Option<Connect>>,
        /// On, `pattern_center`, `pattern_width` and `pattern_height` move the
        /// own box of a `point` pattern, as a drag of its handle does, also on
        /// a frame of its path. The path stays. The request must give `frame`.
        /// The Select Time of the pattern becomes `frame`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pattern_handle: bool,
        /// On, a tracker gets a new `model` pattern at the end of its list, with
        /// `frame` as its Select Time. Its
        /// name is `Pattern` and the count of the patterns that the tracker has
        /// made, also the deleted ones. Thus a deleted number does not come
        /// again. Its place follows the same count.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        add_pattern: bool,
        /// On, a tracker gets a new `point` pattern at the end of its list, with
        /// `frame` as its Select Time. Its
        /// name is `Point` and the count of the patterns that the tracker has
        /// made, also the deleted ones. Thus a deleted number does not come
        /// again. Its place follows the same count.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        add_point: bool,
        /// On, the pattern goes from the tracker. A node that follows it then
        /// has its own center again. A later pattern keeps its nodes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove_pattern: bool,
        #[serde(flatten)]
        values: KindChange,
    }

    /// A change to the Image tab settings of a generator node.
    pub struct ImageChange {
        /// On, the picture has the size and square pixel aspect of the clip's
        /// own picture.
        auto_resolution: bool,
        /// Without `auto_resolution`, the width in pixels, from 1 to 32768.
        width: u32,
        /// Without `auto_resolution`, the height in pixels, from 1 to 32768.
        height: u32,
        /// Without `auto_resolution`, the pixel aspect `[x, y]`, each from
        /// 0.01 to 100.
        pixel_aspect: [f64; 2],
        /// Field handling of the picture.
        process_mode: ProcessMode,
        /// Bit depth and quantization of the output picture.
        depth: ImageDepth,
        /// The color space tag of the picture.
        color_space: ImageColorSpace,
        /// On, applies the inverse transfer curve of `color_space` to RGB.
        remove_curve: bool,
        ;
        /// First composition frame on which the generator produces a picture,
        /// inclusive; null removes the lower bound.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        global_in: Option<Option<i64>>,
        /// Last composition frame on which the generator produces a picture,
        /// inclusive; null removes the upper bound.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        global_out: Option<Option<i64>>,
    }
}

/// The samples of a pattern that `pattern_trim` takes off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatternTrim {
    /// The samples before `frame`.
    Start,
    /// Each sample.
    All,
    /// The samples after `frame`.
    End,
}

vidcut_project::patch_struct! {
    /// A change to the values of an effect's kind: each value given replaces
    /// its own. Every value of every kind is here, and each kind takes its own
    /// (`ops::effect::set`).
    pub struct KindChange {
        /// A Gaussian Blur's strength, from 0 (none) to 1; with `split`, across.
        strength: f64,
        /// A Gaussian Blur across and down at strengths of their own.
        split: bool,
        /// With `split`, a Gaussian Blur's strength down, from 0 to 1.
        vertical_strength: f64,
        /// A Gaussian Blur across on red, green, blue and alpha, `[r, g, b, a]`,
        /// each a multiple of its spread from 0 to 2.
        horizontal_channels: Vec<f64>,
        /// A Gaussian Blur down on red, green, blue and alpha, `[r, g, b, a]`,
        /// each a multiple of its spread from 0 to 2.
        vertical_channels: Vec<f64>,
        /// What a blur takes from beyond the frame's edges. On a Mosaic Blur it
        /// does not change the picture.
        border: Border,
        /// How many cells a Mosaic Blur has, from 0.1 (few, large) to 4000. A
        /// cell is 2 × √(the picture's width × its height, on the frame) / this
        /// high.
        pixel_frequency: f64,
        /// A Mosaic Blur's Smooth Strength, from 0 to 1. It does not change the
        /// picture.
        smooth_strength: f64,
        /// The shape of a Mosaic Blur's cells.
        cell_shape: CellShape,
        /// The size of the box that makes the color of a Mosaic Blur's cell, in
        /// cells, from 0 (the one pixel at its middle) to 2.
        aliasing: f64,
        /// Moves a Mosaic Blur's cells to the right by this many half cells,
        /// from -1 to 1.
        x_offset: f64,
        /// Moves a Mosaic Blur's cells up by this many half cells, from -1 to 1.
        y_offset: f64,
        /// The width of a Mosaic Blur's cell over its height, from 0.001 to 1000.
        aspect: f64,
        /// The point a Mosaic Blur's cells line up on, `[x, y]` as fractions of
        /// the picture on the frame from its bottom left, each from -1000000 to
        /// 1000000.
        position: Vec<f64>,
        /// A Mosaic Blur at twice the size, then the mean of each 2 × 2, for
        /// clean lines between the cells.
        antialias: bool,
        /// On, a Mosaic Blur's cell also takes the mean of the alpha. Off, the
        /// picture keeps its own alpha and the cells keep their colors, so a
        /// clear part adds its cell's color to the tracks below. Off, a Gaussian
        /// Blur node does not blur the alpha.
        blur_alpha: bool,
        /// With `blur_alpha` on, only a Mosaic Blur's cell with no clear part in
        /// its box stays, with an alpha of 1. Elsewhere the alpha is 0, and the
        /// picture's own colors add to the tracks below.
        whole_cells: bool,
        /// What a Glow gives.
        output: GlowOutput,
        /// How a Glow uses the picture's alpha.
        input_alpha: GlowAlpha,
        /// The code value where a Glow's channel starts to shine, from 0 to 1.
        threshold: f64,
        /// With `input_alpha` `is_source`, the alpha where a Glow's picture starts
        /// to shine, from 0 to 1.
        alpha_threshold: f64,
        /// How wide a Glow is, from 0 to 10. The Inspector goes to 3.
        spread: f64,
        /// Multiplies a Glow's spread across by 1 + this and down by 1 − this,
        /// from -1 to 1.
        hv_ratio: f64,
        /// A Glow's spread on red, green and blue, `[r, g, b]`, each a multiple
        /// from 0 to 2.
        relative_spread: Vec<f64>,
        /// How bright a Glow is, from 0 to 10.
        gain: f64,
        /// The gamma of a Glow, from 0.1 to 10.
        gamma: f64,
        /// The colorfulness of a Glow, from 0 to 10. On a Film Grain, how much
        /// the grain differs on red, green and blue, from 0 to 1.
        saturation: f64,
        /// Multiplies a Glow's red, green and blue, `[r, g, b]`, each from 0 to
        /// 1000000.
        color_filter: Vec<f64>,
        /// Adds a second glow to a Glow.
        secondary: bool,
        /// How bright a Glow's second glow is, from 0 to 10.
        secondary_gain: f64,
        /// How wide a Glow's second glow is, from 0 to 3. Its sigma is 3 times
        /// that of a `spread` of the same value.
        secondary_spread: f64,
        /// Multiplies the red, green and blue of a Glow's second glow, `[r, g,
        /// b]`, each from 0 to 1000000.
        secondary_color: Vec<f64>,
        /// Breaks up a Glow with soft noise.
        atmosphere: bool,
        /// How much the noise changes a Glow, from -5 to 5.
        atmosphere_strength: f64,
        /// How much fine noise a Glow has, from 0 to 1.
        atmosphere_detail: f64,
        /// The size of a Glow's noise, from 0.01 to 100.
        atmosphere_scale: f64,
        /// Multiplies the size of a Glow's noise across by 1 + this and down by
        /// 1 − this, from -0.99 to 0.99.
        atmosphere_ratio: f64,
        /// Another pattern of a Glow's noise, from 0 to 1000.
        atmosphere_evolution: f64,
        /// How fast a Glow's noise changes from frame to frame, from 0 to 10.
        atmosphere_seethe: f64,
        /// A Glow's Follow FX Tracker. It does not change the picture.
        atmosphere_tracked: bool,
        /// What a Glow's blur takes from beyond the frame.
        framing: GlowFraming,
        /// How a Glow goes over the picture, or how a Vignette's color mixes
        /// with the picture in `advanced`.
        composite_type: BlendMode,
        /// How much of a Glow's composite shows, how much of a Film Grain
        /// shows, or how much of a shading element of a `text_plus` shows, from
        /// 0 to 1.
        opacity: f64,
        /// A Glow on the picture's negative, which gives the negative of the
        /// result. On a mask node, the mask is the part outside its shape. A
        /// Keyer keeps the picked colors and clears the rest.
        invert: bool,
        /// Takes a Glow away where the picture shines, from 0 to 5.
        recovery: f64,
        /// Gives a Film Grain the values of a film stock: `texture`, `grain_size`,
        /// `grain_strength`, `offset`, `symmetry` and `softness`, with
        /// `saturation` 0. The other values stay. The other values of this change
        /// go on top. A later change of one of these values makes it `custom`.
        /// `custom` changes nothing.
        preset: GrainPreset,
        /// How a Film Grain goes over the picture.
        grain_composite: GrainComposite,
        /// Shows a Film Grain alone, with the picture's alpha.
        grain_only: bool,
        /// The grain of the clip's first frame on each frame. With Freeze
        /// keyframes, a change puts a keyframe of 0 or 1.
        freeze: bool,
        /// The pattern of a Film Grain, from 0 to 1.
        texture: f64,
        /// How large a Film Grain is, from 0 to 1.
        grain_size: f64,
        /// The width of a Film Grain over its height, from 0.2 to 5.
        grain_aspect: f64,
        /// How strong a Film Grain is, from 0 to 1.
        grain_strength: f64,
        /// The code value of a Film Grain with `grain_only`, from 0 to 1. How
        /// far the gradient of a `background` moves along its line, as a part
        /// of its length, from -1000000 to 1000000. How far the levels of the
        /// gradient of a `fast_noise` move, from -1000000 to 1000000.
        offset: f64,
        /// Moves a Film Grain to the dark side, under 0.5, or to the bright side,
        /// from 0 to 1.
        symmetry: f64,
        /// How soft a Film Grain is, or how soft the edge of a Vignette's shape
        /// or of a Keyer's matte is, from 0 to 1.
        softness: f64,
        /// Blurs the picture under a Film Grain, from 0 to 2.
        detail_loss: f64,
        /// Multiplies a Film Grain on red, green and blue, `[r, g, b]`, each from
        /// -10 to 10.
        channel_gains: Vec<f64>,
        /// How much of a Film Grain the dark parts of the picture take, from 0
        /// to 1.
        shadows: f64,
        /// How much of a Film Grain the middle tones of the picture take, from 0
        /// to 1.
        midtones: f64,
        /// How much of a Film Grain the bright parts of the picture take, from 0
        /// to 1.
        highlights: f64,
        /// On, another pattern of a Film Grain with the same look.
        animate: bool,
        /// `basic` is a Vignette's oval in the middle, with its color in the
        /// `normal` mode. `advanced` uses all its values.
        operating_mode: VignetteMode,
        /// The shape of a Vignette, in `advanced`.
        border_shape: VignetteShape,
        /// How large a Vignette's shape is, from 0.01 to 2. How much a `blur`
        /// node blurs, how large a polygon mask is, the size of the foreground
        /// of a merge, or the size of the text of a `text_plus`, from 0 to
        /// 1000000.
        size: f64,
        /// Turns a Vignette's shape counter-clockwise, in `advanced`, in degrees
        /// from -360 to 360. Turns a `mandelbrot` counterclockwise, in degrees
        /// from -1000000 to 1000000.
        rotation: f64,
        /// How much wider than high a Vignette's shape is, from 0.2 to 5.
        anamorphism: f64,
        /// The middle of a Vignette's shape, in `advanced`, `[x, y]` as fractions
        /// of the picture from its bottom left, each from 0 to 1.
        /// The middle of a mask node, where a merge puts the middle of its
        /// foreground, the same way, each from -10 to 10. Where a `text_plus`
        /// puts its text, each from -1000000 to 1000000.
        center: Vec<f64>,
        /// How much of the picture shows through a Vignette's color, in
        /// `advanced`, from 0 (none) to 1 (all).
        transparency: f64,
        /// The color around a Vignette's shape, `[r, g, b]` in code values. The
        /// color of a shading element of a `text_plus`, `[r, g, b]`, each from
        /// -1000000 to 1000000.
        color: Vec<f64>,
        /// How strong a Sharpen's detail of the brightness is, from 1 (no change)
        /// to 5.
        sharpen_amount: f64,
        /// How large each band of a Sharpen's detail is, from 0.01 to 0.1.
        fine_detail_size: f64,
        /// Multiplies the strength of a Sharpen's fine band, from 1 to 5.
        fine_details: f64,
        /// Multiplies the strength of a Sharpen's medium band, from 1 to 5.
        medium_details: f64,
        /// Multiplies the strength of a Sharpen's large band, from 1 to 5.
        large_details: f64,
        /// How strong a Sharpen's detail of the colors is, from 1 to 5.
        sharpen_chroma: f64,
        /// The primaries of the picture that comes in to a Color Space
        /// Transform.
        input_color_space: TransformSpace,
        /// The curve of the picture that comes in to a Color Space Transform.
        input_gamma: TransformGamma,
        /// The primaries of the picture that goes out of a Color Space
        /// Transform.
        output_color_space: TransformSpace,
        /// The curve of the picture that goes out of a Color Space Transform.
        output_gamma: TransformGamma,
        /// How a Color Space Transform fits the light into the range of its
        /// output.
        tone_mapping: TransformToneMapping,
        /// Whether `max_input` sets the input peak luminance of a Color Space
        /// Transform.
        custom_max_input: bool,
        /// The input peak luminance of a Color Space Transform in nits, from 48 to
        /// 10000.
        max_input: f64,
        /// Whether `max_output` sets the top of a Color Space Transform's
        /// output.
        custom_max_output: bool,
        /// The top of a Color Space Transform's output in nits, from 48 to
        /// 10000.
        max_output: f64,
        /// The mid-tone anchor of a Color Space Transform in nits, from 0.01 to
        /// 500.
        adaptation: f64,
        /// The luminance in nits where `saturation_preserving` begins to lower
        /// saturation, from 1 to 500.
        sat_rolloff_start: f64,
        /// The luminance in nits where `saturation_preserving` reaches neutral
        /// gray, from 500 to 20000.
        sat_rolloff_limit: f64,
        /// What a Color Space Transform does to colors outside the output gamut.
        gamut_mapping: TransformGamutMapping,
        /// The saturation level where `saturation_compression` begins to compress,
        /// from 0.5 to 1.2.
        saturation_knee: f64,
        /// The top compressed saturation of `saturation_compression`, from 0.5 to
        /// 1.2.
        saturation_max: f64,
        /// Whether a Color Space Transform applies the OOTF of its output gamma.
        forward_ootf: bool,
        /// Whether a Color Space Transform applies the inverse OOTF of its input
        /// gamma.
        inverse_ootf: bool,
        /// Whether a Color Space Transform changes the white of its input to
        /// that of its output.
        white_point_adaptation: bool,
        /// Whether 1.0 in the linear light of a Color Space Transform's ST2084
        /// and HLG gammas is 203 nits, not 100.
        diffuse_white_203: bool,
        /// Whether a Color Space Transform uses the standard HDR conversion.
        /// Off, an OOTF of an HLG gamma is the HLG OOTF.
        hdr_standard_conversion: bool,
        /// The colors that a Keyer picked in the viewer. `effects.pick` adds
        /// one.
        strokes: Vec<QualifierStroke>,
        /// How far from the picked colors a Keyer's picture is fully clear,
        /// from 0 to 1. At 1 it is clear up to gray.
        key_width: f64,
        /// How much of the screen's color cast a Keyer takes out, from 0 to 1.
        despill: f64,
        /// What a Keyer shows.
        keyer_output: KeyerOutput,
        /// How much a Keyer blurs its matte, from 0 to 2000.
        blur_radius: f64,
        /// How much a Keyer clears specks in the clear part of its
        /// matte, from 0 to 100.
        clean_black: f64,
        /// How much a Keyer fills holes in the kept part of its matte, from 0
        /// to 100.
        clean_white: f64,
        /// A Keyer's matte below this is clear, from 0 to 100.
        black_clip: f64,
        /// A Keyer's matte above this is kept, from 0 to 100.
        white_clip: f64,
        /// Moves the soft edge of a Keyer's matte in, below 0, or out, above 0,
        /// from -100 to 100.
        in_out_ratio: f64,
        /// What `morph_radius` does to a Keyer's matte.
        morph_mode: MorphMode,
        /// How far a Keyer moves the edge of its matte, from 0 to 100.
        morph_radius: f64,
    }

    /// A change to a `PathFollow`: each value given replaces its own.
    #[serde(deny_unknown_fields)]
    pub struct PathFollowSet {
        /// Off, the follow stays and does nothing.
        on: bool,
        /// The clip whose tracker holds the path (`c1`, or `V1@2s`). On an effect
        /// mask or clip grade window, left out means the clip itself.
        clip: ClipRef,
        /// The name of the Tracker node in that clip's composition. Left out, the
        /// clip's first Tracker node is picked.
        node: String,
        /// The number of the pattern in the tracker, from 1. Usual: 1.
        pattern: u32,
        /// Follow the center of the path across and down. Usual: on.
        position: bool,
        /// Follow the change of size of the box of the path from `reference`.
        /// Usual: off.
        scale: bool,
        /// Follow the change of rotation of the box of the path from `reference`.
        /// Usual: off.
        rotation: bool,
        /// Move from the path's position on `reference` instead of pinning the
        /// middle to the path. Usual: off on a clip, title or effect mask; on on a
        /// grade window.
        relative: bool,
        /// Shift from the followed position, `[x, y]` as fractions of the timeline
        /// frame, Y down. Usual: `[0, 0]`.
        offset: [f64; 2],
        ;
        /// Timeline time where `scale`, `rotation` and `relative` position match
        /// the follower's own values; null resets it to automatic.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        reference: Option<Option<TimeSpec>>,
    }

    /// A change to an `EffectMask`: each value given replaces its own.
    #[serde(deny_unknown_fields)]
    pub struct EffectMaskSet {
        /// Off, the mask stays on the effect and does nothing. Usual: on.
        on: bool,
        /// `polygon`, `ellipse` or `rectangle`. Usual: `polygon`.
        shape: EffectMaskShape,
        /// Center of the mask in timeline fractions from top left, Y down.
        /// Usual: `[0.5, 0.5]`.
        center: [f64; 2],
        /// Width and height of an `ellipse` or `rectangle` mask as fractions of
        /// the timeline frame. Usual: `[0.25, 0.25]`.
        size: [f64; 2],
        /// Vertices of a `polygon` mask relative to `center`, in timeline frame
        /// fractions, Y down (3 to 128 points).
        points: Vec<[f64; 2]>,
        /// Counterclockwise rotation in degrees. Usual: 0.
        rotation: f64,
        /// Softness of the mask edge as a fraction of frame width, from 0 to 0.5.
        /// Usual: 0.02.
        soft: f64,
        /// Apply the effect outside the mask instead of inside. Usual: off.
        invert: bool,
        ;
        /// Follow a tracked motion path on this clip or another clip; null takes
        /// it off.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        follow: Option<Option<Box<PathFollowSet>>>,
    }

    /// A change to a clip's Dynamic Zoom: each field given replaces its own,
    /// and the rest stay as they are. A clip without one starts from a start
    /// box 0.8 of the picture and an end box all of it, both in the middle,
    /// `linear`: a pull out.
    #[derive(Copy)]
    #[serde(deny_unknown_fields)]
    pub struct DynamicZoomSet {
        /// The box on the clip's first frame.
        start: ZoomBoxSet,
        /// The box a frame after its last.
        end: ZoomBoxSet,
        /// How it goes from one to the other.
        ease: Ease,
    }

    /// A change to a box of a Dynamic Zoom, which has the picture's shape.
    #[derive(Copy)]
    #[serde(deny_unknown_fields)]
    pub struct ZoomBoxSet {
        /// Its middle, `[x, y]` as fractions of the picture from its top left,
        /// as it shows after the flips, each from -100 to 100: `[0.5, 0.5]` is
        /// the picture's middle.
        center: [f64; 2],
        /// Its width and height as a fraction of the picture's, from 1/100 to
        /// 100.
        size: f64,
    }
}

impl ZoomBoxSet {
    fn on(&self, b: ZoomBox) -> ZoomBox {
        ZoomBox {
            center: self.center.unwrap_or(b.center),
            size: self.size.unwrap_or(b.size),
        }
    }
}

vidcut_project::patch_struct! {
    /// A change to the stabilization of a clip: each field given replaces its
    /// own, and the rest stay as they are. A change of `mode`, `camera_lock`,
    /// `zoom`, `cropping_ratio`, `smooth` or `strength` changes the picture
    /// only when `picture.stabilize` runs again.
    #[derive(Copy)]
    #[serde(deny_unknown_fields)]
    pub struct StabilizationSet {
        /// The motion that the analysis finds and takes out: `perspective`,
        /// `similarity` or `translation`.
        mode: StabilizeMode,
        /// On, the picture holds the view of the first frame. The cropping
        /// ratio, the smoothing and the strength do nothing.
        camera_lock: bool,
        /// On, the picture is zoomed so that no edge shows in the frame.
        zoom: bool,
        /// The share of the width and the height of the picture that stays in
        /// the frame at the most, from 0.25 to 1. At 1 there is no correction.
        cropping_ratio: f64,
        /// How smooth the camera path becomes, from 0.25 to 1.
        smooth: f64,
        /// How much of the correction the picture gets, from -1 to 1.
        strength: f64,
        /// False turns the correction off: it stays and does nothing. True
        /// turns it on again.
        on: bool,
    }
}

impl StabilizationSet {
    pub fn on(&self, s: &Stabilization) -> Stabilization {
        let v = s.values;
        Stabilization {
            values: Stabilizing {
                mode: self.mode.unwrap_or(v.mode),
                camera_lock: self.camera_lock.unwrap_or(v.camera_lock),
                zoom: self.zoom.unwrap_or(v.zoom),
                cropping_ratio: self.cropping_ratio.or(v.cropping_ratio),
                smooth: self.smooth.or(v.smooth),
                strength: self.strength.or(v.strength),
            },
            off: self.on.map_or(s.off, |on| !on),
            made: s.made.clone(),
        }
    }
}

impl DynamicZoomSet {
    pub fn on(&self, z: DynamicZoom) -> DynamicZoom {
        DynamicZoom {
            start: self.start.map_or(z.start, |b| b.on(z.start)),
            end: self.end.map_or(z.end, |b| b.on(z.end)),
            ease: self.ease.unwrap_or(z.ease),
        }
    }
}
