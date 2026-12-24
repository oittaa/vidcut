use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::*;

/// The shape of an effect mask window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectMaskShape {
    /// A closed polygon of 3 to 128 vertices.
    #[default]
    Polygon,
    /// An ellipse sized by `size`.
    Ellipse,
    /// A rectangle sized by `size`.
    Rectangle,
}

impl EffectMaskShape {
    pub const ALL: [Self; 3] = [Self::Polygon, Self::Ellipse, Self::Rectangle];

    fn is_polygon(&self) -> bool {
        *self == Self::Polygon
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Polygon => "Polygon",
            Self::Ellipse => "Ellipse",
            Self::Rectangle => "Rectangle",
        }
    }
}

/// A mask window that limits where a clip effect applies, optionally following
/// a tracked motion path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EffectMask {
    /// Off, the mask stays on the effect and does nothing. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// `polygon`, `ellipse` or `rectangle`. Usual: `polygon`.
    #[serde(default, skip_serializing_if = "EffectMaskShape::is_polygon")]
    pub shape: EffectMaskShape,
    /// Center of the mask in timeline fractions from top left, Y down.
    /// Usual: `[0.5, 0.5]`.
    #[serde(default = "middle_pair", skip_serializing_if = "is_middle_pair")]
    pub center: [f64; 2],
    /// Width and height of an `ellipse` or `rectangle` mask as fractions of
    /// the timeline frame. Usual: `[0.25, 0.25]`.
    #[serde(default = "mask_size", skip_serializing_if = "is_mask_size")]
    pub size: [f64; 2],
    /// Vertices of a `polygon` mask relative to `center`, in timeline frame
    /// fractions, Y down (3 to 128 points).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
    /// Counterclockwise rotation in degrees. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub rotation: f64,
    /// Softness of the mask edge as a fraction of frame width, from 0 to 0.5.
    /// Usual: 0.02.
    #[serde(default = "mask_soft", skip_serializing_if = "is_mask_soft")]
    pub soft: f64,
    /// Apply the effect outside the mask instead of inside. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// A tracked motion path on a clip that this mask follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<PathFollow>,
}

impl EffectMask {
    pub const SIZE: [f64; 2] = [0.25, 0.25];
    pub const SOFT: f64 = 0.02;
    pub const MOST_SOFT: f64 = 0.5;
    pub const POLYGON_DEFAULT: [[f64; 2]; 4] =
        [[-0.12, -0.12], [0.12, -0.12], [0.12, 0.12], [-0.12, 0.12]];

    pub fn new(shape: EffectMaskShape) -> Self {
        Self {
            on: true,
            shape,
            center: Picture::MIDDLE,
            size: Self::SIZE,
            points: match shape {
                EffectMaskShape::Polygon => Self::POLYGON_DEFAULT.to_vec(),
                EffectMaskShape::Ellipse | EffectMaskShape::Rectangle => Vec::new(),
            },
            rotation: 0.0,
            soft: Self::SOFT,
            invert: false,
            follow: None,
        }
    }
}

/// An effect on a clip's picture. It works on the picture as its transform
/// and its crop put it in the frame, with the clear area around it, before
/// its composite mode and its opacity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Effect {
    /// Off, the effect stays on the clip and does nothing. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    #[serde(flatten)]
    pub kind: EffectKind,
    /// How much of the effect shows, from 0 (the picture as it comes in)
    /// to 1 (all of the effect). Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f64>,
    /// On, the effect also works on the picture's transparency. Off, the
    /// picture keeps its own shape, and the clear area around it counts as
    /// black. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub use_alpha: bool,
    /// On, the render cache renders the frames of the effect, in its Smart
    /// mode and in its User mode. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub render_cache: bool,
    /// A mask window that limits where the effect applies, optionally
    /// following a tracked motion path. Left out, the effect applies to the
    /// whole picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<EffectMask>,
    /// The keyframes of its values, on source frames. A value with keyframes
    /// follows them, and its plain value returns when the last one goes.
    /// Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
}

/// The keyframes of one value of an effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EffectKeys {
    pub value: EffectValue,
    /// On a point (`position`, `center`), `value` is X. A handle value moves
    /// X. Y keeps the handle frames and a value offset of 0.
    pub keys: Vec<Keyframe>,
    /// Y of each keyframe of a point, in the same order. Left out for a
    /// value of one number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub y: Vec<f64>,
}

/// A value of an effect that can have keyframes. A color or a list of
/// channels has one value for each of its numbers. A position or a center is
/// one value, a point with X and Y. `softness`, `opacity` and `saturation` are
/// values of more than one kind of effect. The six `area_` values are the
/// center, the size, the rotation and the softness of the area of an effect.
/// An effect of any kind has them while it has an area. A node of a
/// composition has the values of its tool: `size` and `y_size` of a blur,
/// and `level`, `soft_edge`, `border_width`, `center`, `width`, `height`,
/// `angle`, `corner_radius`, `size`, `z_rotation`, `x_rotation` and
/// `y_rotation` of a mask. A blur and an effect also have `blend`. A
/// `text_plus` has `size`, `tracking`, `line_spacing`, its two anchors and
/// its two justifies, `center`, `layout_size`, `angle`, `position_on_path`,
/// `width` and `height` of its text box, `word_spacing`, `x_rotation`,
/// `y_rotation`, `center_z`, `perspective`, and the pivots, the angles, the
/// shears and the sizes of its `character`, `word` and `line` transforms,
/// from `character_pivot` to `line_y_rotation`. A shading element of a `text_plus` has `opacity`, its color, `softness_x`,
/// `softness_y`, `softness_glow`, `softness_blend`, `shading_offset`, `shading_offset_z` and `priority`, `mapping_angle`,
/// `mapping_size` and `mapping_aspect` of a gradient, with `thickness` on an
/// outline, and `extend_horizontal`, `extend_vertical` and `round` on a
/// border, and the pivot, the angles, the shears and the sizes of its
/// `transform`, from `shading_pivot` to `shading_size_y`. A `background` has the four channels of each of its four
/// colors, from `top_left_red` to `bottom_right_alpha`, and `start`, `end`,
/// `offset` and `gradient` of its gradient. A `bitmap` mask has `level`,
/// `soft_edge`, `low` and `high`. A `fast_noise` has `center`, `detail`,
/// `brightness`, `contrast`, `scale`, `y_scale`, `angle`, `seethe`,
/// `seethe_rate`, `gradient` and the four channels of `color1` and `color2`. A `plasma`
/// has `scale`, `phase`, `red_phase`, `green_phase`, `blue_phase`,
/// `alpha_phase`, and `circle1_center` to `circle4_scale`. A `mandelbrot`
/// has `x_position`, `y_position`, `zoom`, `escape_limit`, `iterations`,
/// `rotation`, `gradient_curve`, and the four phases and repetitions. A
/// `day_sky` has `latitude`, `longitude`, `time`, `turbidity`, `exposure`
/// and the five values of its Advanced rows. A title has the values of its
/// shadow and its background, from `shadow_offset` to `background_opacity`.
/// `shadow_offset` and `background_center` are points. A pattern of a
/// `tracker` has `x_offset` and `y_offset`, and a `point` pattern also
/// `search_width` and `search_height`.
/// `freeze` of a Film Grain is a curve from 0 to 1. Freeze is on where the
/// curve is 0.5 or more. A Color Space Transform has `max_input`,
/// `max_output`, `adaptation`, `sat_rolloff_start`, `sat_rolloff_limit`,
/// `saturation_knee` and `saturation_max`. A Keyer has `key_width`,
/// `softness`, `despill`, `blur_radius`, `clean_black`, `clean_white`,
/// `black_clip`, `white_clip`, `in_out_ratio` and `morph_radius`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EffectValue {
    Blend,
    Strength,
    VerticalStrength,
    HorizontalRed,
    HorizontalGreen,
    HorizontalBlue,
    HorizontalAlpha,
    VerticalRed,
    VerticalGreen,
    VerticalBlue,
    VerticalAlpha,
    PixelFrequency,
    SmoothStrength,
    Aliasing,
    XOffset,
    YOffset,
    Aspect,
    Position,
    Threshold,
    AlphaThreshold,
    Spread,
    HvRatio,
    RelativeSpreadRed,
    RelativeSpreadGreen,
    RelativeSpreadBlue,
    Gain,
    Gamma,
    ColorFilterRed,
    ColorFilterGreen,
    ColorFilterBlue,
    SecondaryGain,
    SecondarySpread,
    SecondaryColorRed,
    SecondaryColorGreen,
    SecondaryColorBlue,
    AtmosphereStrength,
    AtmosphereDetail,
    AtmosphereScale,
    AtmosphereRatio,
    AtmosphereEvolution,
    AtmosphereSeethe,
    Recovery,
    Opacity,
    Freeze,
    Texture,
    GrainSize,
    GrainAspect,
    GrainStrength,
    Offset,
    Symmetry,
    Softness,
    Saturation,
    DetailLoss,
    ChannelGainRed,
    ChannelGainGreen,
    ChannelGainBlue,
    Shadows,
    Midtones,
    Highlights,
    Size,
    Rotation,
    Anamorphism,
    Center,
    Transparency,
    ColorRed,
    ColorGreen,
    ColorBlue,
    SharpenAmount,
    FineDetailSize,
    FineDetails,
    MediumDetails,
    LargeDetails,
    SharpenChroma,
    MaxInput,
    MaxOutput,
    Adaptation,
    SatRolloffStart,
    SatRolloffLimit,
    SaturationKnee,
    SaturationMax,
    KeyWidth,
    Despill,
    BlurRadius,
    CleanBlack,
    CleanWhite,
    BlackClip,
    WhiteClip,
    InOutRatio,
    MorphRadius,
    YSize,
    Level,
    SoftEdge,
    BorderWidth,
    Width,
    Height,
    Angle,
    CornerRadius,
    ZRotation,
    XRotation,
    YRotation,
    SubtractiveAdditive,
    AlphaGain,
    BurnIn,
    ForegroundZOffset,
    BackgroundSubtractiveAdditive,
    ReferenceWidth,
    ReferenceHeight,
    Tracking,
    LineSpacing,
    LayoutSize,
    PositionOnPath,
    CharacterPivot,
    CharacterAngle,
    CharacterShearX,
    CharacterShearY,
    CharacterSizeX,
    CharacterSizeY,
    WordSpacing,
    WordPivot,
    WordAngle,
    WordShearX,
    WordShearY,
    WordSizeX,
    WordSizeY,
    LinePivot,
    LineAngle,
    LineShearX,
    LineShearY,
    LineSizeX,
    LineSizeY,
    CenterZ,
    Perspective,
    CharacterPivotZ,
    CharacterXRotation,
    CharacterYRotation,
    WordPivotZ,
    WordXRotation,
    WordYRotation,
    LinePivotZ,
    LineXRotation,
    LineYRotation,
    VerticalAnchor,
    HorizontalAnchor,
    VerticalJustify,
    HorizontalJustify,
    Thickness,
    ExtendHorizontal,
    ExtendVertical,
    Round,
    SoftnessX,
    SoftnessY,
    SoftnessGlow,
    SoftnessBlend,
    ShadingOffset,
    ShadingOffsetZ,
    ShadingPivot,
    ShadingPivotZ,
    ShadingAngle,
    ShadingXRotation,
    ShadingYRotation,
    ShadingShearX,
    ShadingShearY,
    ShadingSizeX,
    ShadingSizeY,
    MappingAngle,
    MappingSize,
    MappingAspect,
    Priority,
    TopLeftRed,
    TopLeftGreen,
    TopLeftBlue,
    TopLeftAlpha,
    TopRightRed,
    TopRightGreen,
    TopRightBlue,
    TopRightAlpha,
    BottomLeftRed,
    BottomLeftGreen,
    BottomLeftBlue,
    BottomLeftAlpha,
    BottomRightRed,
    BottomRightGreen,
    BottomRightBlue,
    BottomRightAlpha,
    Start,
    End,
    Detail,
    Brightness,
    Contrast,
    Scale,
    YScale,
    Seethe,
    SeetheRate,
    Color1Red,
    Color1Green,
    Color1Blue,
    Color1Alpha,
    Color2Red,
    Color2Green,
    Color2Blue,
    Color2Alpha,
    Phase,
    RedPhase,
    GreenPhase,
    BluePhase,
    AlphaPhase,
    Circle1Center,
    Circle1Scale,
    Circle2Center,
    Circle2Scale,
    Circle3Center,
    Circle3Scale,
    Circle4Center,
    Circle4Scale,
    XPosition,
    YPosition,
    Zoom,
    EscapeLimit,
    Iterations,
    GradientCurve,
    RedRepetitions,
    GreenRepetitions,
    BlueRepetitions,
    AlphaRepetitions,
    Latitude,
    Longitude,
    Time,
    Turbidity,
    Exposure,
    HorizonBrightness,
    HorizonLuminance,
    CircumsolarIntensity,
    CircumsolarWidth,
    BackscatteredLight,
    ShadowOffset,
    ShadowBlur,
    ShadowOpacity,
    BackgroundOutlineWidth,
    BackgroundWidth,
    BackgroundHeight,
    BackgroundCornerRadius,
    BackgroundCenter,
    BackgroundOpacity,
    TextSize,
    TextTracking,
    TextLineSpacing,
    TextOutlineSize,
    SearchWidth,
    SearchHeight,
    Low,
    High,
    Gradient,
    Randomness,
    CharacterOffset,
    CharacterOffsetZ,
}

/// What an effect does, with its own values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EffectKind {
    /// A Gaussian blur across and down the frame.
    GaussianBlur(GaussianBlur),
    /// The picture as cells of one color each.
    MosaicBlur(MosaicBlur),
    /// A soft light around the bright parts of the picture.
    Glow(Box<Glow>),
    /// Noise with the look of film over the picture.
    FilmGrain(Box<FilmGrain>),
    /// A soft shape with the picture inside it and a color around it.
    Vignette(Vignette),
    /// Makes the detail of the picture stronger.
    Sharpen(Sharpen),
    /// Takes the picture from one color space and gamma to another.
    ColorSpaceTransform(ColorSpaceTransform),
    /// Makes a green or blue screen clear.
    Keyer(Box<Keyer>),
}

/// The effects there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectType {
    GaussianBlur,
    MosaicBlur,
    Glow,
    FilmGrain,
    Vignette,
    Sharpen,
    ColorSpaceTransform,
    Keyer,
}

/// A Gaussian blur. Its spread (the sigma of its curve) is 0.075 × the
/// strength² × √(width × height) of the picture on the frame, after its fit
/// and its zoom, times the zoom of the compound clips around it. A channel
/// value multiplies it for that channel and that way. It works on the code
/// values, across and down the frame.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GaussianBlur {
    /// How strong the blur is, from 0 (none) to 1; with `split`, across.
    /// Usual: 0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// Across and down at strengths of their own: `strength` across and
    /// `vertical_strength` down. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub split: bool,
    /// With `split`, how strong the blur is down, from 0 to 1. Usual: 0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_strength: Option<f64>,
    /// The blur across on red, green, blue and alpha, each a multiple of
    /// its spread from 0 (none) to 2. Usual: `[1, 1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_channels: Option<[f64; 4]>,
    /// The blur down on red, green, blue and alpha, each a multiple of its
    /// spread from 0 (none) to 2. Usual: `[1, 1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_channels: Option<[f64; 4]>,
    /// What the blur takes from beyond the frame's edges. Usual: `reflect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
}

/// A mosaic: the frame in cells, each of one color. A cell is 2 × √(the
/// picture's width × its height) / `pixel_frequency` high, and `aspect` times
/// that wide. The picture's size is its size on the frame: its fit, times the
/// zoom of the picture and of the compound clips around it. A cell's color is
/// the mean of a box around its middle, `aliasing` cells across and down,
/// which repeats the frame's edge pixels beyond the frame. It works on the
/// code values, after the transform and the crop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MosaicBlur {
    /// How many cells there are: from 0.1 (few, large) to 4000. Usual: 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_frequency: Option<f64>,
    /// From 0 to 1. It does not change the picture. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth_strength: Option<f64>,
    /// The shape of the cells. Usual: `square`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_shape: Option<CellShape>,
    /// The size of the box that makes a cell's color, in cells, from 0 (the
    /// one pixel at its middle) to 2. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliasing: Option<f64>,
    /// Moves the cells to the right by this many half cells, from -1 to 1.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_offset: Option<f64>,
    /// Moves the cells up by this many half cells, from -1 to 1. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_offset: Option<f64>,
    /// A cell's width over its height, from 0.001 to 1000. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
    /// The point the cells line up on, `[x, y]` as fractions of the picture
    /// on the frame from its bottom left, each from -1000000 to 1000000.
    /// Usual: `[0.5, 0.5]`, the picture's middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// It does not change the picture: the box always repeats the edge
    /// pixels. Usual: `reflect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
    /// Works at twice the size and then takes the mean of each 2 × 2, for
    /// clean lines between the cells. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub antialias: bool,
    /// On, a cell also takes the mean of the alpha. Off, the picture keeps
    /// its own alpha and the cells keep their colors, so a clear part adds
    /// its cell's color to the tracks below. Usual: on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur_alpha: Option<bool>,
    /// With `blur_alpha` on, only a cell with no clear part in its box stays,
    /// with an alpha of 1. Elsewhere the alpha is 0, and the picture's own
    /// colors add to the tracks below. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_cells: bool,
}

/// A vignette: a soft shape, with the picture inside it and `color` around
/// it. The shape's radius is 0.7 × (`size` + 0.01) × the picture's height. Its
/// softness is three box blurs, on cells 2 pixels apart. The picture's size is
/// its fit in the frame, before its zoom and its position. They do not move
/// the shape. It works on the code values, after the transform and the crop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vignette {
    /// `basic` is an oval in the middle, with `color` in the `normal` mode.
    /// It uses only `size`, `softness`, `anamorphism` and `color`. `advanced`
    /// uses all the values. Usual: `basic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operating_mode: Option<VignetteMode>,
    /// The shape, in `advanced`. Usual: `oval`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_shape: Option<VignetteShape>,
    /// How large the shape is, from 0.01 to 2. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Turns the shape counter-clockwise, in `advanced`, in degrees from
    /// -360 to 360. It comes before `anamorphism`. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// How much wider than high the shape is, from 0.2 to 5. Usual: 1.78.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anamorphism: Option<f64>,
    /// The middle of the shape, in `advanced`, `[x, y]` as fractions of the
    /// picture from its bottom left, each from 0 to 1. Usual: `[0.5, 0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// How soft the edge of the shape is, from 0 to 1. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness: Option<f64>,
    /// How much of the picture shows through the color, in `advanced`, from
    /// 0 (none) to 1 (all). Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transparency: Option<f64>,
    /// The color around the shape, `[r, g, b]` in code values. Usual: black,
    /// `[0, 0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// How the color mixes with the picture, in `advanced`. The formulas are
    /// those of a clip's composite mode, with these differences: `divide`
    /// takes a color below 0 as 0, and `hue` with black or white takes the
    /// hue of red and with another gray one fixed hue. Usual: `multiply`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composite_type: Option<BlendMode>,
}

/// A sharpen: it makes three bands of detail stronger, from fine to large. A
/// band is the difference between two smoothings that keep strong edges. It
/// works on the code values, after the transform and the crop, in pixels of
/// the frame. No value grows with the frame's size. The alpha does not change,
/// and nothing stops the colors at 0 or 1 before the output.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sharpen {
    /// How strong the detail of the brightness is, from 1 (no change) to 5.
    /// Usual: 1.8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen_amount: Option<f64>,
    /// How large each band's detail is, from 0.01 to 0.1. Usual: 0.05.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine_detail_size: Option<f64>,
    /// Multiplies the strength of the fine band, from 1 to 5. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine_details: Option<f64>,
    /// Multiplies the strength of the medium band, from 1 to 5. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium_details: Option<f64>,
    /// Multiplies the strength of the large band, from 1 to 5. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large_details: Option<f64>,
    /// How strong the detail of the colors is, from 1 to 5. Above 1 it
    /// multiplies the three Details values, and `sharpen_amount` does not
    /// change it. At 1 the colors keep their detail. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen_chroma: Option<f64>,
}

/// A color space transform. It decodes `input_gamma` to linear light,
/// changes the primaries of `input_color_space` to those of
/// `output_color_space` through CIE XYZ, and encodes `output_gamma`. The
/// inverse OOTF works after the decode, the gamut mapping and the forward
/// OOTF before the encode. Nikon N-Log, Apple Log, the ACEScct decode and the
/// PQ curves stop the colors. The alpha does not change. It works on the code values, after the transform and the
/// crop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColorSpaceTransform {
    /// The primaries of the picture that comes in. Usual: `use_timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_color_space: Option<TransformSpace>,
    /// The curve of the picture that comes in. Usual: `use_timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_gamma: Option<TransformGamma>,
    /// The primaries of the picture that goes out. Usual: `use_timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_color_space: Option<TransformSpace>,
    /// The curve of the picture that goes out. Usual: `use_timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_gamma: Option<TransformGamma>,
    /// How the light of the input fits into the range of the output.
    /// Usual: `davinci`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone_mapping: Option<TransformToneMapping>,
    /// With `luminance_mapping`, `davinci` or `saturation_preserving`,
    /// `max_input` sets the input peak luminance. Usual: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_max_input: Option<bool>,
    /// The input peak luminance in nits, from 48 to 10000, with
    /// `custom_max_input`. Usual: 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input: Option<f64>,
    /// With `clip`, `luminance_mapping`, `davinci` or `saturation_preserving`,
    /// `max_output` sets the output peak luminance. Usual: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_max_output: Option<bool>,
    /// The top of the output in nits, from 48 to 10000, with
    /// `custom_max_output`. Usual: 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<f64>,
    /// The mid-tone anchor in nits, from 0.01 to 500, with
    /// `luminance_mapping`, `davinci` or `saturation_preserving`. Usual: 9.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptation: Option<f64>,
    /// The luminance in nits where `saturation_preserving` begins to lower
    /// saturation, from 1 to 500. Usual: 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sat_rolloff_start: Option<f64>,
    /// The luminance in nits where `saturation_preserving` reaches neutral
    /// gray, from 500 to 20000. Usual: 10000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sat_rolloff_limit: Option<f64>,
    /// What happens to colors outside the output gamut. Usual: `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamut_mapping: Option<TransformGamutMapping>,
    /// The saturation level where `saturation_compression` begins to compress,
    /// from 0.5 to 1.2. Usual: 0.9.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation_knee: Option<f64>,
    /// The top compressed saturation of `saturation_compression`, from 0.5 to
    /// 1.2. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation_max: Option<f64>,
    /// Applies the OOTF of `output_gamma` before the encode: scene light to
    /// display light. Usual: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward_ootf: Option<bool>,
    /// Applies the inverse OOTF of `input_gamma` after the decode: display
    /// light to scene light. Usual: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverse_ootf: Option<bool>,
    /// Changes the white of `input_color_space` to that of
    /// `output_color_space` with a linear CAT02. Off, the primaries change
    /// and the whites do not. Usual: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub white_point_adaptation: Option<bool>,
    /// 1.0 in the linear light of the ST2084 and HLG gammas is 203 nits.
    /// Off, it is 100 nits. Usual: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diffuse_white_203: Option<bool>,
    /// On, the OOTF of an ST2084 or HLG gamma is the PQ OOTF. Off, an HLG
    /// gamma takes the HLG OOTF, with 1.0 of the scene light at 1200 nits.
    /// Usual: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr_standard_conversion: Option<bool>,
}

/// How a color space transform fits the light of the input into the range
/// of the output, in the order of the menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransformToneMapping {
    /// The light stays as it is.
    None,
    /// The light stops at the low end and the top of the output gamma.
    Clip,
    /// A fixed highlight rolloff curve from scene light to display light, or
    /// its reverse from display to HDR.
    Simple,
    /// A smooth luminance curve anchored at `adaptation` on both input and
    /// output.
    LuminanceMapping,
    /// A smooth highlight curve anchored at `adaptation` with a shifted
    /// mid-tone output.
    #[default]
    #[serde(rename = "davinci")]
    DaVinci,
    /// Scales each pixel by the luminance curve and lowers saturation above
    /// `sat_rolloff_start` toward `sat_rolloff_limit`.
    SaturationPreserving,
}

impl TransformToneMapping {
    pub const ALL: [TransformToneMapping; 6] = [
        Self::None,
        Self::Clip,
        Self::Simple,
        Self::LuminanceMapping,
        Self::DaVinci,
        Self::SaturationPreserving,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Clip => "Clip",
            Self::Simple => "Simple",
            Self::LuminanceMapping => "Luminance Mapping",
            Self::DaVinci => "DaVinci",
            Self::SaturationPreserving => "Saturation Preserving",
        }
    }
}

/// What a color space transform does to colors outside the output gamut, in
/// the order of the menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransformGamutMapping {
    /// They stay as they are.
    #[default]
    None,
    /// Compresses out-of-gamut saturation above `saturation_knee` toward
    /// `saturation_max` while keeping luminance.
    SaturationCompression,
    /// Each value below 0 in the output linear light becomes 0.
    Clip,
}

impl TransformGamutMapping {
    pub const ALL: [TransformGamutMapping; 3] =
        [Self::None, Self::SaturationCompression, Self::Clip];

    pub fn title(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::SaturationCompression => "Saturation Compression",
            Self::Clip => "Clip",
        }
    }
}

/// The primaries of a color space transform, in the order of the menu. Each
/// has a D65 white, unless its doc names another white.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransformSpace {
    /// The color space of the timeline: `rec709` in an SDR timeline,
    /// `rec2100` in an HDR timeline and `davinci_wide_gamut` in a
    /// DaVinci Wide Gamut timeline.
    #[default]
    UseTimeline,
    /// ACES AP0, of ACES2065-1, with the ACES white.
    AcesAp0,
    /// ACES AP1, of ACEScg and ACEScct, with the ACES white.
    AcesAp1,
    /// Adobe RGB (1998).
    AdobeRgb,
    /// ARRI Wide Gamut 3, of ALEXA cameras with LogC3.
    ArriWideGamut3,
    /// ARRI Wide Gamut 4, of ALEXA 35 cameras with LogC4.
    ArriWideGamut4,
    /// Blackmagic Wide Gamut (Generation 5), with a D65 white.
    BlackmagicWideGamut,
    /// Canon Cinema Gamut.
    CanonCinemaGamut,
    /// DaVinci Wide Gamut.
    #[serde(rename = "davinci_wide_gamut")]
    DaVinciWideGamut,
    /// DCDM: the axes of CIE XYZ. Use White Point Adaptation changes the
    /// white to the DCI white: x 0.314, y 0.351.
    Dcdm,
    /// DJI D-Gamut.
    DjiDGamut,
    /// Fujifilm F-Gamut C.
    FujifilmFGamutC,
    /// Panasonic V-Gamut.
    PanasonicVGamut,
    /// P3 with a D60 white: x 0.32169, y 0.3378.
    P3D60,
    /// P3 with a D65 white.
    P3D65,
    /// P3 with the DCI white: x 0.314, y 0.351.
    P3Dci,
    /// ITU-R BT.709, as HD video is.
    Rec709,
    /// ITU-R BT.2020. Fujifilm F-Gamut and Nikon N-Gamut are the same.
    Rec2020,
    /// ITU-R BT.2100: the primaries of BT.2020.
    Rec2100,
    /// REDWideGamutRGB.
    RedWideGamutRgb,
    /// SMPTE-C, of SMPTE RP 145.
    SmpteC,
    /// Sony S-Gamut: the primaries of S-Gamut3.
    SonySGamut,
    /// Sony S-Gamut3.
    SonySGamut3,
    /// Sony S-Gamut3.Cine.
    SonySGamut3Cine,
    /// sRGB: the primaries of BT.709.
    Srgb,
    /// CIE XYZ, with the white E.
    XyzCie,
}

impl TransformSpace {
    pub const ALL: [TransformSpace; 26] = [
        Self::UseTimeline,
        Self::AcesAp0,
        Self::AcesAp1,
        Self::AdobeRgb,
        Self::ArriWideGamut3,
        Self::ArriWideGamut4,
        Self::BlackmagicWideGamut,
        Self::CanonCinemaGamut,
        Self::DaVinciWideGamut,
        Self::Dcdm,
        Self::DjiDGamut,
        Self::FujifilmFGamutC,
        Self::PanasonicVGamut,
        Self::P3D60,
        Self::P3D65,
        Self::P3Dci,
        Self::Rec709,
        Self::Rec2020,
        Self::Rec2100,
        Self::RedWideGamutRgb,
        Self::SmpteC,
        Self::SonySGamut,
        Self::SonySGamut3,
        Self::SonySGamut3Cine,
        Self::Srgb,
        Self::XyzCie,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::UseTimeline => "Use Timeline",
            Self::AcesAp0 => "ACES (AP0)",
            Self::AcesAp1 => "ACES (AP1)",
            Self::AdobeRgb => "Adobe RGB",
            Self::ArriWideGamut3 => "ARRI Wide Gamut 3",
            Self::ArriWideGamut4 => "ARRI Wide Gamut 4",
            Self::BlackmagicWideGamut => "Blackmagic Design Wide Gamut Gen 4 / 5",
            Self::CanonCinemaGamut => "Canon Cinema Gamut",
            Self::DaVinciWideGamut => "DaVinci Wide Gamut",
            Self::Dcdm => "DCDM",
            Self::DjiDGamut => "DJI D-Gamut",
            Self::FujifilmFGamutC => "Fujifilm F-Gamut C",
            Self::PanasonicVGamut => "Panasonic V-Gamut",
            Self::P3D60 => "P3-D60",
            Self::P3D65 => "P3-D65",
            Self::P3Dci => "P3-DCI",
            Self::Rec709 => "Rec.709",
            Self::Rec2020 => "Rec.2020",
            Self::Rec2100 => "Rec.2100",
            Self::RedWideGamutRgb => "REDWideGamutRGB",
            Self::SmpteC => "SMPTE-C",
            Self::SonySGamut => "Sony S-Gamut",
            Self::SonySGamut3 => "Sony S-Gamut3",
            Self::SonySGamut3Cine => "Sony S-Gamut3.Cine",
            Self::Srgb => "sRGB",
            Self::XyzCie => "XYZ (CIE)",
        }
    }
}

/// The curve of a color space transform, from linear light to code values,
/// in the order of the menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransformGamma {
    /// The curve of the timeline: `gamma24` in an SDR timeline,
    /// `rec2100_st2084` in a PQ timeline, `rec2100_hlg` in an HLG
    /// timeline and `davinci_intermediate` in a DaVinci Wide Gamut timeline.
    #[default]
    UseTimeline,
    /// ACEScct, of Academy S-2016-001.
    Acescct,
    /// A pure power of 256 / 563, as Adobe RGB (1998) is. It mirrors
    /// below 0.
    AdobeRgb,
    /// Apple Log.
    AppleLog,
    /// The hybrid log-gamma of ARIB STD-B67, as `rec2100_hlg`.
    AribStdB67Hlg,
    /// ARRI LogC3, at EI 800.
    ArriLogC3,
    /// ARRI LogC4.
    ArriLogC4,
    /// Blackmagic Film Generation 5.
    BlackmagicFilmGen5,
    /// Canon Log.
    CanonLog,
    /// Canon Log 2.
    CanonLog2,
    /// Canon Log 3.
    CanonLog3,
    /// Kodak Cineon film log (95 / 685 / 300). Clamps below -0.005651 to 0.
    CineonFilmLog,
    /// DaVinci Intermediate.
    #[serde(rename = "davinci_intermediate")]
    DaVinciIntermediate,
    /// DCI: a power of 2.6 of the light × 48 / 52.37, as DCDM X'Y'Z'.
    Dci,
    /// DJI D-Log.
    DjiDLog,
    /// Fujifilm F-Log.
    FujifilmFLog,
    /// Fujifilm F-Log2.
    FujifilmFLog2,
    /// A pure power of 1 / 2.2. It mirrors below 0.
    Gamma22,
    /// A pure power of 1 / 2.4, as the BT.1886 display is. It mirrors below
    /// 0.
    Gamma24,
    /// A pure power of 1 / 2.5. It mirrors below 0.
    Gamma25,
    /// A pure power of 1 / 2.6. It mirrors below 0.
    Gamma26,
    /// Leica L-Log.
    LeicaLLog,
    /// Linear light: no curve.
    Linear,
    /// Nikon N-Log.
    NikonNLog,
    /// Panasonic V-Log.
    PanasonicVLog,
    /// The camera curve of ITU-R BT.709. Below its cut it is a line, also
    /// below 0.
    Rec709,
    /// A pure power of 1 / 1.961. It mirrors below 0.
    Rec709A,
    /// The hybrid log-gamma of ITU-R BT.2100, for a 1000-nit display. 1.0 in
    /// linear light is 203 nits. The system gamma of 1.2 works on the BT.2020
    /// luminance, not on each value.
    Rec2100Hlg,
    /// As `rec2100_hlg`.
    Rec2100HlgScene,
    /// The PQ curve of SMPTE ST 2084. 1.0 in linear light is 203 nits. The
    /// code values stop at 0 and 1.
    Rec2100St2084,
    /// As `rec2100_st2084`.
    Rec2100St2084Scene,
    /// RED Log3G10.
    RedLog3G10,
    /// REDlogFilm: Kodak Cineon film log (95 / 685 / 300).
    RedLogFilm,
    /// Sony S-Log.
    SonySLog,
    /// Sony S-Log2.
    SonySLog2,
    /// Sony S-Log3.
    SonySLog3,
    /// The sRGB curve of IEC 61966-2-1. Below its cut it is a line, also below
    /// 0.
    Srgb,
    /// Photographic stops centered on 18% gray at 0.5 and 100 at 1.0.
    #[serde(rename = "stops_18_gray")]
    Stops18Gray,
    /// As `rec2100_st2084`.
    St2084,
    /// As `st2084`, but the encode stops the light at 300 nits.
    St2084Nit300,
    /// As `st2084`, but the encode stops the light at 500 nits.
    St2084Nit500,
    /// As `st2084`, but the encode stops the light at 800 nits.
    St2084Nit800,
    /// As `st2084`, but the encode stops the light at 1000 nits.
    St2084Nit1000,
    /// As `st2084`, but the encode stops the light at 2000 nits.
    St2084Nit2000,
    /// As `st2084`, but the encode stops the light at 3000 nits.
    St2084Nit3000,
    /// As `st2084`, but the encode stops the light at 4000 nits.
    St2084Nit4000,
}

impl TransformGamma {
    pub const ALL: [TransformGamma; 46] = [
        Self::UseTimeline,
        Self::Acescct,
        Self::AdobeRgb,
        Self::AppleLog,
        Self::AribStdB67Hlg,
        Self::ArriLogC3,
        Self::ArriLogC4,
        Self::BlackmagicFilmGen5,
        Self::CanonLog,
        Self::CanonLog2,
        Self::CanonLog3,
        Self::CineonFilmLog,
        Self::DaVinciIntermediate,
        Self::Dci,
        Self::DjiDLog,
        Self::FujifilmFLog,
        Self::FujifilmFLog2,
        Self::Gamma22,
        Self::Gamma24,
        Self::Gamma25,
        Self::Gamma26,
        Self::LeicaLLog,
        Self::Linear,
        Self::NikonNLog,
        Self::PanasonicVLog,
        Self::Rec709,
        Self::Rec709A,
        Self::Rec2100Hlg,
        Self::Rec2100HlgScene,
        Self::Rec2100St2084,
        Self::Rec2100St2084Scene,
        Self::RedLog3G10,
        Self::RedLogFilm,
        Self::SonySLog,
        Self::SonySLog2,
        Self::SonySLog3,
        Self::Srgb,
        Self::Stops18Gray,
        Self::St2084,
        Self::St2084Nit300,
        Self::St2084Nit500,
        Self::St2084Nit800,
        Self::St2084Nit1000,
        Self::St2084Nit2000,
        Self::St2084Nit3000,
        Self::St2084Nit4000,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::UseTimeline => "Use Timeline",
            Self::Acescct => "ACEScct",
            Self::AdobeRgb => "Adobe RGB",
            Self::AppleLog => "Apple Log",
            Self::AribStdB67Hlg => "ARIB STD-B67 HLG",
            Self::ArriLogC3 => "ARRI LogC3",
            Self::ArriLogC4 => "ARRI LogC4",
            Self::BlackmagicFilmGen5 => "Blackmagic Design Film Gen 5",
            Self::CanonLog => "Canon Log",
            Self::CanonLog2 => "Canon Log 2",
            Self::CanonLog3 => "Canon Log 3",
            Self::CineonFilmLog => "Cineon Film Log",
            Self::DaVinciIntermediate => "DaVinci Intermediate",
            Self::Dci => "DCI",
            Self::DjiDLog => "DJI D-Log",
            Self::FujifilmFLog => "Fujifilm F-Log",
            Self::FujifilmFLog2 => "Fujifilm F-Log2",
            Self::Gamma22 => "Gamma 2.2",
            Self::Gamma24 => "Gamma 2.4",
            Self::Gamma25 => "Gamma 2.5",
            Self::Gamma26 => "Gamma 2.6",
            Self::LeicaLLog => "Leica L-Log",
            Self::Linear => "Linear",
            Self::NikonNLog => "Nikon N-Log",
            Self::PanasonicVLog => "Panasonic V-Log",
            Self::Rec709 => "Rec.709",
            Self::Rec709A => "Rec.709-A",
            Self::Rec2100Hlg => "Rec.2100 HLG",
            Self::Rec2100HlgScene => "Rec.2100 HLG (Scene)",
            Self::Rec2100St2084 => "Rec.2100 ST2084",
            Self::Rec2100St2084Scene => "Rec.2100 ST2084 (Scene)",
            Self::RedLog3G10 => "RED Log3G10",
            Self::RedLogFilm => "REDlogFilm",
            Self::SonySLog => "Sony S-Log",
            Self::SonySLog2 => "Sony S-Log2",
            Self::SonySLog3 => "Sony S-Log3",
            Self::Srgb => "sRGB",
            Self::Stops18Gray => "Stops (18% Gray)",
            Self::St2084 => "ST2084",
            Self::St2084Nit300 => "ST2084 300 nit",
            Self::St2084Nit500 => "ST2084 500 nit",
            Self::St2084Nit800 => "ST2084 800 nit",
            Self::St2084Nit1000 => "ST2084 1000 nit",
            Self::St2084Nit2000 => "ST2084 2000 nit",
            Self::St2084Nit3000 => "ST2084 3000 nit",
            Self::St2084Nit4000 => "ST2084 4000 nit",
        }
    }
}

/// Which values of a vignette work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VignetteMode {
    /// Only its size, softness, anamorphism and color.
    #[default]
    Basic,
    /// All of them.
    Advanced,
}

impl VignetteMode {
    pub const ALL: [VignetteMode; 2] = [VignetteMode::Basic, VignetteMode::Advanced];
}

/// The shape of a vignette.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VignetteShape {
    /// An oval.
    #[default]
    Oval,
    /// A triangle with a flat top and its point down.
    Triangle,
    /// A square on its corner.
    Diamond,
    /// A rectangle.
    Rectangle,
    /// A hexagon, flat at the top and the bottom.
    Hexagon,
    /// An octagon.
    Octagon,
}

impl VignetteShape {
    pub const ALL: [VignetteShape; 6] = [
        VignetteShape::Oval,
        VignetteShape::Triangle,
        VignetteShape::Diamond,
        VignetteShape::Rectangle,
        VignetteShape::Hexagon,
        VignetteShape::Octagon,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as u32
    }
}

/// The shape of a mosaic's cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CellShape {
    /// Rows and columns of rectangles. An edge of a cell is on the point the
    /// cells line up on.
    #[default]
    Square,
    /// Hexagons, flat at the top and the bottom. One has its middle on the
    /// point the cells line up on.
    Hexagon,
    /// Triangles in rows, pointing up and down in turn.
    Triangle,
}

impl CellShape {
    pub const ALL: [CellShape; 3] = [CellShape::Square, CellShape::Hexagon, CellShape::Triangle];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as u32
    }
}

/// What a blur takes from beyond the frame's edges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Border {
    /// Nothing: black and clear.
    Black,
    /// The pixels of the edge, repeated.
    Replicate,
    /// The picture, mirrored about the pixels of the edge.
    #[default]
    Reflect,
    /// The picture from the other side.
    WrapAround,
}

impl Border {
    pub const ALL: [Border; 4] = [
        Border::Black,
        Border::Replicate,
        Border::Reflect,
        Border::WrapAround,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|b| *b == self).unwrap_or(2) as u32
    }
}

/// A glow: the bright parts of the picture, blurred and put over it. The
/// blur's sigma is 0.146667 × `spread` × √(the picture's width × its height,
/// on the frame). It works on the code values, after the transform and the
/// crop, in the frame's pixels.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Glow {
    /// What the effect gives. Usual: `glowing_image`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<GlowOutput>,
    /// How the picture's alpha acts. Usual: `masks_sources`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_alpha: Option<GlowAlpha>,
    /// The code value where a channel starts to shine, from 0 to 1. Usual:
    /// 0.75.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    /// With `input_alpha` `is_source`, the alpha where the picture starts to
    /// shine, from 0 to 1. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_threshold: Option<f64>,
    /// How wide the glow is, from 0 to 10. The Inspector goes to 3. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<f64>,
    /// Multiplies the spread across by 1 + this and down by 1 − this, from
    /// -1 to 1. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hv_ratio: Option<f64>,
    /// The spread on red, green and blue, each a multiple from 0 to 2. Usual:
    /// `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_spread: Option<[f64; 3]>,
    /// How bright the glow is, from 0 to 10. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain: Option<f64>,
    /// The gamma of the glow, from 0.1 to 10. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamma: Option<f64>,
    /// The colorfulness of the glow, from 0 to 10. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    /// Multiplies the glow's red, green and blue, each from 0 to 1000000.
    /// Usual: `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_filter: Option<[f64; 3]>,
    /// Adds a second glow with its own gain, spread and color. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secondary: bool,
    /// How bright the second glow is, from 0 to 10. Usual: 0.75.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_gain: Option<f64>,
    /// How wide the second glow is, from 0 to 3. Its sigma is 3 times that of
    /// a `spread` of the same value, and `spread` does not change it. Usual:
    /// 0.25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_spread: Option<f64>,
    /// Multiplies the second glow's red, green and blue, each from 0 to
    /// 1000000. Usual: `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_color: Option<[f64; 3]>,
    /// Breaks up the glow with soft noise. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub atmosphere: bool,
    /// How much the noise changes the glow, from -5 to 5. Usual: 0.25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_strength: Option<f64>,
    /// How much fine noise there is, from 0 to 1. Usual: 0.55.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_detail: Option<f64>,
    /// The size of the noise, from 0.01 to 100. Usual: 0.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_scale: Option<f64>,
    /// Multiplies the noise's size across by 1 + this and down by 1 − this,
    /// from -0.99 to 0.99. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_ratio: Option<f64>,
    /// Another pattern of the noise, from 0 to 1000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_evolution: Option<f64>,
    /// How fast the noise changes from frame to frame, from 0 to 10. Usual:
    /// 0.3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_seethe: Option<f64>,
    /// It does not change the picture. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub atmosphere_tracked: bool,
    /// What the blur takes from beyond the frame. Usual: `reflect_in_camera`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<GlowFraming>,
    /// How the glow goes over the picture. Usual: `add`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composite_type: Option<BlendMode>,
    /// How much of the composite shows, from 0 to 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Works on the picture's negative, and gives the negative of the result.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// Takes the glow away where the picture shines, from 0 to 5. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<f64>,
}

/// What a glow gives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GlowOutput {
    /// The parts of the picture that shine, not blurred.
    ShinyRegions,
    /// The glow alone.
    GlowAlone,
    /// The glow over the picture.
    #[default]
    GlowingImage,
}

impl GlowOutput {
    pub const ALL: [GlowOutput; 3] = [
        GlowOutput::ShinyRegions,
        GlowOutput::GlowAlone,
        GlowOutput::GlowingImage,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|o| *o == self).unwrap_or(2) as u32
    }
}

/// How a glow uses the picture's alpha.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GlowAlpha {
    /// The alpha multiplies what shines, and the result is opaque.
    #[default]
    MasksSources,
    /// The same picture as `masks_sources`.
    Usual,
    /// The alpha itself shines, in gray, and the result is opaque.
    IsSource,
}

impl GlowAlpha {
    pub const ALL: [GlowAlpha; 3] = [
        GlowAlpha::MasksSources,
        GlowAlpha::Usual,
        GlowAlpha::IsSource,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|a| *a == self).unwrap_or(0) as u32
    }
}

/// What a glow's blur takes from beyond the frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GlowFraming {
    /// Nothing. The glow also fades in the last pixels of the frame.
    OnlyAsSeen,
    /// The picture, mirrored just outside the frame.
    #[default]
    ReflectInCamera,
}

impl GlowFraming {
    pub const ALL: [GlowFraming; 2] = [GlowFraming::OnlyAsSeen, GlowFraming::ReflectInCamera];
}

/// Film grain: noise with the spectrum of a film stock, mixed with the
/// picture. It stays in the frame's pixels, so the transform does not move it.
/// It works on the code values, after the transform and the crop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FilmGrain {
    /// The film stock that the grain values come from, or `custom` after a
    /// change of one of them. Left out: `16mm_s1`, the stock of a new Film
    /// Grain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<GrainPreset>,
    /// How the grain goes over the picture. Usual: `overlay`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_composite: Option<GrainComposite>,
    /// How much grain shows, from 0 to 1. It scales the grain and mixes the
    /// composite, so the grain goes with its square. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Shows the grain alone, with the picture's alpha. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub grain_only: bool,
    /// The grain of the clip's first frame on each frame. With keyframes,
    /// a frozen frame has the grain of the latest Freeze keyframe at or
    /// before it. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub freeze: bool,
    /// The pattern of the grain, from 0 to 1: a higher value has a narrower
    /// band of sizes. Usual: 0.704.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<f64>,
    /// How large the grain is, from 0 to 1. Usual: 0.66.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_size: Option<f64>,
    /// The width of the grain over its height, from 0.2 to 5. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_aspect: Option<f64>,
    /// How strong the grain is, from 0 to 1. Usual: 0.14875.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_strength: Option<f64>,
    /// The code value of the grain with `grain_only`, from 0 to 1. The grain
    /// on a picture changes only where it reaches 0 or 1. Usual: 0.482.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// Moves the grain to the dark side, under 0.5, or to the bright side,
    /// from 0 to 1. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symmetry: Option<f64>,
    /// How soft the grain is, from 0 to 1. Its sigma is 5 × this^1.5 × the
    /// frame's height / 1080 pixels. Usual: 0.2984.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness: Option<f64>,
    /// How much the grain differs on red, green and blue, from 0 (gray) to 1.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    /// Blurs the picture under the grain, from 0 to 2. Its sigma is 4.32 ×
    /// this² × √(width × height / (1920 × 1080)) pixels of the frame.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_loss: Option<f64>,
    /// Multiplies the grain on red, green and blue, each from -10 to 10.
    /// Usual: `[1, 1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_gains: Option<[f64; 3]>,
    /// How much grain the dark parts of the picture take, from 0 to 1. Usual:
    /// 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<f64>,
    /// How much grain the middle tones of the picture take, from 0 to 1.
    /// Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midtones: Option<f64>,
    /// How much grain the bright parts of the picture take, from 0 to 1.
    /// Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlights: Option<f64>,
    /// On, another pattern with the same look. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animate: bool,
}

/// How a Film Grain goes over the picture. Each value but `custom` is the
/// composite mode of its name, with the grain as `a` and the picture as `b`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GrainComposite {
    #[default]
    Overlay,
    Multiply,
    Darken,
    Lighten,
    Screen,
    Subtract,
    Hardlight,
    Softlight,
    LinearLight,
    VividLight,
    PinLight,
    /// As `linear_light`.
    Custom,
}

impl GrainComposite {
    pub const ALL: [GrainComposite; 12] = [
        Self::Overlay,
        Self::Multiply,
        Self::Darken,
        Self::Lighten,
        Self::Screen,
        Self::Subtract,
        Self::Hardlight,
        Self::Softlight,
        Self::LinearLight,
        Self::VividLight,
        Self::PinLight,
        Self::Custom,
    ];

    pub fn mode(self) -> BlendMode {
        match self {
            Self::Overlay => BlendMode::Overlay,
            Self::Multiply => BlendMode::Multiply,
            Self::Darken => BlendMode::Darken,
            Self::Lighten => BlendMode::Lighten,
            Self::Screen => BlendMode::Screen,
            Self::Subtract => BlendMode::Subtract,
            Self::Hardlight => BlendMode::Hardlight,
            Self::Softlight => BlendMode::Softlight,
            Self::LinearLight | Self::Custom => BlendMode::LinearLight,
            Self::VividLight => BlendMode::VividLight,
            Self::PinLight => BlendMode::PinLight,
        }
    }
}

/// A film stock of a Film Grain: a set of its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum GrainPreset {
    #[serde(rename = "8mm_s1")]
    S1At8,
    #[serde(rename = "8mm_50d")]
    D50At8,
    #[serde(rename = "8mm_100d")]
    D100At8,
    #[serde(rename = "8mm_250d")]
    D250At8,
    #[serde(rename = "8mm_200t")]
    T200At8,
    #[serde(rename = "8mm_500t")]
    T500At8,
    #[serde(rename = "16mm_s1")]
    S1At16,
    #[serde(rename = "16mm_50d")]
    D50At16,
    #[serde(rename = "16mm_250d")]
    D250At16,
    #[serde(rename = "16mm_500t")]
    T500At16,
    #[serde(rename = "16mm_archival")]
    ArchivalAt16,
    #[serde(rename = "16mm_archival_print")]
    ArchivalPrintAt16,
    #[serde(rename = "16mm_reversal")]
    ReversalAt16,
    #[serde(rename = "35mm_s1")]
    S1At35,
    #[serde(rename = "35mm_200t")]
    T200At35,
    #[serde(rename = "35mm_400t")]
    T400At35,
    #[serde(rename = "35mm_reversal_bw")]
    ReversalBwAt35,
    /// Values of no film stock.
    #[serde(rename = "custom")]
    Custom,
}

impl GrainPreset {
    pub const ALL: [GrainPreset; 18] = [
        Self::S1At8,
        Self::D50At8,
        Self::D100At8,
        Self::D250At8,
        Self::T200At8,
        Self::T500At8,
        Self::S1At16,
        Self::D50At16,
        Self::D250At16,
        Self::T500At16,
        Self::ArchivalAt16,
        Self::ArchivalPrintAt16,
        Self::ReversalAt16,
        Self::S1At35,
        Self::T200At35,
        Self::T400At35,
        Self::ReversalBwAt35,
        Self::Custom,
    ];

    fn values(self) -> Option<[f64; 6]> {
        let usual = [
            FilmGrain::TEXTURE,
            FilmGrain::SIZE,
            FilmGrain::STRENGTH,
            FilmGrain::OFFSET,
            FilmGrain::SYMMETRY,
            FilmGrain::SOFTNESS,
        ];
        match self {
            Self::S1At8 => Some([
                0.613_684_237_003_326_4,
                0.682_000_041_007_995_6,
                0.307_500_004_768_371_6,
                0.483_999_997_377_395_63,
                0.5,
                0.659_025_967_121_124_3,
            ]),
            Self::D50At8 => Some([
                0.682_297_348_976_135_3,
                0.693_000_018_596_649_2,
                0.170_000_001_788_139_34,
                0.515_999_972_820_282,
                0.5,
                0.215_443_462_133_407_6,
            ]),
            Self::D100At8 => Some([
                0.794_900_536_537_170_4,
                0.215_599_954_128_265_38,
                1.0,
                0.545_000_016_689_300_5,
                0.5,
                0.321_154_654_026_031_5,
            ]),
            Self::D250At8 => Some([
                0.727_819_561_958_313,
                0.807_399_988_174_438_5,
                0.272_499_978_542_327_9,
                0.5,
                0.5,
                0.265_754_342_079_162_6,
            ]),
            Self::T200At8 => Some([
                0.771_309_494_972_229,
                0.638_000_011_444_091_8,
                0.317_499_995_231_628_4,
                0.5,
                0.5,
                0.269_619_941_711_425_8,
            ]),
            Self::T500At8 => Some([
                0.761_538_505_554_199_2,
                0.728_200_018_405_914_3,
                1.0,
                0.398_000_001_907_348_63,
                0.800_000_011_920_929,
                0.341_995_179_653_167_7,
            ]),
            Self::S1At16 => Some(usual),
            Self::D50At16 => Some([
                0.703_740_179_538_726_8,
                0.261_799_991_130_828_86,
                0.170_000_001_788_139_34,
                0.5,
                0.5,
                0.218_306_541_442_871_1,
            ]),
            Self::D250At16 => Some([
                0.726_035_058_498_382_6,
                0.409_200_012_683_868_4,
                0.216_249_987_483_024_6,
                0.476_999_998_092_651_37,
                0.512_000_024_318_695_1,
                0.166_599_079_966_545_1,
            ]),
            Self::T500At16 => Some([
                0.704_328_417_778_015_1,
                0.362_999_975_681_304_93,
                0.237_499_997_019_767_76,
                0.495_999_991_893_768_3,
                0.5,
                0.202_314_764_261_245_73,
            ]),
            Self::ArchivalAt16 => Some([
                0.646_250_009_536_743_2,
                0.307_999_968_528_747_56,
                0.166_250_005_364_418_03,
                0.504_999_995_231_628_4,
                0.5,
                0.202_314_764_261_245_73,
            ]),
            Self::ArchivalPrintAt16 => Some([
                0.682_380_318_641_662_6,
                0.272_800_028_324_127_2,
                0.341_250_002_384_185_8,
                0.492_000_013_589_859,
                0.5,
                0.233_732_417_225_837_7,
            ]),
            Self::ReversalAt16 => Some([
                0.726_079_106_330_871_6,
                0.488_400_042_057_037_35,
                0.397_499_978_542_327_9,
                0.414_000_004_529_953,
                0.942_999_958_992_004_4,
                0.218_306_541_442_871_1,
            ]),
            Self::S1At35 => Some([
                0.783_991_873_264_312_7,
                0.262_019_991_874_694_8,
                0.158_749_997_615_814_2,
                0.485_000_014_305_114_75,
                0.5,
                0.219_731_062_650_680_54,
            ]),
            Self::T200At35 => Some([
                0.726_426_959_037_780_8,
                0.136_400_043_964_386,
                0.173_749_998_211_860_66,
                0.501_999_974_250_793_5,
                0.5,
                0.233_732_417_225_837_7,
            ]),
            Self::T400At35 => Some([
                0.750_200_033_187_866_2,
                0.0,
                0.283_749_997_615_814_2,
                0.5,
                0.5,
                0.233_732_417_225_837_7,
            ]),
            Self::ReversalBwAt35 => Some([
                0.501_734_733_581_543,
                0.021_999_955_177_307_13,
                0.263_749_986_886_978_15,
                0.514_999_985_694_885_3,
                0.5,
                0.218_306_541_442_871_1,
            ]),
            Self::Custom => None,
        }
    }
}

impl EffectType {
    pub fn name(self) -> &'static str {
        match self {
            Self::GaussianBlur => "Gaussian Blur",
            Self::MosaicBlur => "Mosaic Blur",
            Self::Glow => "Glow",
            Self::FilmGrain => "Film Grain",
            Self::Vignette => "Vignette",
            Self::Sharpen => "Sharpen",
            Self::ColorSpaceTransform => "Color Space Transform",
            Self::Keyer => "Keyer",
        }
    }

    pub fn made(self) -> Effect {
        let kind = match self {
            Self::GaussianBlur => EffectKind::GaussianBlur(GaussianBlur::default()),
            Self::MosaicBlur => EffectKind::MosaicBlur(MosaicBlur::default()),
            Self::Glow => EffectKind::Glow(Box::default()),
            Self::FilmGrain => EffectKind::FilmGrain(Box::default()),
            Self::Vignette => EffectKind::Vignette(Vignette::default()),
            Self::Sharpen => EffectKind::Sharpen(Sharpen::default()),
            Self::ColorSpaceTransform => {
                EffectKind::ColorSpaceTransform(ColorSpaceTransform::default())
            }
            Self::Keyer => EffectKind::Keyer(Box::default()),
        };
        Effect {
            on: true,
            kind,
            blend: None,
            use_alpha: true,
            render_cache: false,
            mask: None,
            keys: Vec::new(),
        }
    }
}

impl Effect {
    pub fn kind(&self) -> EffectType {
        EffectType::of(&self.kind)
    }

    pub fn clears(&self) -> bool {
        self.on && matches!(self.kind, EffectKind::Keyer(_))
    }

    pub fn moves_by_itself(&self) -> bool {
        match &self.kind {
            EffectKind::Glow(g) => g.atmosphere,
            EffectKind::FilmGrain(g) => {
                !g.freeze || self.keys.iter().any(|k| k.value == EffectValue::Freeze)
            }
            _ => false,
        }
    }

    pub fn mixed(&self) -> f64 {
        self.blend.unwrap_or(1.0)
    }
}

impl GaussianBlur {
    pub const STRENGTH: f64 = 0.4;
    pub(crate) const STRENGTHS: (f64, f64) = (0.0, 1.0);
    pub const CHANNELS: (f64, f64) = (0.0, 2.0);
    pub(crate) const SPREAD: f64 = 0.075;
    pub const SAME: [f64; 4] = [1.0; 4];

    pub fn across(&self) -> f64 {
        self.strength.unwrap_or(Self::STRENGTH)
    }

    pub(crate) fn down(&self) -> f64 {
        if self.split {
            self.vertical_strength.unwrap_or(Self::STRENGTH)
        } else {
            self.across()
        }
    }

    pub fn across_channels(&self) -> [f64; 4] {
        self.horizontal_channels.unwrap_or(Self::SAME)
    }

    pub fn down_channels(&self) -> [f64; 4] {
        self.vertical_channels.unwrap_or(Self::SAME)
    }

    pub fn edge(&self) -> Border {
        self.border.unwrap_or_default()
    }

    pub fn spreads(&self, [w, h]: [f64; 2]) -> ([f64; 4], [f64; 4]) {
        let side = (w * h).sqrt();
        let of = |s: f64, k: [f64; 4]| k.map(|k| Self::SPREAD * s * s * side * k);
        (
            of(self.across(), self.across_channels()),
            of(self.down(), self.down_channels()),
        )
    }
}

impl MosaicBlur {
    pub const CELL: f64 = 2.0;
    pub const FREQUENCY: f64 = 100.0;
    pub(crate) const FREQUENCIES: (f64, f64) = (0.1, 4000.0);
    pub(crate) const ALIASING: f64 = 1.0;
    pub(crate) const ALIASINGS: (f64, f64) = (0.0, 2.0);
    pub(crate) const STRETCH: f64 = 1.0;
    pub const STRETCHES: (f64, f64) = (0.001, 1000.0);
    pub(crate) const OFFSETS: (f64, f64) = (-1.0, 1.0);
    pub(crate) const SMOOTHS: (f64, f64) = (0.0, 1.0);
    pub const MIDDLE: [f64; 2] = [0.5, 0.5];
    pub const PLACES: (f64, f64) = (-1e6, 1e6);

    pub fn frequency(&self) -> f64 {
        self.pixel_frequency.unwrap_or(Self::FREQUENCY)
    }

    pub fn blurs_alpha(&self) -> bool {
        self.blur_alpha.unwrap_or(true)
    }

    pub fn smooth(&self) -> f64 {
        self.smooth_strength.unwrap_or(0.0)
    }

    pub fn shape(&self) -> CellShape {
        self.cell_shape.unwrap_or_default()
    }

    pub fn box_size(&self) -> f64 {
        self.aliasing.unwrap_or(Self::ALIASING)
    }

    pub fn offsets(&self) -> [f64; 2] {
        [self.x_offset.unwrap_or(0.0), self.y_offset.unwrap_or(0.0)]
    }

    pub fn stretch(&self) -> f64 {
        self.aspect.unwrap_or(Self::STRETCH)
    }

    pub fn place(&self) -> [f64; 2] {
        self.position.unwrap_or(Self::MIDDLE)
    }

    pub fn edge(&self) -> Border {
        self.border.unwrap_or_default()
    }
}

impl Glow {
    pub const SIGMA: f64 = 0.146_666_666_666_666_66;
    pub const SECOND: f64 = 3.0;
    pub const THRESHOLD: f64 = 0.75;
    pub(crate) const ALPHA_THRESHOLD: f64 = 0.5;
    pub(crate) const UNIT: (f64, f64) = (0.0, 1.0);
    pub const SPREAD: f64 = 0.5;
    pub const SPREADS: (f64, f64) = (0.0, 3.0);
    pub(crate) const MOST_SPREADS: (f64, f64) = (0.0, 10.0);
    pub(crate) const RATIOS: (f64, f64) = (-1.0, 1.0);
    pub const WHITE: [f64; 3] = [1.0; 3];
    pub(crate) const RELATIVES: (f64, f64) = (0.0, 2.0);
    pub const GAIN: f64 = 0.5;
    pub(crate) const GAINS: (f64, f64) = (0.0, 10.0);
    pub(crate) const GAMMAS: (f64, f64) = (0.1, 10.0);
    pub(crate) const SATURATIONS: (f64, f64) = (0.0, 10.0);
    pub const COLORS: (f64, f64) = (0.0, 1e6);
    pub(crate) const SECONDARY_GAIN: f64 = 0.75;
    pub(crate) const SECONDARY_SPREAD: f64 = 0.25;
    pub const STRENGTH: f64 = 0.25;
    pub(crate) const STRENGTHS: (f64, f64) = (-5.0, 5.0);
    pub const DETAIL: f64 = 0.55;
    pub const SCALE: f64 = 0.6;
    pub const SCALES: (f64, f64) = (0.01, 100.0);
    pub(crate) const NOISE_RATIOS: (f64, f64) = (-0.99, 0.99);
    pub(crate) const EVOLUTIONS: (f64, f64) = (0.0, 1000.0);
    pub const SEETHE: f64 = 0.3;
    pub(crate) const SEETHES: (f64, f64) = (0.0, 10.0);
    pub(crate) const RECOVERIES: (f64, f64) = (0.0, 5.0);

    pub fn shows(&self) -> GlowOutput {
        self.output.unwrap_or_default()
    }

    pub fn alpha(&self) -> GlowAlpha {
        self.input_alpha.unwrap_or_default()
    }

    pub fn shine(&self) -> f64 {
        self.threshold.unwrap_or(Self::THRESHOLD)
    }

    pub fn alpha_shine(&self) -> f64 {
        self.alpha_threshold.unwrap_or(Self::ALPHA_THRESHOLD)
    }

    pub fn wide(&self) -> f64 {
        self.spread.unwrap_or(Self::SPREAD)
    }

    pub fn ratio(&self) -> f64 {
        self.hv_ratio.unwrap_or(0.0)
    }

    pub fn relative(&self) -> [f64; 3] {
        self.relative_spread.unwrap_or(Self::WHITE)
    }

    pub fn bright(&self) -> f64 {
        self.gain.unwrap_or(Self::GAIN)
    }

    pub fn curve(&self) -> f64 {
        self.gamma.unwrap_or(1.0)
    }

    pub fn colorful(&self) -> f64 {
        self.saturation.unwrap_or(1.0)
    }

    pub fn filter(&self) -> [f64; 3] {
        self.color_filter.unwrap_or(Self::WHITE)
    }

    pub fn second_bright(&self) -> f64 {
        self.secondary_gain.unwrap_or(Self::SECONDARY_GAIN)
    }

    pub fn second_wide(&self) -> f64 {
        self.secondary_spread.unwrap_or(Self::SECONDARY_SPREAD)
    }

    pub fn second_color(&self) -> [f64; 3] {
        self.secondary_color.unwrap_or(Self::WHITE)
    }

    pub fn noise_strength(&self) -> f64 {
        self.atmosphere_strength.unwrap_or(Self::STRENGTH)
    }

    pub fn noise_detail(&self) -> f64 {
        self.atmosphere_detail.unwrap_or(Self::DETAIL)
    }

    pub fn noise_scale(&self) -> f64 {
        self.atmosphere_scale.unwrap_or(Self::SCALE)
    }

    pub fn noise_ratio(&self) -> f64 {
        self.atmosphere_ratio.unwrap_or(0.0)
    }

    pub fn noise_evolution(&self) -> f64 {
        self.atmosphere_evolution.unwrap_or(0.0)
    }

    pub fn noise_seethe(&self) -> f64 {
        self.atmosphere_seethe.unwrap_or(Self::SEETHE)
    }

    pub fn frames(&self) -> GlowFraming {
        self.framing.unwrap_or_default()
    }

    pub fn over(&self) -> BlendMode {
        self.composite_type.unwrap_or(BlendMode::Add)
    }

    pub fn shown(&self) -> f64 {
        self.opacity.unwrap_or(1.0)
    }

    pub fn recovers(&self) -> f64 {
        self.recovery.unwrap_or(0.0)
    }
}

impl FilmGrain {
    pub(crate) const UNIT: (f64, f64) = (0.0, 1.0);
    pub const OPACITY: f64 = 0.5;
    pub(crate) const TEXTURE: f64 = 0.704;
    pub const SIZE: f64 = 0.66;
    pub(crate) const ASPECTS: (f64, f64) = (0.2, 5.0);
    pub const STRENGTH: f64 = 0.14875;
    pub const OFFSET: f64 = 0.482;
    pub const SYMMETRY: f64 = 0.5;
    pub const SOFTNESS: f64 = 0.298_395_127_058_029_2;
    pub const DETAILS: (f64, f64) = (0.0, 2.0);
    pub const WHITE: [f64; 3] = [1.0; 3];
    pub(crate) const GAINS: (f64, f64) = (-10.0, 10.0);
    pub(crate) const TONE: f64 = 0.5;

    pub fn over(&self) -> GrainComposite {
        self.grain_composite.unwrap_or_default()
    }

    pub fn shown(&self) -> f64 {
        self.opacity.unwrap_or(Self::OPACITY)
    }

    pub fn rough(&self) -> f64 {
        self.texture.unwrap_or(Self::TEXTURE)
    }

    pub fn large(&self) -> f64 {
        self.grain_size.unwrap_or(Self::SIZE)
    }

    pub fn stretch(&self) -> f64 {
        self.grain_aspect.unwrap_or(1.0)
    }

    pub fn strong(&self) -> f64 {
        self.grain_strength.unwrap_or(Self::STRENGTH)
    }

    pub fn middle(&self) -> f64 {
        self.offset.unwrap_or(Self::OFFSET)
    }

    pub fn lean(&self) -> f64 {
        self.symmetry.unwrap_or(Self::SYMMETRY)
    }

    pub fn soft(&self) -> f64 {
        self.softness.unwrap_or(Self::SOFTNESS)
    }

    pub fn colorful(&self) -> f64 {
        self.saturation.unwrap_or(0.0)
    }

    pub fn lost(&self) -> f64 {
        self.detail_loss.unwrap_or(0.0)
    }

    pub fn gains(&self) -> [f64; 3] {
        self.channel_gains.unwrap_or(Self::WHITE)
    }

    pub fn tones(&self) -> [f64; 3] {
        [self.shadows, self.midtones, self.highlights].map(|t| t.unwrap_or(Self::TONE))
    }

    pub fn preset(&self) -> GrainPreset {
        self.preset.unwrap_or(GrainPreset::S1At16)
    }

    pub fn stock(&self) -> [f64; 7] {
        [
            self.rough(),
            self.large(),
            self.strong(),
            self.middle(),
            self.lean(),
            self.soft(),
            self.colorful(),
        ]
    }

    pub fn take_preset(&mut self, preset: GrainPreset) {
        let Some([texture, size, strength, offset, symmetry, softness]) = preset.values() else {
            return;
        };
        *self = Self {
            preset: Some(preset),
            texture: Some(texture),
            grain_size: Some(size),
            grain_strength: Some(strength),
            offset: Some(offset),
            symmetry: Some(symmetry),
            softness: Some(softness),
            saturation: None,
            ..self.clone()
        };
    }
}

impl Vignette {
    pub const SIZE: f64 = 0.5;
    pub const SIZES: (f64, f64) = (0.01, 2.0);
    pub const TURNS: (f64, f64) = (-360.0, 360.0);
    pub(crate) const STRETCH: f64 = 1.78;
    pub const STRETCHES: (f64, f64) = (0.2, 5.0);
    pub const MIDDLE: [f64; 2] = [0.5, 0.5];
    pub const PLACES: (f64, f64) = (0.0, 1.0);
    pub const SOFTNESS: f64 = 0.5;
    pub const SHARES: (f64, f64) = (0.0, 1.0);
    pub const BLACK: [f64; 3] = [0.0; 3];
    pub const MIXING: BlendMode = BlendMode::Multiply;

    pub fn mode(&self) -> VignetteMode {
        self.operating_mode.unwrap_or_default()
    }

    pub fn shape(&self) -> VignetteShape {
        self.border_shape.unwrap_or_default()
    }

    pub fn large(&self) -> f64 {
        self.size.unwrap_or(Self::SIZE)
    }

    pub fn turn(&self) -> f64 {
        self.rotation.unwrap_or(0.0)
    }

    pub fn stretch(&self) -> f64 {
        self.anamorphism.unwrap_or(Self::STRETCH)
    }

    pub fn middle(&self) -> [f64; 2] {
        self.center.unwrap_or(Self::MIDDLE)
    }

    pub fn soft(&self) -> f64 {
        self.softness.unwrap_or(Self::SOFTNESS)
    }

    pub fn through(&self) -> f64 {
        self.transparency.unwrap_or(0.0)
    }

    pub fn tint(&self) -> [f64; 3] {
        self.color.unwrap_or(Self::BLACK)
    }

    pub fn mixing(&self) -> BlendMode {
        self.composite_type.unwrap_or(Self::MIXING)
    }
}

impl Sharpen {
    pub const AMOUNT: f64 = 1.8;
    pub const GAIN: f64 = 1.0;
    pub(crate) const GAINS: (f64, f64) = (1.0, 5.0);
    pub const SIZE: f64 = 0.05;
    pub const SIZES: (f64, f64) = (0.01, 0.1);

    pub fn amount(&self) -> f64 {
        self.sharpen_amount.unwrap_or(Self::AMOUNT)
    }

    pub fn size(&self) -> f64 {
        self.fine_detail_size.unwrap_or(Self::SIZE)
    }

    pub fn fine(&self) -> f64 {
        self.fine_details.unwrap_or(Self::GAIN)
    }

    pub fn medium(&self) -> f64 {
        self.medium_details.unwrap_or(Self::GAIN)
    }

    pub fn large(&self) -> f64 {
        self.large_details.unwrap_or(Self::GAIN)
    }

    pub fn chroma(&self) -> f64 {
        self.sharpen_chroma.unwrap_or(Self::GAIN)
    }
}

impl ColorSpaceTransform {
    pub(crate) const MAX_INPUT: f64 = 100.0;
    pub(crate) const MAX_INPUTS: (f64, f64) = (48.0, 10000.0);
    pub(crate) const MAX_OUTPUT: f64 = 100.0;
    pub(crate) const MAX_OUTPUTS: (f64, f64) = (48.0, 10000.0);
    pub(crate) const ADAPTATION: f64 = 9.0;
    pub(crate) const ADAPTATIONS: (f64, f64) = (0.01, 500.0);
    pub(crate) const SAT_ROLLOFF_START: f64 = 100.0;
    pub(crate) const SAT_ROLLOFF_STARTS: (f64, f64) = (1.0, 500.0);
    pub(crate) const SAT_ROLLOFF_LIMIT: f64 = 10000.0;
    pub(crate) const SAT_ROLLOFF_LIMITS: (f64, f64) = (500.0, 20000.0);
    pub(crate) const SATURATION_KNEE: f64 = 0.9;
    pub(crate) const SATURATION_KNEES: (f64, f64) = (0.5, 1.2);
    pub(crate) const SATURATION_MAX: f64 = 1.0;
    pub(crate) const SATURATION_MAXES: (f64, f64) = (0.5, 1.2);

    pub fn input_space(&self) -> TransformSpace {
        self.input_color_space.unwrap_or_default()
    }

    pub fn input_curve(&self) -> TransformGamma {
        self.input_gamma.unwrap_or_default()
    }

    pub fn output_space(&self) -> TransformSpace {
        self.output_color_space.unwrap_or_default()
    }

    pub fn output_curve(&self) -> TransformGamma {
        self.output_gamma.unwrap_or_default()
    }

    pub fn gamut(&self) -> TransformGamutMapping {
        self.gamut_mapping.unwrap_or_default()
    }

    pub fn forward(&self) -> bool {
        self.forward_ootf.unwrap_or(false)
    }

    pub fn inverse(&self) -> bool {
        self.inverse_ootf.unwrap_or(false)
    }

    pub fn adapts(&self) -> bool {
        self.white_point_adaptation.unwrap_or(true)
    }

    pub fn tone(&self) -> TransformToneMapping {
        self.tone_mapping.unwrap_or_default()
    }

    pub fn custom_max_in(&self) -> bool {
        self.custom_max_input.unwrap_or(false)
    }

    pub fn max_in_nits(&self) -> f64 {
        self.max_input.unwrap_or(Self::MAX_INPUT)
    }

    pub fn custom_max(&self) -> bool {
        self.custom_max_output.unwrap_or(false)
    }

    pub fn max_nits(&self) -> f64 {
        self.max_output.unwrap_or(Self::MAX_OUTPUT)
    }

    pub fn adapt(&self) -> f64 {
        self.adaptation.unwrap_or(Self::ADAPTATION)
    }

    pub fn rolloff_start(&self) -> f64 {
        self.sat_rolloff_start.unwrap_or(Self::SAT_ROLLOFF_START)
    }

    pub fn rolloff_limit(&self) -> f64 {
        self.sat_rolloff_limit.unwrap_or(Self::SAT_ROLLOFF_LIMIT)
    }

    pub fn sat_knee(&self) -> f64 {
        self.saturation_knee.unwrap_or(Self::SATURATION_KNEE)
    }

    pub fn sat_max(&self) -> f64 {
        self.saturation_max.unwrap_or(Self::SATURATION_MAX)
    }

    pub fn white_203(&self) -> bool {
        self.diffuse_white_203.unwrap_or(true)
    }

    pub fn standard_conversion(&self) -> bool {
        self.hdr_standard_conversion.unwrap_or(true)
    }

    pub(crate) fn on_timeline(&self, timeline: TimelineSpace) -> Self {
        Self {
            input_color_space: Some(self.input_space().on(timeline)),
            input_gamma: Some(self.input_curve().on(timeline)),
            output_color_space: Some(self.output_space().on(timeline)),
            output_gamma: Some(self.output_curve().on(timeline)),
            ..self.clone()
        }
    }
}
