use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::*;

/// The nodes of a clip's composition. They work on the clip's own picture,
/// in its own pixels, before its crop, its transform and its effects. The
/// picture goes from the `media_in` node, through the nodes that each
/// `input` joins, to the `media_out` node. A clip without a composition has
/// `MediaIn1` joined to `MediaOut1`. Without a `media_out` node, or with
/// nothing on its input, the clip shows nothing, and an export stops with
/// an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Composition {
    /// The nodes, in the order they were added.
    pub nodes: Vec<Node>,
    /// The Loop button of the effects page. On, play on the page goes on
    /// at the other end of the clip. Off, it stops at the In or the Out.
    /// Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub loop_play: bool,
    /// On, play that loops turns back at the In and the Out. Off, it goes
    /// on from the other end. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ping_pong: bool,
    /// The frame of the clip's file that is frame 0 of the composition: the
    /// frame at the clip's In when the composition was made. The keyframes
    /// of its nodes and the effects page count frames of the file from it.
    /// A trim of the clip does not move it. Left out when 0.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub start: i64,
}

/// A node of a composition: the clip's picture coming in, a tool, a mask,
/// or the picture going out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Node {
    /// Its name: letters, digits and `_`, with no digit first. No other node
    /// of the composition has it. Requests name the node by it.
    pub name: String,
    #[serde(flatten)]
    pub tool: Tool,
    /// The node whose picture comes in, for a tool and for `media_out`. The
    /// picture of a `merge` goes over it. Left out, nothing comes in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// The node whose picture a `merge` puts over the picture on its
    /// `input`. Left out, a merge passes on its `input`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    /// The mask node on its effect mask input. A tool then works only where
    /// the mask is. A mask adds its own shape to the masks that come in.
    /// On a tool, it can also be a node that gives a picture: one channel of
    /// that picture is then the mask (`mask_channel`). Left out, a tool
    /// works on the whole picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_mask: Option<String>,
    /// The mask node on the detail map input of a `fast_noise`. Where the
    /// mask is clear, the noise has no detail. Left out, the noise has its
    /// full detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_map: Option<String>,
    /// The mask node on the brightness map input of a `fast_noise`. The
    /// level of the noise is multiplied by the mask. Thus where the mask is
    /// clear, the level is 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness_map: Option<String>,
    /// The nodes on the color image inputs of a `text_plus`, for its
    /// shading elements 1 to 8. The picture of each fills its element when
    /// that element's `color_type` is `image`. Left out when no node is
    /// there.
    #[serde(default, skip_serializing_if = "Node::no_color_images")]
    pub color_images: [Option<String>; 8],
    /// On, the node does nothing. A tool passes on the picture that comes
    /// in, and a mask passes on the masks that come in. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pass_through: bool,
    /// On, the values of the node do not change. `comp.set` then takes
    /// only `place`, `pass_through` and `locked`. `comp.key`, `comp.reset`
    /// and the `motion` requests refuse the node. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// How much of a `blur`, an `effect`, a `merge` or a `tracker` shows,
    /// from 0 (the picture on its `input`) to 1 (all of the tool). A
    /// `tracker` with `fg_only` mixes with its `foreground`. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f64>,
    /// Off, a Gaussian Blur `effect` does not blur the alpha. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub blur_alpha: bool,
    /// On, a Color Space Transform `effect` divides RGB by alpha before the
    /// transform and multiplies by alpha afterward. Off, it transforms raw
    /// premultiplied RGB. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub pre_divide_post_multiply: bool,
    /// On, with a mask on its effect mask, a tool works on the full picture,
    /// and its picture is then multiplied by the masks and by its `blend`.
    /// Outside the masks, it is clear. With no mask, and on a `tracker`, it
    /// changes nothing. A mask, `media_in` and `media_out` do not take it.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multiply_by_mask: bool,
    /// With a picture on the effect mask input of a tool: the channel of
    /// that picture that gives the mask. Usual: `alpha`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_channel: Option<MaskChannel>,
    /// With a picture on the effect mask input of a tool: `[low, high]`,
    /// each from -1000000 to 1000000, low at most high. The mask is
    /// (level - low) / (high - low); low equal to high gives a hard step at
    /// low. Usual: `[0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_range: Option<[f64; 2]>,
    /// With a picture on the effect mask input of a tool: `[black, white]`.
    /// White on keeps the mask at 1 at most. The mask is never below 0, so
    /// black changes nothing. Usual: both on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_clip: Option<[bool; 2]>,
    /// Its place in the node editor, `[x, y]` in node widths across and
    /// node heights down.
    pub place: [f64; 2],
    /// The keyframes of its values, on frames of the composition. A value
    /// with keyframes follows them. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
    /// The output of a tracker that its `center` follows. Its own center
    /// is then at its usual value, with no keyframes. A path that
    /// `motion.track` made keeps its first box before it starts and its
    /// last box after it ends. On a frame where a path of `motion.find` has
    /// no box, a mask that follows it has no shape. Left out, the node has
    /// its own center. When `comp.set` stops the connection, the center
    /// keeps the point of that frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<Connect>,
    /// The numbers of the node that follow outputs of trackers, one for
    /// each number. Such a number is at its usual value, with no keyframes.
    /// When `comp.set` takes a number out of the list, the number keeps its
    /// value of that frame. A tracker takes none. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connect_numbers: Vec<NumberConnect>,
}

/// What a node does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum Tool {
    /// The clip's own picture, as its source gives it.
    MediaIn,
    /// The picture that the clip shows: the picture on its `input`.
    MediaOut,
    /// A blur in the clip's own pixels.
    Blur(Blur),
    /// An effect of one of the kinds of the clip's effects, with their
    /// values. It works on the clip's own picture. Each size that follows
    /// the picture on the frame follows the clip's own picture. A Gaussian
    /// Blur's spread is 0.075 × strength² × √(width × height) of the
    /// picture. A Sharpen works in its pixels.
    Effect(EffectKind),
    /// An ellipse mask.
    Ellipse(Mask),
    /// A box mask.
    Rectangle(Mask),
    /// A mask with straight sides through its `points`.
    Polygon(Mask),
    /// A mask made from one channel of the picture on its `input`.
    Bitmap(BitmapMask),
    /// A tracker: the place of the thing in each of its patterns on each
    /// frame. The center of a node can follow a pattern (`connect`). The
    /// picture on its `input` goes on as it comes in.
    Tracker(Tracker),
    /// The picture on its `foreground` over the picture on its `input`.
    Merge(Merge),
    /// Text on a clear picture of the size of the clip's own picture. Its
    /// `effect_mask` crops it.
    TextPlus(Box<TextPlus>),
    /// A picture of one color or of blended colors. Its `effect_mask` crops
    /// it.
    Background(Background),
    /// Smooth noise in one color or in blended colors. Its `effect_mask`
    /// crops it. Masks on its `detail_map` and `brightness_map` set its
    /// detail and its level at each pixel.
    FastNoise(FastNoise),
    /// Bands of color in rings about up to four circles. Its `effect_mask`
    /// crops it.
    Plasma(Plasma),
    /// The Mandelbrot set. Its `effect_mask` crops it.
    Mandelbrot(Mandelbrot),
    /// The light of a clear sky by day, at a place, a date and an hour. Its
    /// `effect_mask` crops it.
    DaySky(DaySky),
}

/// The patterns of a tracker and what it does with its pictures. A field
/// left out is at its usual value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Tracker {
    /// The patterns, in their order. A mask names a pattern by its number
    /// in this list, from 1. From 0 to 256 of them.
    pub patterns: Vec<Pattern>,
    /// What the tracker does with its pictures. Usual: `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<TrackerOperation>,
    /// Which pictures a `match_move` moves and gives. Usual: `fg_over_bg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<TrackerMerge>,
    /// What lies around the moved picture of a `match_move`. Usual:
    /// `canvas`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<MergeEdges>,
    /// How a `match_move` reads the moved picture between its pixels, as on
    /// a `merge`. Usual: `linear`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_method: Option<FilterMethod>,
    /// The window of a `sinc` or a `bessel` filter. Usual: `hanning`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_method: Option<WindowMethod>,
    /// The math that puts one picture of a `match_move` on the other, as on
    /// a `merge`. Only `fg_over_bg` and `bg_over_fg` take it. Usual: `normal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apply_mode: Option<ApplyMode>,
    /// Which parts of the two pictures a `normal` or a `screen` merge
    /// keeps, as on a `merge`. Only `fg_over_bg` and `bg_over_fg` take it.
    /// Usual: `over`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<MergeOperator>,
    /// From 0 to 1, as on a `merge`. Only `fg_over_bg` and `bg_over_fg`
    /// take it. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtractive_additive: Option<f64>,
    /// On, a merge or a tracker that takes the picture of a `match_move`
    /// reads it as this tracker made it. Off, it reads the moved picture,
    /// once, through the two transforms. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flatten_transform: bool,
    /// Off, a `match_move` does not follow the move of the pivot. Usual:
    /// on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub match_position: bool,
    /// Off, a `match_move` does not follow the turn of the patterns about
    /// the pivot. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub match_rotation: bool,
    /// Off, a `match_move` does not follow the change of the distances of
    /// the patterns from the pivot. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub match_scaling: bool,
    /// How a `corner_positioning` or a `perspective_positioning` maps the
    /// foreground. Usual: `perspective`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_type: Option<MappingType>,
    /// The patterns at the top left, top right, bottom left and bottom
    /// right corner of a `corner_positioning` or a
    /// `perspective_positioning`, by their numbers in the list, from 1
    /// to 256. While a corner has no pattern, the tracker gives its
    /// background as it is. Usual: `[1, 2, 3, 4]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<[u32; 4]>,
    /// The point that a `match_move` turns and sizes about. Usual:
    /// `average`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot_type: Option<PivotType>,
    /// The pattern of a `selected` pivot, by its number in the list, from
    /// 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot_tracker: Option<u32>,
    /// A `manual` pivot, `[x, y]` as fractions of the picture from its
    /// bottom left, each from -10 to 10. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[f64; 2]>,
    /// Where a `match_move` leaves the pictures where they are: on one
    /// frame, or on a smooth path. Usual: `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_time: Option<ReferenceTime>,
    /// The frame of the composition of a `custom` reference time, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_time: Option<f64>,
    /// How many places between the first and the last frame of a path
    /// the smooth path of `start_end` goes through, from 0 to 1000. At 0,
    /// it is a straight line. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intermediate_points: Option<u32>,
    /// A pattern whose path starts after the first path of the tracker, or
    /// ends before its last, counts less near those ends. Its weight goes
    /// from 0 to 1 over this many frames, from 0 to 1000000. Usual: 25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_frames: Option<f64>,
    /// How a track takes the picture of a `point` pattern again. Usual:
    /// `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive_mode: Option<AdaptiveMode>,
    /// The most that the picture of a `point` pattern can change on a frame
    /// for `best_match` to take it again, from 0 to 1. At 0 it takes no
    /// change, and at 1 it takes each. Usual: 0.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_tolerance: Option<f64>,
    /// Where a track puts the new part of a path. Usual: `pattern_center`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_center: Option<PathCenter>,
    /// The values of Find of the tracker. `motion.find` takes each value
    /// that its request leaves out from them. Usual: none, which gives the
    /// usual values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub find: Option<FindValues>,
    /// How many patterns the tracker has made, also the ones deleted
    /// since. A new pattern takes the next number in its name, and its
    /// place follows the count. Left out while it is the number of
    /// patterns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<u32>,
}

/// How a track takes the picture of a `point` pattern again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdaptiveMode {
    /// On each frame, it looks for the picture of the box on the first
    /// frame of the track.
    #[default]
    None,
    /// It takes the picture where it found the pattern on each frame, and
    /// looks for that on the next frame. This follows slow changes, and it
    /// can drift.
    EveryFrame,
    /// As `every_frame`, but it keeps the last picture when the new one
    /// differs from the first by more than `match_tolerance`.
    BestMatch,
}

/// Where a track of a tracker puts the new part of a path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PathCenter {
    /// Where the track finds the pattern.
    #[default]
    PatternCenter,
    /// The new part continues the old path, and it moves as the found
    /// pattern moves. It starts from the old path on `select_time` of a
    /// `placed` pattern, else on the first frame of the track. The jump of
    /// a start on another frame than `select_time` is added. With no old
    /// path, as `pattern_center`.
    TrackCenter,
}

/// The way a track follows a pattern.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatternKind {
    /// A neural network (VitTrack) on the CPU follows the box. The box
    /// grows and shrinks with the thing. Its file (715 kB) downloads at its
    /// first use.
    #[default]
    Model,
    /// On each frame, the track looks for the pixels of the box in the
    /// search area around its last place, in one channel. The box keeps its
    /// size.
    Point,
}

/// The channel of the picture in which a `point` pattern is looked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatternChannel {
    /// The red channel.
    Red,
    /// The green channel.
    Green,
    /// The blue channel.
    Blue,
    /// The alpha channel.
    Alpha,
    /// 0.2126 red, 0.7152 green and 0.0722 blue.
    #[default]
    Luminance,
    /// The channel in which the box has the most contrast on the first
    /// frame of the track.
    Auto,
}

/// The values of Find of a tracker, as `motion.find` takes them. A value
/// left out is at its usual value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FindValues {
    /// The kind of thing to find. Usual: `face`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    /// The neural network that finds the things: `fast`, or `slow` for
    /// `face`. Usual: `fast`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<FindModel>,
    /// The longer side, in pixels, of the picture that the model sees,
    /// from 320 to 3840. Usual: as `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// The score, from 0 to 1, at which a box starts a path. Usual: as
    /// `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f32>,
    /// The score, from 0 to `start`, at which a box continues a path.
    /// Usual: as `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<f32>,
    /// How much a box must overlap the last box of a path to join that
    /// path, from 0 to 1. Usual: 0.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap: Option<f64>,
    /// The seconds that a path waits for its thing while no box joins it,
    /// from 0 to 60. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<f64>,
    /// The seconds that a path must last, from 0 to 60. Usual: as
    /// `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortest: Option<f64>,
    /// The share of its frames on which a path must have a box, from 0 to
    /// 1. Usual: as `motion.find` tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steady: Option<f64>,
}

/// What a `tracker` does with its pictures.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackerOperation {
    /// It gives its background as it is.
    #[default]
    None,
    /// It moves, turns and sizes a picture as the patterns move from their
    /// reference places. P is the place of a pattern and C the pivot, in
    /// pixels. The turn is the weighted mean change of the angle of P - C,
    /// over the patterns that are on. The size is the sum of the weights
    /// over the weighted sum of |P - C| at the reference / |P - C| now. A
    /// pattern at the pivot is not counted.
    MatchMove,
    /// It puts the corners of the foreground on the four patterns of
    /// `corners`, as they are on each frame. A pattern place `[x, y]` is at
    /// pixel `[x × width, y × height]` from the bottom left, with the pixel
    /// centers at whole numbers. The foreground uses the same rule.
    CornerPositioning,
    /// It stretches the foreground so that the four patterns of `corners`
    /// go to the corners of the picture. It uses the pixel rule of
    /// `corner_positioning`.
    PerspectivePositioning,
}

/// How a `corner_positioning` or a `perspective_positioning` tracker maps
/// the foreground between its four corners.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MappingType {
    /// The foreground spreads evenly between the four corners. A line
    /// along its width or its height stays straight.
    Bilinear,
    /// A straight line stays straight, as on a flat picture seen at a
    /// slant.
    #[default]
    Perspective,
}

/// Which pictures the `match_move` of a `tracker` moves and gives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackerMerge {
    /// The background, moved back to where it was on the reference frame.
    BgOnly,
    /// The foreground, moved with the patterns. Clear around it.
    FgOnly,
    /// The foreground, moved with the patterns, on the background.
    #[default]
    FgOverBg,
    /// The background of `bg_only`, on the foreground. The foreground does
    /// not move.
    BgOverFg,
}

/// The point that the `match_move` of a `tracker` turns and sizes about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PivotType {
    /// The mean place of the patterns that are on.
    #[default]
    Average,
    /// The pattern of `pivot_tracker`, also when it is off.
    Selected,
    /// The point of `pivot`, on each frame.
    Manual,
}

/// The reference place of each pattern of the `match_move` of a `tracker`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceTime {
    /// Its place on the first frame of its path.
    #[default]
    Start,
    /// A smooth path through its places on the first frame of its path,
    /// on the last, and on `intermediate_points` frames evenly between.
    StartEnd,
    /// Its place on the last frame of its path.
    End,
    /// Its place on the frame of `custom_time`.
    Custom,
}

/// A pattern of a tracker: a box on the clip's own picture, and its motion
/// path (`motion.track`, `motion.find`, `motion.set`). On each frame, the
/// pattern is where its path puts it. Without a path, it is where its own
/// box is. A field left out is at its usual value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Pattern {
    /// Its name in the list of the tracker, for example `Pattern 1`. A new
    /// pattern takes the number of the patterns that the tracker has made.
    pub name: String,
    /// Off, the track buttons of the effects page pass over the pattern.
    /// `motion.track` still tracks it. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub enabled: bool,
    /// Its motion path, on frames of the clip's file. A track of the
    /// pattern makes it, and `motion.find` gives a pattern with a path for
    /// each thing it finds. Left out before a track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<MotionPath>,
    /// The middle of its own box, `[x, y]` as fractions of the picture from
    /// its bottom left, each from -10 to 10. A new pattern of a tracker is
    /// at `[0.25, 0.75]`, `[0.75, 0.75]`, `[0.25, 0.25]` or `[0.75, 0.25]`
    /// for the first four patterns that it makes, and then at `[0.5, 0.5]`.
    /// Usual: `[0.25, 0.75]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The width of its own box, as a fraction of the width of the picture,
    /// from 0.001 to 0.5. Usual: 0.03.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// The height of its own box, as a fraction of the height of the
    /// picture, from 0.001 to 0.5. Usual: 0.0534.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// How far the point that a node follows is from the middle of the
    /// pattern, `[x, y]` as fractions of the width and the height of the
    /// picture, up. Each from -1000000 to 1000000. Usual: `[0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// How a track follows it. Usual: `model`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PatternKind>,
    /// The width of the area around the box in which a track of a `point`
    /// pattern looks on the next frame, as a fraction of the width of the
    /// picture, from 0.001 to 1. Usual: 0.125.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_width: Option<f64>,
    /// The height of that area, as a fraction of the height of the
    /// picture, from 0.001 to 1. Usual: 0.125.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_height: Option<f64>,
    /// The channel in which a track of a `point` pattern looks. Usual:
    /// `luminance`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<PatternChannel>,
    /// The frame of the composition where its box was set last: the frame
    /// of `add_pattern` or `add_point`, or of the last move of its box with
    /// `pattern_handle`. From -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub select_time: Option<i64>,
    /// On, its own box was set after its last track: by `add_pattern`,
    /// `add_point` or a move with `pattern_handle`. A track turns it off.
    /// While it is on, a `point` pattern shows its own box on each frame.
    /// A track of it then starts from its own box on `select_time`. On
    /// another frame, it starts where the picture of the own box on
    /// `select_time` matches best, in the search area around the own box.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub placed: bool,
    /// The Tracked Center of a pattern with no path, `[x, y]` as fractions
    /// of the picture from its bottom left, each from -10 to 10. A move
    /// with `pattern_handle` leaves it where it was. A node follows the own
    /// box, not this point. Left out while it is the middle of the own box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked_center: Option<[f64; 2]>,
    /// The keyframes of its `x_offset` and `y_offset`, and of the
    /// `search_width` and `search_height` of a `point` pattern, on frames of
    /// the composition. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
}

/// An output of a tracker that the center of a node follows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Connect {
    /// The name of the tracker node in the same composition.
    pub tracker: String,
    /// The number of the pattern in the list of the tracker, from 1. Left
    /// out for an output of the whole tracker: `steady_axis`, and its own
    /// `steady_position` and `unsteady_position`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<u32>,
    /// Which output of the pattern or of the tracker. Usual:
    /// `offset_position`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<PointOutput>,
    /// On, a mask also grows, shrinks and turns with the box of the
    /// pattern: its width, its height and its points are then fractions of
    /// that box. Off, only its center follows. Only a mask takes it, with
    /// `offset_position`. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub size: bool,
}

/// An output of a tracker that gives a point, as fractions of the picture
/// from its bottom left, with any `operation`. The output of a pattern
/// refers to its place on the first frame of its path. The output of the
/// whole tracker refers to the places at its `reference_time`, about the
/// pivot of its `pivot_type`. On the current frame, each place there has
/// the `offset` of its pattern.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PointOutput {
    /// The middle of the pattern plus the `offset` of the pattern.
    #[default]
    OffsetPosition,
    /// The same point as `offset_position`.
    PerspectiveOffsetPosition,
    /// `[0.5, 0.5]` less the move since the reference place: the move of
    /// the pattern, or the move of the pivot for the whole tracker. A
    /// center there counters the move.
    SteadyPosition,
    /// `[0.5, 0.5]` plus the move since the reference place.
    UnsteadyPosition,
    /// The pivot on the frame. Only the whole tracker gives it.
    SteadyAxis,
}

impl PointOutput {
    pub const fn id(self) -> &'static str {
        match self {
            Self::OffsetPosition => "offset_position",
            Self::PerspectiveOffsetPosition => "perspective_offset_position",
            Self::SteadyPosition => "steady_position",
            Self::UnsteadyPosition => "unsteady_position",
            Self::SteadyAxis => "steady_axis",
        }
    }
}

/// A number of a node that follows an output of a tracker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NumberConnect {
    /// The number: one value of the node that is not a point, for example
    /// `size` or `angle`.
    pub value: EffectValue,
    /// The name of the tracker node in the same composition.
    pub tracker: String,
    /// Which output of the tracker.
    pub output: NumberOutput,
}

/// An output of a tracker that gives a number, with any `operation`. The
/// turn and the size come from the places of the patterns, as for a
/// `match_move` with `match_rotation` and `match_scaling` on. On the
/// current frame, each place has the `offset` of its pattern. With one
/// pattern, the turn is 0 and the size is 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NumberOutput {
    /// The degrees that counter the turn: the turn, clockwise.
    SteadyAngle,
    /// The size that counters the change of size: the weighted mean of
    /// |P - C| at the reference / |P - C| now. P is the place of a pattern
    /// and C the pivot, in pixels.
    SteadySize,
    /// The degrees of the turn, counterclockwise.
    UnsteadyAngle,
    /// 1 / `steady_size`.
    UnsteadySize,
}

impl NumberOutput {
    pub const fn id(self) -> &'static str {
        match self {
            Self::SteadyAngle => "steady_angle",
            Self::SteadySize => "steady_size",
            Self::UnsteadyAngle => "unsteady_angle",
            Self::UnsteadySize => "unsteady_size",
        }
    }
}

/// A merge of the picture on the `foreground` of its node over the
/// picture on its `input`, the background. The result has the size of the
/// background. First the foreground is flipped, sized, turned and moved,
/// about its middle, and read with its `filter_method`. A field left out is
/// at its usual value. Its numbers can have keyframes, in the `keys` of its
/// node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Merge {
    /// Where the middle of the foreground goes, `[x, y]` as fractions of
    /// the background from its bottom left, each from -10 to 10. Usual:
    /// `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The size of the foreground, from 0 to 1000000. At 1, a pixel of the
    /// foreground is a pixel of the background. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Degrees the foreground is turned counterclockwise. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// On, the foreground is mirrored left to right. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    /// On, the foreground is mirrored top to bottom. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
    /// On, the foreground moves, turns and sizes the other way: the merge
    /// undoes its `center`, `angle` and `size`. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert_transform: bool,
    /// On, a merge or a tracker that takes this picture reads it as this
    /// merge made it. Off, it reads the foreground of this merge, once,
    /// through the two transforms. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flatten_transform: bool,
    /// What lies around the foreground. Usual: `canvas`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<MergeEdges>,
    /// How the foreground is read between its pixels. Usual: `linear`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_method: Option<FilterMethod>,
    /// The window of a `sinc` or a `bessel` filter. Usual: `hanning`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_method: Option<WindowMethod>,
    /// The math that puts the foreground on the background. Usual: `normal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apply_mode: Option<ApplyMode>,
    /// Which parts of the two pictures a `normal` or a `screen` merge
    /// keeps. Usual: `over`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<MergeOperator>,
    /// From 0 to 1. At 0, the colors of the foreground are multiplied by
    /// its alpha first: a foreground with straight colors. At 1, they are
    /// used as they are: premultiplied colors. Only a `normal` merge uses
    /// it. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtractive_additive: Option<f64>,
    /// What the alpha of the foreground is multiplied by, from 0 to 1. At
    /// 0, a `normal` foreground is added to the background. The other apply
    /// modes multiply the colors of the foreground too. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_gain: Option<f64>,
    /// How much less the alpha of the foreground covers the background,
    /// from 0 to 1. The foreground is still added in full. Only a `normal`
    /// merge with the `over` operator uses it. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burn_in: Option<f64>,
    /// On, a `normal` or a `screen` merge counts an alpha above 1 as 1
    /// where the foreground covers the background, and a `screen` merge
    /// also each color. Off, such a foreground takes away more than the
    /// whole background. Usual: on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clamp_coverage: Option<bool>,
    /// The width that the center is shown in: its x shows as x × this
    /// width. It does not change the picture. From 1 to 32767. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_width: Option<f64>,
    /// The height that the center is shown in: its y shows as y × this
    /// height. From 1 to 32767. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_height: Option<f64>,
    /// On, the reference size is the size of the picture of the clip, and
    /// the reference width and height cannot be set or keyed. Turned off,
    /// they keep that size. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_resolution: bool,
    /// On, the merge puts the pixels of the two pictures in the order of
    /// their depth channels. A picture without a depth channel is merged as
    /// usual, and no picture has one. Thus this changes nothing. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub depth_merge: bool,
    /// What a depth merge adds to the depth of the foreground, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground_z_offset: Option<f64>,
    /// As `subtractive_additive`, for the pixels of the background that a
    /// depth merge puts in front of the foreground, from 0 to 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_subtractive_additive: Option<f64>,
}

/// The picture of a `background` node: one color, or colors that blend
/// across it. A color is `[r, g, b, a]`, each from -1000000 to 1000000. A
/// field left out is at its usual value. Its numbers can have keyframes, in
/// the `keys` of its node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Background {
    /// How the colors fill the picture. Usual: `solid_color`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<BackgroundFill>,
    /// The color of `solid_color`, the left of `horizontal`, the top of
    /// `vertical` and the top left of `four_corner`. Usual: `[0, 0, 0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_left: Option<[f64; 4]>,
    /// The right of `horizontal` and the top right of `four_corner`.
    /// Usual: `[0, 0, 0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_right: Option<[f64; 4]>,
    /// The bottom of `vertical` and the bottom left of `four_corner`.
    /// Usual: `[0, 0, 0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_left: Option<[f64; 4]>,
    /// The bottom right of `four_corner`. Usual: `[0, 0, 0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_right: Option<[f64; 4]>,
    /// The form of a `gradient`. Usual: `linear`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_type: Option<GradientType>,
    /// Where a `gradient` starts, `[x, y]` as fractions of the picture from
    /// its bottom left, each from -10 to 10. Usual: `[0, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<[f64; 2]>,
    /// Where a `gradient` ends, as `start`. Usual: `[1, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<[f64; 2]>,
    /// The colors of a `gradient`, from 2 to 64 stops. Left out, black at
    /// 0 and white at 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stops: Vec<GradientStop>,
    /// Keyframes of the gradient `stops`, on frames of the composition.
    /// Left out when the gradient is not keyed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_keys: Vec<GradientKey>,
    /// How a `gradient` blends the colors between two stops. Usual: `rgb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpolation_space: Option<InterpolationSpace>,
    /// Moves a `gradient` along its line, as a part of its length, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// What a `gradient` shows past its start and its end. Usual: `once`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<GradientRepeat>,
    /// The samples of a `gradient` in each pixel. Usual: `1x1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_pixel: Option<SubPixel>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// How the colors of a `background` fill its picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundFill {
    /// One color, `top_left`.
    #[default]
    SolidColor,
    /// `top_left` at the left blends into `top_right` at the right. The
    /// first column of pixels is `top_left`, the last is `top_right`.
    Horizontal,
    /// `top_left` at the top blends into `bottom_left` at the bottom. The
    /// top row of pixels is `top_left`, the bottom row is `bottom_left`.
    Vertical,
    /// The four colors in their corner pixels blend across, then down.
    FourCorner,
    /// The `stops` from `start` to `end`, in the form of `gradient_type`.
    Gradient,
}

/// The form of the gradient of a `background`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradientType {
    /// Along the straight line from `start` to `end`.
    #[default]
    Linear,
    /// The linear gradient, mirrored on each side of `start`.
    Reflect,
    /// In squares about `start`.
    Square,
    /// In a cross about `start`.
    Cross,
    /// In circles about `start`.
    Radial,
    /// In a counterclockwise sweep about `start`.
    Angle,
}

/// How a gradient blends the colors between two stops. The alpha blends in a
/// straight line in each space.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InterpolationSpace {
    /// Red, green and blue each blend in a straight line.
    #[default]
    Rgb,
    /// The hue turns the shorter way, and lightness and saturation blend in
    /// straight lines. A gray has the hue of red.
    Hls,
    /// The hue turns the shorter way, and saturation and value blend in
    /// straight lines. A gray has the hue of red.
    Hsv,
    /// CIE L*a*b* with the D65 white blends in straight lines. The colors
    /// go to XYZ as linear values with the Rec. 709 primaries.
    Lab,
}

/// The picture of a `plasma` node. Each circle gives a value v at each
/// pixel, and `circle_operation` joins the values of the circles into one
/// value. Each channel is then `(1 + cos(2π × (v + phase + its own
/// phase))) / 2`.
/// A field left out is at its usual value. Its numbers can have keyframes,
/// in the `keys` of its node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Plasma {
    /// The size of all rings: 2 makes them twice as wide. From 0 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// How the values of the circles join. Usual: `add`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle_operation: Option<PlasmaOperation>,
    /// The four circles, from circle 1 to circle 4.
    #[serde(default, skip_serializing_if = "Plasma::circles_usual")]
    pub circles: [PlasmaCircle; 4],
    /// Added to the phase of each channel, from -1000000 to 1000000.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<f64>,
    /// The phase of red, from -1000000 to 1000000. Usual: 0.0625.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_phase: Option<f64>,
    /// The phase of green, from -1000000 to 1000000. Usual: 0.1875.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_phase: Option<f64>,
    /// The phase of blue, from -1000000 to 1000000. Usual: 0.3125.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_phase: Option<f64>,
    /// The phase of the alpha, from -1000000 to 1000000. Usual: 0.4375.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_phase: Option<f64>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// The picture of a `mandelbrot` node: the points of the plane that stay
/// near 0 when z × z + the point is taken again and again from z = 0. A
/// point that leaves gets a level from its steps, and each channel gets a
/// color from the level. A field left out is at its usual value. Its
/// numbers can have keyframes, in the `keys` of its node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mandelbrot {
    /// The point of the plane at the middle of the picture across, from -3
    /// to 2. Usual: -0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_position: Option<f64>,
    /// The point of the plane at the middle of the picture up, from -2.1 to
    /// 2.1. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_position: Option<f64>,
    /// How large the set shows, from 1 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f64>,
    /// A point leaves the set when its distance from 0 is this or more, from
    /// 2 to 1000000. Usual: 16.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escape_limit: Option<f64>,
    /// The most steps of a point, from 1 to 1000000. Usual: 256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<f64>,
    /// Turns the set counterclockwise about the middle of the picture, in
    /// degrees, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// How the steps of a point become its level. Usual:
    /// `continuous_potential`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_method: Option<MandelbrotGradient>,
    /// How wide the blend from the set to the outside is, from 0 to 1. Usual:
    /// 0.125.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_curve: Option<f64>,
    /// How many times red repeats over the levels, from -1000000 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_repetitions: Option<f64>,
    /// How many times green repeats over the levels, as `red_repetitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_repetitions: Option<f64>,
    /// How many times blue repeats over the levels, as `red_repetitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_repetitions: Option<f64>,
    /// How many times the alpha repeats over the levels, as
    /// `red_repetitions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_repetitions: Option<f64>,
    /// Moves red along the levels, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_phase: Option<f64>,
    /// Moves green along the levels, as `red_phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_phase: Option<f64>,
    /// Moves blue along the levels, as `red_phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_phase: Option<f64>,
    /// Moves the alpha along the levels, as `red_phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_phase: Option<f64>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// The picture of a `day_sky` node: the whole sky. The left edge looks south
/// and a quarter of the width looks east. The top looks up and the bottom
/// looks at the horizon. The light is not clamped without `tone_mapping`. A field left out is at its usual
/// value. Its numbers can have keyframes, in the `keys` of its node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DaySky {
    /// The latitude of the place, in degrees north, from 0 to 1000000.
    /// Usual: 41.38.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latitude: Option<f64>,
    /// The longitude of the place, in degrees, from 0 to 1000000. Usual:
    /// 2.15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longitude: Option<f64>,
    /// The day of the month, from 1 to 31. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<u8>,
    /// The month, from 1 (January) to 12. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub month: Option<u8>,
    /// The hour of the day, from 0 to 1000000. Usual: 12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<f64>,
    /// How hazy the air is: 0 is clear and 1 is hazy. From 0 to 1000000.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turbidity: Option<f64>,
    /// On, a tone map brings the light into 0 to 1. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub tone_mapping: bool,
    /// With `tone_mapping`, the mean light of the picture before the tone
    /// map, from 0 to 1000000. Usual: 0.72.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure: Option<f64>,
    /// Multiplies the light near the horizon, from 0 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon_brightness: Option<f64>,
    /// Multiplies how fast the light changes toward the horizon, from 0 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon_luminance: Option<f64>,
    /// Multiplies the light near the sun, from 0 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circumsolar_intensity: Option<f64>,
    /// Multiplies the width of the light near the sun, from 0 to 1000000.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circumsolar_width: Option<f64>,
    /// Multiplies the backscattered light, from 0 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backscattered_light: Option<f64>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// How the steps of a point of a `mandelbrot` become its level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MandelbrotGradient {
    /// A smooth level from the steps and from the distance at the last step.
    /// The outside blends into the set.
    #[default]
    ContinuousPotential,
    /// A level from the steps alone. Each step gives a band of one level.
    Iterations,
}

/// A circle of a `plasma`. A field left out is at its usual value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlasmaCircle {
    /// The form of its rings. Usual: `type1` on circle 1 and `type2` on
    /// the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<CircleShape>,
    /// Its middle, `[x, y]` as fractions of the picture from its bottom
    /// left, each from -10 to 10. Usual: `[0.33, 0.67]`, `[0.67, 0.67]`,
    /// `[0.67, 0.33]` and `[0.33, 0.33]` on circles 1 to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The size of its rings: 2 makes them twice as wide. From 0 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
}

/// The form of the rings of a circle of a `plasma`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CircleShape {
    /// The circle gives no value. It is not in `circle_operation`.
    None,
    /// Rings of the same width all the way out.
    Type1,
    /// Rings that get wider and narrower again, with dark blue at the middle
    /// with the usual phases.
    Type2,
}

/// How a `plasma` joins the values of its circles. The circles join in
/// turn, from circle 1 to circle 4. A circle
/// with the shape `none` is not in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlasmaOperation {
    /// The value plus the value of the circle.
    #[default]
    Add,
    /// The value less the value of the circle.
    Subtract,
    /// The value times the value of the circle.
    Multiply,
    /// The value divided by the value of the circle.
    Divide,
    /// The larger of the two values.
    Maximum,
    /// The smaller of the two values.
    Minimum,
    /// The size of the difference between the two values.
    Difference,
}

/// What a gradient shows when its `offset` moves it past its start and its
/// end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradientRepeat {
    /// The colors of the ends go on.
    #[default]
    Once,
    /// The gradient starts again.
    Repeat,
    /// The gradient goes back and forth.
    PingPong,
}

/// How many samples a gradient takes across and down in each pixel. The
/// colors of the samples are averaged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum SubPixel {
    /// One sample.
    #[default]
    #[serde(rename = "1x1")]
    One,
    /// 2 by 2 samples.
    #[serde(rename = "2x2")]
    Two,
    /// 3 by 3 samples.
    #[serde(rename = "3x3")]
    Three,
    /// 4 by 4 samples.
    #[serde(rename = "4x4")]
    Four,
    /// 5 by 5 samples.
    #[serde(rename = "5x5")]
    Five,
}

/// A color of a gradient, at a place along it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradientStop {
    /// Its place, from 0 (the start) to 1 (the end).
    pub position: f64,
    /// `[r, g, b, a]`, each from -1000000 to 1000000.
    pub color: [f64; 4],
}

/// A keyframe of the color stops of a gradient, on a frame of the
/// composition. Between two keyframes, stops interpolate stop by stop; a
/// shorter list is padded by repeating its last stop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradientKey {
    /// The frame of the composition.
    pub frame: i64,
    /// The stops on this frame, from 2 to 64 stops.
    pub stops: Vec<GradientStop>,
    /// How the blend enters or leaves this keyframe. Left out when linear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
}

/// The picture of a `fast_noise` node: smooth noise, colored by two colors
/// or by a gradient. Its level is 0.5 with no noise, or 0 with
/// `discontinuous`, and it is not clamped.
/// A color is `[r, g, b, a]`, each from -1000000 to 1000000. A field left
/// out is at its usual value. Its numbers can have keyframes, in the `keys`
/// of its node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FastNoise {
    /// On, each layer of the noise is its absolute value, with hard lines
    /// along some of its contours. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub discontinuous: bool,
    /// On, the level before `brightness` is taken from 1. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inverted: bool,
    /// The middle of the noise, `[x, y]` as fractions of the picture from
    /// its bottom left, each from -10 to 10. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// How many layers of finer noise it adds, from 0 to 10. A part of 1
    /// adds a part of the next layer. 0 gives a flat level. Usual: 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<f64>,
    /// Half of it is added to the level, from -1000 to 1000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<f64>,
    /// Scales the noise before `brightness`, from -1000 to 1000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f64>,
    /// Off, `y_scale` sets how fine the noise is down. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub lock_xy: bool,
    /// How fine the noise is: the cells of the noise across the width of
    /// the picture, from 0 to 1000000. With `lock_xy`, the cells are square.
    /// Usual: 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Without `lock_xy`, the cells of the noise up a distance of one width
    /// of the picture, from 0 to 1000000. Usual: 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_scale: Option<f64>,
    /// Turns the noise counterclockwise about `center`, in degrees, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// Moves the noise along a third axis, so that it changes in place,
    /// from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seethe: Option<f64>,
    /// On each frame of the composition, a tenth of it is added to
    /// `seethe`. From -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seethe_rate: Option<f64>,
    /// How the level becomes a color. Usual: `two_color`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coloring: Option<NoiseColoring>,
    /// The color at level 0 of `two_color`. Usual: `[0, 0, 0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color1: Option<[f64; 4]>,
    /// The color at level 1 of `two_color`. Usual: `[1, 1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color2: Option<[f64; 4]>,
    /// The colors of `gradient` at the levels of their places, from 2 to 64
    /// stops. Left out, black at 0 and white at 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stops: Vec<GradientStop>,
    /// Keyframes of the gradient `stops`, on frames of the composition.
    /// Left out when the gradient is not keyed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_keys: Vec<GradientKey>,
    /// How `gradient` blends the colors between two stops. Usual: `rgb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpolation_space: Option<InterpolationSpace>,
    /// Moves the level of `gradient` along its stops: the level less the
    /// offset gives the color. From -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// What `gradient` shows below level 0 and above level 1. Usual: `once`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<GradientRepeat>,
    /// The samples of `gradient` in each pixel. Usual: `1x1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_pixel: Option<SubPixel>,
    /// The size of the picture.
    #[serde(default, skip_serializing_if = "ImageFormat::is_usual")]
    pub image: ImageFormat,
}

/// How the level of a `fast_noise` becomes a color.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoiseColoring {
    /// `color1` at level 0 blends into `color2` at level 1.
    #[default]
    TwoColor,
    /// The `stops` at their levels.
    Gradient,
}

/// The size, pixel shape, bit depth, active frame range and color space of
/// the picture that a node makes. A field left out is at its usual value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImageFormat {
    /// On, the picture has the size and square pixel aspect of the clip's
    /// own picture. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub auto_resolution: bool,
    /// Without `auto_resolution`, the width in pixels, from 1 to 32768.
    /// Usual: the width of the clip's own picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Without `auto_resolution`, the height in pixels, from 1 to 32768.
    /// Usual: the height of the clip's own picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Without `auto_resolution`, the pixel aspect `[x, y]`, each from 0.01
    /// to 100. Usual: `[1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_aspect: Option<[f64; 2]>,
    /// Field handling of the picture. Usual: `full_frames`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_mode: Option<ProcessMode>,
    /// Bit depth and quantization of the output picture. Usual: `default`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<ImageDepth>,
    /// First composition frame on which the generator produces a picture,
    /// inclusive. Left out, active on all frames up to `global_out`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_in: Option<i64>,
    /// Last composition frame on which the generator produces a picture,
    /// inclusive. Left out, active on all frames from `global_in`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_out: Option<i64>,
    /// The color space tag of the picture. Usual: `no_change`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<ImageColorSpace>,
    /// On, applies the inverse transfer curve of `color_space` to RGB.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remove_curve: bool,
}

impl Default for ImageFormat {
    fn default() -> Self {
        Self {
            auto_resolution: true,
            width: None,
            height: None,
            pixel_aspect: None,
            process_mode: None,
            depth: None,
            global_in: None,
            global_out: None,
            color_space: None,
            remove_curve: false,
        }
    }
}

/// Field handling for a generator's picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProcessMode {
    /// Progressive full frames.
    #[default]
    FullFrames,
    /// NTSC interlaced fields.
    NtscFields,
    /// PAL or HD interlaced fields.
    PalHdFields,
    /// PAL or HD interlaced fields, reversed order.
    PalHdFieldsReversed,
    /// NTSC interlaced fields, reversed order.
    NtscFieldsReversed,
}

/// Bit depth of a generator's picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageDepth {
    /// Composition default: 32-bit floating point, unclamped.
    #[default]
    Default,
    /// 8-bit unsigned integer: clamped to `[0, 1]` and quantized in `1/255` steps.
    Int8,
    /// 16-bit unsigned integer: clamped to `[0, 1]` and quantized in `1/65535` steps.
    Int16,
    /// 16-bit floating point: unclamped, rounded to nearest half float.
    Float16,
    /// 32-bit floating point, unclamped.
    Float32,
}

/// Color space metadata and transfer curve for a generator's picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageColorSpace {
    /// Keep the composition color space without changing pixel values.
    #[default]
    NoChange,
    /// sRGB (IEC 61966-2-1).
    Srgb,
    /// Rec. 709 display (gamma 2.4).
    Rec709Display,
    /// Rec. 709 scene transfer curve.
    Rec709Scene,
    /// Rec. 2020 transfer curve.
    Rec2020,
    /// P3-D65 (gamma 2.6).
    P3D65,
    /// P3-DCI (gamma 2.6).
    P3Dci,
    /// Adobe RGB (gamma 2.19921875).
    AdobeRgb,
    /// NTSC 1953 (gamma 2.2).
    Ntsc,
    /// PAL/SECAM EBU (gamma 2.8).
    Pal,
    /// SMPTE-C (gamma 2.2).
    SmpteC,
    /// Linear light (no transfer curve).
    Linear,
}

/// The text of a `text_plus` node and how it lies on the picture. S is its
/// `size` and W the width of the picture. The line height of the font, from
/// its ascent to its descent, is 0.8 × S × W. A field left out is at its
/// usual value. Its numbers can have keyframes, in the `keys` of its node.
/// It draws its text with each of its shading elements that is on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextPlus {
    /// The text. A line break starts a new line. Usual: no text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The font family. Usual: Open Sans where it is installed, else the
    /// sans-serif font of the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// The face of the family, for example `Regular`, `Bold` or `Bold
    /// Italic`. Usual: `Bold`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// S, from 0 to 1000000. Usual: 0.08.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// The space between two characters grows by (tracking - 1) × S × W,
    /// from -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    /// The baselines of two lines are 0.8 × S × W × line spacing apart, from
    /// -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
    /// The point of the text that goes on `center`, down, from -1000000 to
    /// 1000000. At
    /// -1 the top of the block, which is one em less the descent of the font
    /// above the first baseline. At 1 the last baseline. In between, a
    /// straight blend; 0 is the middle. In a text box with `wrap_to_box` or
    /// `clip_to_box`, where the lines lie down the box: -1 the first ascent
    /// on its top, 1 the last descent on its bottom. Without both, the
    /// block above lies down the box in the same way. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_anchor: Option<f64>,
    /// The point of each line that goes on `center`, across, from -1000000
    /// to 1000000.
    /// At -1 the start of the line, at 1 the end of its last character's
    /// advance, 0 the middle. In a text box, where each line lies across the
    /// box: -1 its start on the left side, 1 its end on the right side.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_anchor: Option<f64>,
    /// In a `text_box`, how far the lines spread down to fill the box, from
    /// -1000000 to 1000000. At 1 the block is as high as the box. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_justify: Option<f64>,
    /// In a `text_box`, how far each line spreads across to fill the box,
    /// from -1000000 to 1000000. At 1 the line is as wide as the box. The
    /// spaces of the line take the room. Below 0 it does not spread. The
    /// last line of each paragraph does not spread. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_justify: Option<f64>,
    /// How the lines lie. Usual: `point`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_type: Option<TextLayout>,
    /// The width of the `text_box`, or the diameter of the `circle`, as a
    /// part of the width of the picture, from 0 to 1000000. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// The height of the `text_box`, as a part of the height of the
    /// picture, from 0 to 1000000. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// On, the lines of a `text_box` break at spaces to fit its width. A
    /// word wider than the box breaks between its letters. Usual: on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap_to_box: Option<bool>,
    /// On, a `text_box` draws only the characters that are fully inside it.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clip_to_box: bool,
    /// How the characters fit along the `circle`. Usual: `spacing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit_characters: Option<FitCharacters>,
    /// The points of the `path`, each `[in handle, point, out handle]`, each
    /// `[x, y]` in picture widths and picture heights from `center`, y up. A
    /// segment goes from a point by its out handle and the in handle of the
    /// next point. At most 128 points. Usual: no points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<CurvePoint>,
    /// Where the anchor of the text lies along the `path`, as a part of its
    /// length from its first point, from -1000000 to 1000000. Out of 0 to
    /// 1, the text goes on along the line of the end. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_on_path: Option<f64>,
    /// Where the text goes, `[x, y]` as fractions of the picture from its
    /// bottom left, each from -1000000 to 1000000. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// How large the laid out text is, about `center`, from -1000000 to
    /// 1000000. Below 0 the text also turns half a turn. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_size: Option<f64>,
    /// Degrees the text is turned counterclockwise about `center`. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// Degrees the text turns about the line across `center`. At 90 its
    /// top goes away from the viewer. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_rotation: Option<f64>,
    /// Degrees the text turns about the line up through `center`. At 90 its
    /// right side comes toward the viewer. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_rotation: Option<f64>,
    /// The order of the three turns of the text. Usual: `xyz`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_order: Option<RotationOrder>,
    /// How far the text goes away from the viewer, in picture widths, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center_z: Option<f64>,
    /// The viewer looks at `center` from 1 / perspective picture widths in
    /// front of it, from -1000000 to 1000000. At 0 the depth of a point does
    /// not move it. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perspective: Option<f64>,
    /// Each space between two words grows by (word spacing - 1) × its own
    /// width, from -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_spacing: Option<f64>,
    /// How each character changes about its axis: the middle of its
    /// advance, on its baseline. Usual: no change.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub character: TextTransform,
    /// How each word changes about its axis: the middle of its advance, on
    /// its baseline. A word changes after its characters. Usual: no change.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub word: TextTransform,
    /// How each line changes about its axis: the middle of its advance, on
    /// its baseline. A line changes after its words. Usual: no change.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub line: TextTransform,
    /// The order in which the shading elements draw. Usual: `priority`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_by: Option<SortBy>,
    /// The tab stops of the text, at most 8. The k-th tab character on a line
    /// aligns the text after it to the k-th stop. Usual: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<TabStop>,
    /// The shading elements that are not at their usual values, one for
    /// each `element` at most. Usual: none, and then only element 1 is on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shading: Vec<ShadingElement>,
    /// The text modifiers attached to Styled Text, evaluated in order. Usual:
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<TextModifier>,
    #[serde(skip)]
    pub comp_name: Option<String>,
    #[serde(skip)]
    pub comp_fps: Option<f64>,
    #[serde(skip)]
    pub resolved_text: Option<String>,
    #[serde(skip)]
    pub resolved_chars: Vec<ResolvedChar>,
}

/// How the text after a tab character aligns on its tab stop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TabAlignment {
    /// The text starts at the tab stop.
    #[default]
    Left,
    /// The middle of the text lies on the tab stop.
    Center,
    /// The text ends at the tab stop.
    Right,
}

/// One tab stop of a `text_plus`, for the matching tab character on each line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TabStop {
    /// Where the tab stop lies across the picture from `center`, in picture
    /// widths, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "super::is_zero")]
    pub position: f64,
    /// How the text after the tab character aligns on `position`. Usual:
    /// `left`.
    #[serde(default, skip_serializing_if = "TabAlignment::is_left")]
    pub alignment: TabAlignment,
}

/// The order in which the shading elements of a text draw, from the back to
/// the front.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    /// By the `priority` of each element. Of two elements with the same
    /// priority, the lower `element` draws over.
    #[default]
    Priority,
    /// By each character of each element: the character farthest from the
    /// viewer draws at the back. The viewer is the width of the picture ÷
    /// `perspective` in front of its middle. The distance is to the axis
    /// of the character: the middle of its advance, on its baseline. A
    /// border goes by the axis of its `border_level`. At `perspective` 0,
    /// the order is the order of depth. At the same distance, the order of
    /// `priority` stays.
    Distance,
    /// By the `offset_z` of each element: the farthest element draws at the
    /// back. Elements at the same depth draw in the order of `priority`.
    ZPosition,
}

/// How a shading element of a `text_plus` is colored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorType {
    /// One `color`.
    #[default]
    Solid,
    /// The `stops` of a gradient, from the bottom to the top of the box of
    /// its `mapping_level`.
    Gradient,
    /// The picture given by `image_source` (`tool`, `clip` or `brush`), on the
    /// box of its `mapping_level`. When `tool` has no node on its input or
    /// `clip` has no readable file, the element draws in its `color`.
    Image,
}

/// Where an `image` shading element of a `text_plus` gets its picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageSource {
    /// The picture of the node on the element's color image input.
    #[default]
    Tool,
    /// A still image or video file read from disk.
    Clip,
    /// A built-in procedural brush picture tinted by `color`.
    Brush,
}

/// What a `clip` image source shows before its first frame or past its last
/// frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipExtend {
    /// Holds the first or the last frame.
    #[default]
    Hold,
    /// Repeats the clip from its first frame.
    Loop,
    /// Plays forward and backward between its ends.
    PingPong,
    /// Shows clear black outside the clip.
    Black,
}

/// Which built-in brush picture a `brush` image source uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrushImage {
    /// A soft round spot, brightest at the middle and clear at the edge.
    #[default]
    SoftCircle,
    /// A hard round spot, solid inside and clear outside.
    Circle,
    /// A centered square.
    Square,
    /// A horizontal band across the middle.
    Horizontal,
    /// A vertical band down the middle.
    Vertical,
    /// Horizontal and vertical bands crossing at the middle.
    Cross,
    /// Alternating squares in a 4 × 4 grid.
    Checker,
    /// Repeating horizontal bands across the tile.
    Stripes,
    /// Smooth concentric rings from the middle.
    Rings,
}

/// How the picture of an `image` shading element fits the box of its
/// `mapping_level`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShadingMapping {
    /// The picture fills the box: its width goes to the width of the box,
    /// and its height to the height of the box.
    StretchToFit,
    /// The picture keeps its aspect: its height goes to the height of the
    /// box. At `text` and `full_image` it fills the box.
    #[default]
    MaintainAspect,
}

/// How an `image` shading element reads its picture between pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageSampling {
    /// The nearest pixel.
    None,
    /// A straight blend of the four nearest pixels.
    #[default]
    Pixel,
    /// The mean of the pixels under each pixel of the text.
    Area,
}

/// What an `image` shading element shows past the edges of its picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageEdges {
    /// Nothing: the element is clear there.
    Black,
    /// The picture again, side by side.
    #[default]
    Wrap,
    /// The pixels of its edge, drawn out.
    Duplicate,
}

/// The box that one gradient of a shading element spans. The box goes with
/// the characters as they move and turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MappingLevel {
    /// The picture.
    FullImage,
    /// The whole text: from the last baseline up to one em less the descent
    /// of the font above the first baseline, as wide as the widest line.
    Text,
    /// Each line: its advance with the descent of the font added at each
    /// side, from the descent to the ascent of the font.
    Line,
    /// Each word: its advance with the descent of the font added at each
    /// side, from the descent to the ascent of the font.
    Word,
    /// Each character: its advance, from the descent to the ascent of the
    /// font.
    #[default]
    Character,
}

/// The order of three turns in 3D. `xyz` turns about x first, then about y,
/// then about z.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RotationOrder {
    /// X, then y, then z.
    #[default]
    Xyz,
    /// X, then z, then y.
    Xzy,
    /// Y, then x, then z.
    Yxz,
    /// Y, then z, then x.
    Yzx,
    /// Z, then x, then y.
    Zxy,
    /// Z, then y, then x.
    Zyx,
}

/// How each character, word or line of a `text_plus` changes about its
/// axis. It is sized, then sheared, then turned. W is the width of the
/// picture. A field left out is at its usual value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextTransform {
    /// The axis moves by `[x, y]` × W, y up, each from -1000000 to 1000000.
    /// Usual: `[0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[f64; 2]>,
    /// The axis moves away from the viewer by this × W, from -1000000 to
    /// 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot_z: Option<f64>,
    /// Degrees it turns counterclockwise about the axis. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// Degrees it turns about the line across the axis. At 90 its top goes
    /// away from the viewer. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_rotation: Option<f64>,
    /// Degrees it turns about the line up through the axis. At 90 its right
    /// side comes toward the viewer. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_rotation: Option<f64>,
    /// The order of its three turns. Usual: `xyz`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_order: Option<RotationOrder>,
    /// Each point moves left by this × its height above the axis, from
    /// -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shear_x: Option<f64>,
    /// Each point moves down by this × its distance to the right of the
    /// axis, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shear_y: Option<f64>,
    /// Its width grows by this about the axis, from -1000000 to 1000000.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_x: Option<f64>,
    /// Its height grows by this about the axis, from -1000000 to 1000000.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_y: Option<f64>,
}

/// One of the eight shading elements of a `text_plus`: a fill, an outline
/// or a box that it draws its text with. S is the `size` of the text and W
/// the width of the picture. An element of a higher `priority` draws over
/// one of a lower priority; with the same priority, the lower `element`
/// draws over. A field left out is at the usual value of its element.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShadingElement {
    /// Which element, from 1 to 8.
    pub element: u8,
    /// On, the element draws. Usual: on for element 1, off for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Its name. Usual: `White Solid Fill`, `Red Outline`, `Black Shadow`
    /// and `Blue Border` for elements 1 to 4, then `Element 5` to `Element 8`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What it draws. Usual: `text_outline` for element 2, `border_fill`
    /// for element 4, else `text_fill`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<Appearance>,
    /// Its color, `[r, g, b]`, each from -1000000 to 1000000. Usual:
    /// `[1, 0, 0]` for element 2,
    /// `[0, 0, 0]` for element 3, `[0, 0, 1]` for element 4, else `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// How much of it shows, from 0 to 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// How it is colored. Usual: `solid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_type: Option<ColorType>,
    /// The colors of a `gradient`, from 2 to 64 stops. Left out, black at
    /// 0 and white at 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stops: Vec<GradientStop>,
    /// What one `gradient` or `image` spans. Usual: `character`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_level: Option<MappingLevel>,
    /// Turns a `gradient` or an `image` counterclockwise about the middle
    /// of its box, in degrees, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_angle: Option<f64>,
    /// Makes a `gradient` or an `image` larger about the middle of its box,
    /// from -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_size: Option<f64>,
    /// Makes a `gradient` longer along its own line, or an `image` higher,
    /// after `mapping_size`, from -1000000 to 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_aspect: Option<f64>,
    /// How the picture of an `image` fits its box. Usual:
    /// `maintain_aspect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading_mapping: Option<ShadingMapping>,
    /// How an `image` reads its picture. Usual: `pixel`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_sampling: Option<ImageSampling>,
    /// What an `image` shows past the edges of its picture. Usual: `wrap`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_edges: Option<ImageEdges>,
    /// Where an `image` gets its picture. Usual: `tool`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_source: Option<ImageSource>,
    /// The file path of a `clip` image source. Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_file: Option<String>,
    /// Frame offset added to the composition frame when reading a `clip` image
    /// source, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_offset: Option<i64>,
    /// What a `clip` image source shows outside its frame range. Usual: `hold`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_extend: Option<ClipExtend>,
    /// Which built-in brush picture a `brush` image source uses. Usual:
    /// `soft_circle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brush: Option<BrushImage>,
    /// The width of an outline, thickness × S × W, from 0 to 1000000. The
    /// outline is centered on the edge. Usual: 0.02.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// On, an outline keeps only its half outside the edge. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside_only: bool,
    /// How the corners of an outline are drawn. Usual: `rounded`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_style: Option<JoinStyle>,
    /// What one border goes around. Usual: `character`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_level: Option<BorderLevel>,
    /// The left and the right side of each border move out by 0.2 ×
    /// this × S × W, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extend_horizontal: Option<f64>,
    /// The top and the bottom of each border move out by 0.2 × this × S × W,
    /// from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extend_vertical: Option<f64>,
    /// The radius of the corners of a border, round × S × W, from 0 to
    /// 1000000. It goes up to half of the shorter side. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<f64>,
    /// How soft it is across, from 0 to 1000000. Each character, outline
    /// or border blurs alone, and then draws over the ones before it.
    /// Usual: 5 for element 3, else 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_x: Option<f64>,
    /// How soft it is down, from 0 to 1000000. Usual: 5 for element 3,
    /// else 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_y: Option<f64>,
    /// Makes the soft element brighter, × 1 ÷ (1 − this), from 0 to 1. The
    /// values can go above 1. It has no effect without softness. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_glow: Option<f64>,
    /// How much of the soft element shows, from 0 to 1. The sharp element
    /// fills the rest. It has no effect without softness. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_blend: Option<f64>,
    /// On, softness blurs the picture of an `image` element with its alpha.
    /// Off, the sharp picture shows under the blurred alpha. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub softness_on_fill: bool,
    /// How far it moves, `[x, y]` in units of S × W, up, each from -1000000
    /// to 1000000. It turns and sizes with the text. Usual: `[0.05, -0.05]`
    /// for element 3, else `[0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// How far it moves away from the viewer, in units of S × W, from
    /// -1000000 to 1000000. It turns and sizes with the text. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_z: Option<f64>,
    /// How each character changes about its axis, before its own
    /// `character` change. Its `pivot` and `pivot_z` are in units of S × W.
    /// A border changes about the axis of its `border_level`, a `text`
    /// border about `center`. Its `rotation_order` stays `xyz`. Usual: no
    /// change.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub transform: TextTransform,
    /// Its place in the stack, from -1000000 to 1000000. Usual: 9 less its
    /// element.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<f64>,
    /// The keyframes of its values, on frames of the composition. Left out
    /// when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
    #[serde(skip)]
    pub timeline_colors: TimelineSpace,
}

/// How a `text_plus` lays out its lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextLayout {
    /// The anchors of the text go on `center`.
    #[default]
    Point,
    /// The text lies in a box of `width` × `height` about `center`. The
    /// anchors set where the lines lie in the box: -1 the top or the left
    /// side, 1 the bottom or the right side. There the block goes from the
    /// ascent of the first line to the descent of the last line.
    TextBox,
    /// The lines run clockwise along a circle about `center`, of `width`.
    /// Each character stands upright on the circle. The text is laid out as
    /// for `point`, with its anchor at the top of the circle. The vertical
    /// anchor sets how far out the lines lie: at 1 the last baseline is on
    /// the circle.
    Circle,
    /// The lines run along `path`. The text is laid out as for `point`,
    /// with its anchor at `position_on_path`. Each character turns with the
    /// path at the middle of its advance. The vertical anchor sets how far
    /// the lines lie from the path: at 1 the last baseline is on the path.
    /// With fewer than two points, the text lies as for `point`.
    Path,
}

/// How the characters of a `text_plus` fit along its `circle`. A character
/// on the circle is narrower at its baseline than at the circle when its
/// baseline is inside the circle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FitCharacters {
    /// The advances go along the circle. The characters keep their size.
    None,
    /// The advances go along the baseline of each line. Thus the characters
    /// do not overlap at their baselines.
    #[default]
    Spacing,
    /// The advances go along the circle. Each character is narrower or
    /// wider by the radius of its baseline over the radius of the circle.
    HorizontalSize,
    /// As `horizontal_size`, but the character is also lower or higher,
    /// about its baseline.
    Size,
}

/// What a shading element of a `text_plus` draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// The shapes of the characters, filled.
    #[default]
    TextFill,
    /// A line along the edges of the characters.
    TextOutline,
    /// A filled box behind the text.
    BorderFill,
    /// A line along the edge of the box.
    BorderOutline,
}

/// How the corners of an outline are drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JoinStyle {
    /// A point.
    Sharp,
    /// An arc.
    #[default]
    Rounded,
    /// A straight cut.
    Beveled,
}

/// What one border of a `text_plus` goes around. Each box is as high as
/// its lines, from the ascent of the font to its descent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BorderLevel {
    /// The whole text: as wide as its widest line.
    Text,
    /// Each line.
    Line,
    /// Each word.
    Word,
    /// Each character that is not a space: one advance wide.
    #[default]
    Character,
}

/// What lies around the foreground of a `merge`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeEdges {
    /// Clear black.
    #[default]
    Canvas,
    /// The foreground again, in a grid.
    Wrap,
    /// The pixels of its edges, repeated.
    Duplicate,
    /// The foreground again, in a grid, each other copy mirrored.
    Mirror,
}

/// How a `merge` or the `match_move` of a `tracker` reads the moved
/// picture between its pixels. Each filter but `nearest_neighbor` weighs
/// the pixels near the point by a kernel of their distance d, in pixels of
/// the picture, across and down. The weights add up to 1. Where the picture
/// gets smaller by a factor, the kernel gets wider by that factor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterMethod {
    /// The pixel under the point, also where the picture gets smaller.
    NearestNeighbor,
    /// 1 for d under 0.5, and 0.5 at 0.5.
    Box,
    /// 1 - d, out to 1.
    #[default]
    Linear,
    /// The quadratic B-spline, out to 1.5.
    Quadratic,
    /// The cubic B-spline, out to 2. It is soft.
    Cubic,
    /// The Catmull-Rom spline, out to 2.
    CatmullRom,
    /// exp(-2 d²), out to 2.5.
    Gaussian,
    /// The Mitchell-Netravali cubic with B and C at 1/3, out to 2.
    Mitchell,
    /// sinc(d) × sinc(d / 3), out to 3.
    Lanczos,
    /// sinc(d) × the window of `window_method`, out to 4.
    Sinc,
    /// 2 J1(π d) / (π d) × the window of `window_method`, out to 3.2383.
    Bessel,
}

/// The window of a `sinc` or a `bessel` filter. t is d over the reach of
/// the filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowMethod {
    /// 0.5 + 0.5 cos(π t).
    #[default]
    Hanning,
    /// 0.54 + 0.46 cos(π t).
    Hamming,
    /// 0.42 + 0.5 cos(π t) + 0.08 cos(2π t).
    Blackman,
    /// I0(6.5 √(1 - t²)) / I0(6.5).
    Kaiser,
}

/// The math of a `merge`. F and B are the colors of the foreground and the
/// background, with their alphas multiplied in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApplyMode {
    /// F × x + B × y, with x and y from the `operator`.
    #[default]
    Normal,
    /// As `normal`, with each color of F and B, up to 1, as its alpha.
    Screen,
    /// As `normal` with `over`.
    Dissolve,
    /// The darker of the two colors.
    Darken,
    /// The two colors multiplied.
    Multiply,
    /// The background darker by the foreground.
    ColorBurn,
    /// The sum of the colors less 1.
    LinearBurn,
    /// The whole color with the lower luma.
    DarkerColor,
    /// The lighter of the two colors.
    Lighten,
    /// The background lighter by the foreground.
    ColorDodge,
    /// The sum of the colors, up to 1.
    LinearDodge,
    /// The whole color with the higher luma.
    LighterColor,
    /// Multiply or screen, by the background.
    Overlay,
    /// A soft darker or lighter, by the foreground.
    SoftLight,
    /// Multiply or screen, by the foreground.
    HardLight,
    /// Color burn or color dodge, by the foreground.
    VividLight,
    /// Linear burn or linear dodge, by the foreground.
    LinearLight,
    /// Darken or lighten, by the foreground.
    PinLight,
    /// 0 or 1, by the sum of the colors.
    HardMix,
    /// The difference of the colors.
    Difference,
    /// As `difference`, with less contrast.
    Exclusion,
    /// The hue of the foreground, with the saturation and the lightness of
    /// the background.
    Hue,
    /// The saturation of the foreground, with the hue and the lightness of
    /// the background.
    Saturation,
    /// The hue and the saturation of the foreground, with the luma of the
    /// background.
    Color,
    /// The luma of the foreground, with the hue and the saturation of the
    /// background.
    Luminosity,
    /// √(F² + B²), alpha too.
    Hypotenuse,
    /// 2 × F × B ÷ (F + B), alpha too.
    Geometric,
}

/// Which parts of the two pictures a `normal` or `screen` merge keeps, as
/// x and y of F × x + B × y. fa and ba are the alphas of the foreground and
/// the background.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeOperator {
    /// x = 1, y = 1 - fa.
    #[default]
    Over,
    /// x = ba, y = 0.
    In,
    /// x = 1 - ba, y = 0.
    HeldOut,
    /// x = ba, y = 1 - fa.
    Atop,
    /// x = 1 - ba, y = 1 - fa.
    #[serde(rename = "xor")]
    XOr,
    /// x = 1. Where fa is less than ba, y = 1 - fa ÷ ba, else 0.
    Conjoint,
    /// x = 1. Where fa + ba is less than 1, y = 1, else (1 - fa) ÷ ba.
    Disjoint,
    /// x = 0, y = fa.
    Mask,
    /// x = 0, y = 1 - fa.
    Stencil,
    /// x = 1 - ba, y = 1.
    Under,
}

/// The tools that a composition takes: `blur`, the kinds of effect, the
/// masks, `merge`, `text_plus`, `background`, and the picture coming in and
/// going out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolType {
    Blur,
    GaussianBlur,
    MosaicBlur,
    Glow,
    FilmGrain,
    Vignette,
    Sharpen,
    ColorSpaceTransform,
    Ellipse,
    Rectangle,
    Polygon,
    Bitmap,
    Tracker,
    Merge,
    TextPlus,
    Background,
    FastNoise,
    Plasma,
    Mandelbrot,
    DaySky,
    MediaIn,
    MediaOut,
}

/// A blur of the clip's own pixels. Its spread follows the width of the
/// picture, across and down. With `fast_gaussian`, the sigma is 0.000598 ×
/// the size × the width of the picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Blur {
    /// The shape of the blur. Usual: `fast_gaussian`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<BlurFilter>,
    /// How much it blurs, across and with `lock_xy` also down, from 0 to
    /// 1000000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Off, `y_size` sets the blur down. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub lock_xy: bool,
    /// Without `lock_xy`, how much it blurs down, from 0 to 1000000.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_size: Option<f64>,
    /// How many boxes a `multi_box` filter uses, from 1 to 64. Usual: 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<u32>,
    /// What lies beyond the edges of the picture. Usual: `frame`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipping: Option<BlurClipping>,
    /// Which of red, green, blue and alpha it blurs. Usual: all four.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<[bool; 4]>,
}

/// The shape of a `blur`. The spreads below are for each unit of size, as
/// parts of the width of the picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlurFilter {
    /// One flat box, 0.002831 wide.
    Box,
    /// A triangle, 0.001445 from its middle to each end: two boxes.
    Bartlett,
    /// `passes` flat boxes in a row, with the sigma of `fast_gaussian`.
    MultiBox,
    /// A Gaussian curve with a sigma of 0.000605.
    Gaussian,
    /// A Gaussian curve with a sigma of 0.000598.
    #[default]
    FastGaussian,
}

/// What a `blur` takes from beyond the edges of the picture, and where a
/// mask is made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlurClipping {
    /// Clear black, so the edges of a blurred picture fade. A mask is also
    /// made beyond the picture.
    None,
    /// The pixels of the edge, repeated. Not for a mask.
    Domain,
    /// The pixels of the edge, repeated. A mask is made in the picture only.
    #[default]
    Frame,
}

/// The channel of a picture on the effect mask input of a tool that gives
/// the mask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaskChannel {
    Red,
    Green,
    Blue,
    #[default]
    Alpha,
    /// The hue, from 0 to 1: red 0, green 1/3 and blue 2/3.
    Hue,
    /// 0.299 × red + 0.587 × green + 0.114 × blue.
    Luminance,
    /// (largest − smallest) / largest of red, green and blue.
    Saturation,
    /// 0. A picture of a composition has no coverage channel.
    Coverage,
}

/// A mask: where the tool that it is on works. A field left out is at its
/// usual value. Its numbers can have keyframes, in the `keys` of its node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mask {
    /// Off, the viewer shows no handles of the mask. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub show_view_controls: bool,
    /// How strong the mask is, from 0 to 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    /// How soft its edge is, from 0 to 1: a blur of the mask by its
    /// `filter`. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_edge: Option<f64>,
    /// How the soft edge blurs the mask. `fast_gaussian` has a sigma of
    /// 0.431 × `soft_edge` × the width of the picture, and `gaussian` 0.4276.
    /// `box`, `bartlett` and `multi_box` have 0.4135, from one, two or
    /// `passes` flat boxes. Usual: `fast_gaussian`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<BlurFilter>,
    /// How many boxes a `multi_box` soft edge uses, from 1 to 64. Usual: 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<u32>,
    /// How far its edge moves out, from -1 to 1: half of this × the width
    /// of the picture. Below 0, the edge moves in. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f64>,
    /// How its own mask joins the masks on its effect mask input. With
    /// nothing on that input, the mask is its own mask. Usual: `merge`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint_mode: Option<PaintMode>,
    /// On, the mask is the part outside its shape. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// Off, the mask is only the band within half of `border_width` × the
    /// width of the picture from its edge. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub solid: bool,
    /// Its middle, `[x, y]` as fractions of the picture from its bottom left,
    /// each from -10 to 10. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The width of an `ellipse` or a `rectangle`, as a fraction of the
    /// width of the picture, from 0 to 1000000. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// The height of an `ellipse`, as a fraction of the width of the
    /// picture. The height of a `rectangle`, as a fraction of the height of
    /// the picture. From 0 to 1000000. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Degrees an `ellipse` or a `rectangle` is turned counterclockwise
    /// about its middle, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// How large a `polygon` is, from 0 to 1000000: its points are this
    /// many times as far from its middle. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Degrees a `polygon` is turned counterclockwise about its middle,
    /// before its `x_rotation` and its `y_rotation`. From -1000000 to
    /// 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_rotation: Option<f64>,
    /// Degrees a `polygon` is tilted about its horizontal axis, after its
    /// `z_rotation`. It is seen from the front, with no perspective: its
    /// height becomes the cosine of this × its height. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_rotation: Option<f64>,
    /// Degrees a `polygon` is tilted about its vertical axis, after its
    /// `x_rotation`. It is seen from the front, with no perspective. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_rotation: Option<f64>,
    /// How round the corners of a `rectangle` are, from 0 to 1: each corner
    /// is a quarter circle with a radius of this × half of its shorter side.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<f64>,
    /// How the sharp corners of a `rectangle` are drawn where its edge moves
    /// out: `sharp` keeps a square corner, `rounded` gives an arc and
    /// `beveled` cuts the corner straight. Usual: `sharp`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_style: Option<JoinStyle>,
    /// Which parts a `polygon` whose sides cross covers. Usual: `alternate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_method: Option<FillMethod>,
    /// Where it is made: `none` or `frame`. `none` also makes it beyond the
    /// picture, so the soft edge of a part outside reaches in. `frame` makes
    /// it in the picture only, and its soft edge repeats the edge pixels.
    /// Usual: `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipping: Option<BlurClipping>,
    /// The corners of a `polygon`, in their order. Each is `[x, y]` from its
    /// middle: x as a fraction of the width of the picture, and y as a
    /// fraction of its height, up. From 3 to 128 of them. With fewer, it
    /// covers nothing. Usual: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
}

/// A mask made from one channel of the picture on its `input`. It feeds any
/// mask input or map input of a composition node. A field left out is at its
/// usual value. Its numbers can have keyframes, in the `keys` of its node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BitmapMask {
    /// How strong the mask is, from 0 to 1. Applied after `invert`. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    /// How soft its edge is, from 0 to 1: a blur of the mask by its
    /// `filter`. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_edge: Option<f64>,
    /// How the soft edge blurs the mask. Usual: `fast_gaussian`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<BlurFilter>,
    /// How many boxes a `multi_box` soft edge uses, from 1 to 64. Usual: 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<u32>,
    /// How its own mask joins the masks on its effect mask input. With
    /// nothing on that input, the mask is its own mask. Usual: `merge`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint_mode: Option<PaintMode>,
    /// On, the mask becomes `1 - m` before `level`. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// The channel of the picture on its `input` that gives the mask.
    /// Usual: `alpha`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<MaskChannel>,
    /// `[low, high]`, each from -1000000 to 1000000. The mask is
    /// `(v - low) / (high - low)`. When `low` is above `high`, the ramp
    /// reverses. Equal values give a hard step at `low`. Usual: `[0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[f64; 2]>,
    /// `[black, white]`. Black on keeps the mask at 0 at least; white on
    /// keeps it at 1 at most. Usual: both on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<[bool; 2]>,
    /// Where it is made: `none` or `frame`. Usual: `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipping: Option<BlurClipping>,
}

/// How a mask joins its own mask n with the masks i on its effect mask
/// input. n is its shape after `invert` and `level`. c is its shape before
/// `level`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaintMode {
    /// n + i × (1 − c).
    #[default]
    Merge,
    /// i + n, at most 1.
    Add,
    /// i − n, at least 0.
    Subtract,
    /// The smaller of i and n.
    Minimum,
    /// The larger of i and n.
    Maximum,
    /// (i + n) / 2.
    Average,
    /// i × n.
    Multiply,
    /// n where n is above 0, else i.
    Replace,
    /// i + n − 2 × i × n: n turns i over.
    Invert,
    /// n.
    Copy,
    /// i.
    Ignore,
}

/// Which parts a polygon whose sides cross covers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FillMethod {
    /// A part that the sides go around an even number of times is a hole.
    #[default]
    Alternate,
    /// Each part that the sides go around is covered.
    NonZeroWinding,
}

impl Merge {
    pub fn lookup(&self, size: (f64, f64)) -> Option<[f64; 6]> {
        self.lookup_sized(size, size)
    }

    pub fn lookup_sized(&self, (bw, bh): (f64, f64), (fw, fh): (f64, f64)) -> Option<[f64; 6]> {
        let s = self.scale();
        if s <= 0.0 || !s.is_finite() {
            return None;
        }
        let [cx, cy] = self.middle();
        let c = [cx * bw, (1.0 - cy) * bh];
        let m = [fw / 2.0, fh / 2.0];
        let (sin, cos) = self.turn().to_radians().sin_cos();
        let [fx, fy] =
            [self.flip_horizontal, self.flip_vertical].map(|f| if f { -1.0 } else { 1.0 });
        let (a, from, to) = match self.invert_transform {
            false => (
                [[fx * cos / s, -fx * sin / s], [fy * sin / s, fy * cos / s]],
                c,
                m,
            ),
            true => (
                [[fx * cos * s, fy * sin * s], [-fx * sin * s, fy * cos * s]],
                m,
                c,
            ),
        };
        let row = |k: usize| {
            [
                a[k][0],
                a[k][1],
                to[k] - a[k][0] * from[0] - a[k][1] * from[1],
            ]
        };
        let [x, y] = [row(0), row(1)];
        Some([x[0], x[1], x[2], y[0], y[1], y[2]])
    }

    pub fn unturned(&self, (w, h): (f64, f64)) -> [f64; 6] {
        let c = [w / 2.0, h / 2.0];
        let (sin, cos) = self.turn().to_radians().sin_cos();
        [
            cos,
            -sin,
            c[0] - cos * c[0] + sin * c[1],
            sin,
            cos,
            c[1] - sin * c[0] - cos * c[1],
        ]
    }
}
