use std::hash::{Hash, Hasher};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::subtitles::{backing_of, paint, stroke_of};
use super::*;

/// A kind of generator that vidcut draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GeneratorKind {
    SolidColor,
    FourColorGradient,
    #[serde(rename = "10_step")]
    TenStep,
    #[serde(rename = "100mv_steps")]
    HundredMvSteps,
    GreyScale,
    YcbcrRamp,
    EbuColorBar,
    SmpteColorBar,
    Bt2111HlgNarrow,
    Bt2111PqFull,
    Bt2111PqNarrow,
    Window,
}

/// The Level of an EBU Color Bar: the percent of its colored bars, `75` or
/// `100`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum EbuLevel {
    #[default]
    #[serde(rename = "75")]
    Percent75,
    #[serde(rename = "100")]
    Percent100,
}

impl EbuLevel {
    pub const ALL: [Self; 2] = [Self::Percent75, Self::Percent100];
}

/// A picture that a rule draws from the size of the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Chart {
    #[serde(rename = "10_step")]
    TenStep,
    #[serde(rename = "100mv_steps")]
    HundredMvSteps,
    GreyScale,
    YcbcrRamp,
    EbuColorBar(EbuLevel),
    SmpteColorBar,
    Bt2111HlgNarrow,
    Bt2111PqFull,
    Bt2111PqNarrow,
    Window,
}

/// A Four Color Gradient: the colors of its corners and the center where they
/// meet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Gradient {
    /// Center X: -1 is the left edge, 0 the middle and 1 the right edge.
    /// `center_x_keys` replace it while they are there.
    pub center_x: f64,
    /// The keyframes of Center X, on the source frames of the clip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub center_x_keys: Vec<Keyframe>,
    /// Center Y: -1 is the top edge, 0 the middle and 1 the bottom edge.
    /// `center_y_keys` replace it while they are there.
    pub center_y: f64,
    /// The keyframes of Center Y, on the source frames of the clip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub center_y_keys: Vec<Keyframe>,
    /// The upper left color: `#rrggbb`.
    #[serde(with = "hex_rgb")]
    #[schemars(with = "String")]
    pub upper_left: [u8; 3],
    /// The upper right color: `#rrggbb`.
    #[serde(with = "hex_rgb")]
    #[schemars(with = "String")]
    pub upper_right: [u8; 3],
    /// The lower left color: `#rrggbb`.
    #[serde(with = "hex_rgb")]
    #[schemars(with = "String")]
    pub lower_left: [u8; 3],
    /// The lower right color: `#rrggbb`.
    #[serde(with = "hex_rgb")]
    #[schemars(with = "String")]
    pub lower_right: [u8; 3],
}

/// What a generator makes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Generator {
    /// One color over the whole picture.
    SolidColor {
        /// `#rrggbb`.
        #[serde(with = "hex_rgb")]
        #[schemars(with = "String")]
        color: [u8; 3],
    },
    /// Four colors that mix from the corners of the picture.
    FourColorGradient(Gradient),
    /// Eleven grey bars, from black to white.
    #[serde(rename = "10_step")]
    TenStep,
    /// Eight grey steps, from black to white.
    #[serde(rename = "100mv_steps")]
    HundredMvSteps,
    /// A grey ramp, from black at the left to white at the right.
    GreyScale,
    /// A ramp in each color channel, across the picture.
    YcbcrRamp,
    /// Eight bars: white, six colors at the `level`, and black.
    EbuColorBar { level: EbuLevel },
    /// Seven bars at 75%, with a row of reversed bars, a ramp and a row with
    /// white and near-black patches under them.
    SmpteColorBar,
    /// The BT.2111 bars, in the narrow-range code values of HLG.
    Bt2111HlgNarrow,
    /// The BT.2111 bars, in the full-range code values of PQ.
    Bt2111PqFull,
    /// The BT.2111 bars, in the narrow-range code values of PQ.
    Bt2111PqNarrow,
    /// A white box over the middle half of the width and the height, on black.
    Window,
    /// A generator, a title or a clip with no media from another editor's
    /// file that vidcut doesn't draw: a block that plays as a
    /// gap. On an audio track, a clip with no media stands for its sound
    /// (`video` false).
    Carried {
        /// Its name, shown in the window and in answers.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
        /// True when the clip has no media (a `MissingReference`), false
        /// when it is a generator or title that vidcut doesn't draw.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        offline: bool,
        /// The OTIO media reference as read: a `GeneratorReference`, or a
        /// `MissingReference` for a clip with no media. The `vidcut` metadata
        /// of a `MissingReference` holds the `channels` of its sound and the
        /// `link` group of the file. Left out for an offline nested timeline
        /// made inside vidcut.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<Kept>,
    },
}

impl Generator {
    pub const SOLID_COLOR: &str = "Solid Color";
    pub const FOUR_COLOR_GRADIENT: &str = "Four Color Gradient";
    pub const TEN_STEP: &str = "10 Step";
    pub const HUNDRED_MV_STEPS: &str = "100mV Steps";
    pub const GREY_SCALE: &str = "Grey Scale";
    pub const YCBCR_RAMP: &str = "YCbCr Ramp";
    pub const EBU_COLOR_BAR: &str = "EBU Color Bar";
    pub const SMPTE_COLOR_BAR: &str = "SMPTE Color Bar";
    pub const BT2111_HLG_NARROW: &str = "BT.2111 Color Bar HLG Narrow";
    pub const BT2111_PQ_FULL: &str = "BT.2111 Color Bar PQ Full";
    pub const BT2111_PQ_NARROW: &str = "BT.2111 Color Bar PQ Narrow";
    pub const WINDOW: &str = "Window";

    pub fn draws(&self) -> bool {
        !matches!(self, Self::Carried { .. })
    }

    pub fn chart(&self) -> Option<Chart> {
        match self {
            Self::TenStep => Some(Chart::TenStep),
            Self::HundredMvSteps => Some(Chart::HundredMvSteps),
            Self::GreyScale => Some(Chart::GreyScale),
            Self::YcbcrRamp => Some(Chart::YcbcrRamp),
            Self::EbuColorBar { level } => Some(Chart::EbuColorBar(*level)),
            Self::SmpteColorBar => Some(Chart::SmpteColorBar),
            Self::Bt2111HlgNarrow => Some(Chart::Bt2111HlgNarrow),
            Self::Bt2111PqFull => Some(Chart::Bt2111PqFull),
            Self::Bt2111PqNarrow => Some(Chart::Bt2111PqNarrow),
            Self::Window => Some(Chart::Window),
            Self::SolidColor { .. } | Self::FourColorGradient(_) | Self::Carried { .. } => None,
        }
    }

    pub(crate) fn is_offline(&self) -> bool {
        matches!(self, Self::Carried { offline: true, .. })
    }
}

/// A title: text drawn on a clear picture of the timeline's size (decision
/// D65). A field left out keeps the usual look.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Title {
    /// `text`, one block of text, `lower_third`, two lines at the bottom
    /// of the title-safe area, or `scroll`, lines that rise from below the
    /// picture to above it over the clip.
    #[serde(default, skip_serializing_if = "TitleKind::is_text")]
    pub kind: TitleKind,
    /// How it lines up: `left`, `middle` or `right`. On a `text` title, this
    /// sets each line in the block, which is as wide as its widest line.
    /// Usual: middle for a `text` title, left for a lower third and a scroll.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TitleAlign>,
    /// The point that goes to its `position`: `top_left`, `top`, `top_right`,
    /// `left`, `middle`, `right`, `bottom_left`, `bottom` or `bottom_right`.
    /// On a `text` title, a point of its block. Usual: `middle`. On a lower
    /// third, a point of its lower line. Usual: the end of the line's top edge
    /// by `align`. On a scroll, a point of a text box as wide as the picture.
    /// Usual: `middle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<TitleAnchor>,
    /// Its lines, separated by `\n`: two at most for a lower third. `<b>`,
    /// `<i>`, `<u>`, `<o>` (a line over), `<s>` (a line through), `<sup>`,
    /// `<sub>` and `<font color="…" face="…" size="…" spacing="…"
    /// tracking="…" case="…">` style the words between them apart from the
    /// rest, `size` a fraction of the picture height like the style's, `spacing`
    /// the line spacing of their line, `tracking` and `case` like the style's;
    /// `&lt;`, `&gt;` and `&amp;` stand for `<`, `>` and `&`.
    pub text: String,
    #[serde(default, skip_serializing_if = "TitleStyle::is_empty")]
    pub style: TitleStyle,
    /// Where it goes, as fractions of the picture's width and height from
    /// its top left, from -4 to 4 across and from -3 to 5 down: the `anchor`
    /// of a `text` title's block (usual: `[0.5, 0.5]`), the `anchor` of a lower
    /// third's lower line (usual: 10%, 50% or 90% across by its `align` and
    /// 78% down: `[0.1, 0.78]`, `[0.5, 0.78]` and `[0.9, 0.78]`). A scroll's
    /// `x` is where its lines' left edge, middle or right edge goes by its
    /// `align` (usual: 1%, 50% or 99% across), with an `anchor` in the middle
    /// column; its `y` moves only a `shape`. With `position_keys`, the place
    /// at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// Position keyframes, one for X and Y, on the clip's source frames.
    /// `value` is X. `position_y` is Y, one number for each keyframe, in the
    /// same order. Their own `in_handle` and `out_handle` stay empty:
    /// `position_handles` bends the path. Left out when the position has no
    /// keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_keys: Vec<Keyframe>,
    /// Y of each `position_keys` entry. Left out with those keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_y: Vec<f64>,
    /// The handles of the `position_keys` that have any, in order of frame.
    /// `keyframes.set` with `ease` or an OTIO import gives them. A scroll has
    /// none. Left out when no keyframe has a handle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_handles: Vec<PositionHandles>,
    /// How much larger its text is drawn across and down, `[x, y]`, each
    /// from 1/4 to 4, about the `position` of a `text` title or a lower
    /// third's line; a scroll has none. Usual: `[1, 1]`. With `zoom_keys`,
    /// the zoom at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<[f64; 2]>,
    /// Zoom keyframes, one for X and Y, on the clip's source frames. `value`
    /// is X. `zoom_y` is Y, one number for each keyframe, in the same order.
    /// A handle value moves X. Y keeps the handle frames and a value offset
    /// of 0. Left out when the zoom has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_keys: Vec<Keyframe>,
    /// Y of each `zoom_keys` entry. Left out with those keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_y: Vec<f64>,
    /// The Zoom link: `false` when it is off. Off, Zoom X and Zoom Y change
    /// apart in the Title section. Left out when on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_link: Option<bool>,
    /// Degrees it is turned counterclockwise, with its background and
    /// shadow, about the same point as `zoom`. Usual: 0. With
    /// `rotation_keys`, the angle at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// Rotation keyframes, on the clip's source frames. Left out when the
    /// rotation has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_keys: Vec<Keyframe>,
    /// A lower third's upper line, when it goes apart from the lower line.
    /// `position`, `zoom`, `zoom_link` and `rotation` and their keyframes
    /// above are then the lower line's alone. `anchor` above is always the lower line's. Left
    /// out when the two lines go together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper: Option<TitleLine>,
    /// Keyframes of the text style, the shadow and the background, on the
    /// clip's source frames, one entry for each value with keyframes, sorted
    /// by value: `shadow_offset`, `shadow_blur`, `shadow_opacity`,
    /// `background_outline_width`, `background_width`, `background_height`,
    /// `background_corner_radius`, `background_center`, `background_opacity`,
    /// `text_size`, `text_tracking`, `text_line_spacing` and
    /// `text_outline_size`. Their numbers are those of `style`. A value of
    /// the shadow or the background takes keyframes only while `style` has
    /// its part: `shadow`, `background` or `shape`. A scroll takes none on
    /// its tracking and line spacing. With keyframes, the value at a frame is
    /// that curve. A lower third keeps them for its whole title. Left out
    /// when no value has keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
    /// How it comes in, from the first frame of its clip. A scroll has none.
    /// A clip too short for both animations shortens them by the same ratio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation_in: Option<TitleAnimation>,
    /// How it goes out, up to the last frame of its clip. A scroll has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation_out: Option<TitleAnimation>,
}

/// An animation at the start or at the end of a title.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TitleAnimation {
    pub motion: TitleMotion,
    /// How long it lasts, in seconds from 0.01 to 60. Usual: 0.5.
    #[serde(default = "TitleAnimation::usual_seconds")]
    pub seconds: f64,
}

/// How a title moves in or out. The slides are named by the way in which it
/// moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TitleMotion {
    /// Its opacity goes up from 0, or down to 0.
    Fade,
    /// To the left: in from the right edge of the picture, out past the left
    /// edge.
    SlideLeft,
    /// To the right: in from the left edge, out past the right edge.
    SlideRight,
    /// Up: in from the bottom edge, out past the top edge.
    SlideUp,
    /// Down: in from the top edge, out past the bottom edge.
    SlideDown,
    /// It grows from nothing about its middle, or shrinks to nothing.
    Zoom,
    /// Its words show one after the other. Out, the last word goes first.
    Words,
    /// Its letters show one after the other. Out, the last letter goes first.
    Letters,
}

impl TitleMotion {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Fade => "fade",
            Self::SlideLeft => "slide_left",
            Self::SlideRight => "slide_right",
            Self::SlideUp => "slide_up",
            Self::SlideDown => "slide_down",
            Self::Zoom => "zoom",
            Self::Words => "words",
            Self::Letters => "letters",
        }
    }
}

impl TitleAnimation {
    pub const SECONDS: (f64, f64) = (0.01, 60.0);

    fn usual_seconds() -> f64 {
        0.5
    }
}

/// A moment of an animation. `share` goes evenly from 0, where the title is
/// gone, to 1, where it is whole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleMoment {
    pub motion: TitleMotion,
    pub leaving: bool,
    pub share: f64,
}

impl TitleMoment {
    pub fn eased(&self) -> f64 {
        self.share * self.share * (3.0 - 2.0 * self.share)
    }
}

/// One line of a lower third: `upper` or `lower`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LowerThirdLine {
    Upper,
    Lower,
}

/// The place, anchor, zoom and rotation of a lower third's upper line. The
/// fields work as the title's fields with the same names. `position` is this
/// line's `anchor`, and `zoom` and `rotation` work about it. The usual `anchor`
/// is the left, middle or right end of this line's bottom edge, by the title's
/// `align`. With no `upper`, this point is 2% of the picture height below the
/// lower line's point.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TitleLine {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<TitleAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_keys: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_y: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_handles: Vec<PositionHandles>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_keys: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_y: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_link: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_keys: Vec<Keyframe>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitlePart {
    Whole,
    Shape,
    Backing,
    Upper,
    Lower,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleBlock {
    pub part: TitlePart,
    pub anchor: [f64; 2],
    pub pivot: [f64; 2],
    pub edge: f64,
    pub zoom: [f64; 2],
    pub turn: f64,
}

impl TitleBlock {
    pub fn stretch(&self) -> f64 {
        self.zoom[0] / self.zoom[1]
    }
}

/// The handles of one position keyframe of a title, as fractions of the
/// picture from that keyframe, `[x, y]`. Between two keyframes the title
/// moves on a cubic path. Its inner points are the first keyframe plus its
/// `out_handle` and the second keyframe plus its `in_handle`. The title moves
/// at one speed along the path, with the length in fractions of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PositionHandles {
    /// The source frame of the keyframe in `position_keys`.
    pub frame: i64,
    /// The handle toward the keyframe before it. Left out when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_handle: Option<[f64; 2]>,
    /// The handle toward the keyframe after it. Left out when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_handle: Option<[f64; 2]>,
}

/// What kind of title: one block of text, a lower third, or a scroll.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TitleKind {
    #[default]
    Text,
    LowerThird,
    Scroll,
}

impl TitleKind {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::LowerThird => "lower_third",
            Self::Scroll => "scroll",
        }
    }

    pub fn is_text(&self) -> bool {
        *self == Self::Text
    }
}

/// How a title's lines line up. It also sets where a lower third sits at the
/// bottom of the title-safe area, and a scroll across the picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TitleAlign {
    #[default]
    Left,
    Middle,
    Right,
}

impl TitleAlign {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Middle => "middle",
            Self::Right => "right",
        }
    }

    pub fn fraction(self) -> f64 {
        match self {
            Self::Left => 0.0,
            Self::Middle => 0.5,
            Self::Right => 1.0,
        }
    }
}

/// The point of a title's or a subtitle's text that goes to its position.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TitleAnchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    #[default]
    Middle,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl TitleAnchor {
    pub const fn id(self) -> &'static str {
        match self {
            Self::TopLeft => "top_left",
            Self::Top => "top",
            Self::TopRight => "top_right",
            Self::Left => "left",
            Self::Middle => "middle",
            Self::Right => "right",
            Self::BottomLeft => "bottom_left",
            Self::Bottom => "bottom",
            Self::BottomRight => "bottom_right",
        }
    }

    pub fn fractions(self) -> [f64; 2] {
        let across = match self {
            Self::TopLeft | Self::Left | Self::BottomLeft => 0.0,
            Self::Top | Self::Middle | Self::Bottom => 0.5,
            Self::TopRight | Self::Right | Self::BottomRight => 1.0,
        };
        let down = match self {
            Self::TopLeft | Self::Top | Self::TopRight => 0.0,
            Self::Left | Self::Middle | Self::Right => 0.5,
            Self::BottomLeft | Self::Bottom | Self::BottomRight => 1.0,
        };
        [across, down]
    }

    pub fn at([across, down]: [f64; 2]) -> Self {
        const ALL: [[TitleAnchor; 3]; 3] = [
            [
                TitleAnchor::TopLeft,
                TitleAnchor::Top,
                TitleAnchor::TopRight,
            ],
            [TitleAnchor::Left, TitleAnchor::Middle, TitleAnchor::Right],
            [
                TitleAnchor::BottomLeft,
                TitleAnchor::Bottom,
                TitleAnchor::BottomRight,
            ],
        ];
        let index = |v: f64| ((v * 2.0).round() as usize).min(2);
        ALL[index(down)][index(across)]
    }
}

/// How a title looks. A field left out keeps the usual look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct TitleStyle {
    /// Font family, used when that font is installed. Usual: the burned-in
    /// subtitles' font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Text height as a fraction of the picture height, from 1/1080 to
    /// 4096/1080. Usual: 96/1080 for `text`, 108 pixels of the timeline for
    /// `scroll` at any timeline height, and for a `lower_third` 76/1080 on its
    /// lower line and 48/1080 on its upper line.
    /// A size set here goes on both lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// For a `scroll`, `size` is in points rather than pixels: glyphs draw at
    /// `size * 4/3` rounded to whole pixels, line distance uses `size`, and
    /// frame `-1` places the top of the first line's em box at the bottom of
    /// the picture. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub size_in_points: bool,
    /// Pixels of the timeline added below each line, from -4096 to 4096.
    /// Below the last line, it only makes the block taller. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
    /// Space after each letter, from -4096 to 4096. One unit is 1/100 of the
    /// width of the font's letter X, and 1/200 below 0. Usual: 0, and 11 on
    /// the upper line of a lower third.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    /// How its letters draw: `mixed` (as typed), `upper`, `lower`, `small`
    /// (small letters as small capitals) or `title` (each word starts with a
    /// capital). Usual: `mixed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case: Option<TitleCase>,
    /// `#rrggbb`, `#rgb` or a name such as `yellow`. Usual: white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Outline color and width. Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<SubtitleOutline>,
    /// A box behind the whole block of text. Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<SubtitleBackground>,
    /// The size and place of the `background`, which it needs for its color
    /// and opacity. Usual: a box that fits the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<TitleShape>,
    /// A soft copy of the text behind it, over its background. An offset of
    /// 0 draws nothing. Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TitleShadow>,
}

/// A title's background at its own size and place. It keeps them for any
/// text and any zoom. It moves and turns with the title's `position` and
/// `rotation`, a lower third's with its lower line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TitleShape {
    /// Its width and height, as fractions of the picture's width and height,
    /// from 0 to 2. A side of 0 draws no box.
    pub size: [f64; 2],
    /// Its middle from the title's `position`, as fractions of the picture,
    /// `[x, y]` to the right and down, from -4 to 4. Usual: `[0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// The radius of its corners, as a fraction of the picture's height, from
    /// 0 to 1. No radius passes half of a side. Usual: 1/27.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner: Option<f64>,
    /// The color of its outline: `#rrggbb`, `#rgb` or a name. It is not
    /// changed by the background's opacity. Usual: black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_color: Option<String>,
    /// The width of its outline in whole pixels of the timeline, from 0 to
    /// 30. Half of it is outside the box. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_width: Option<u32>,
}

/// A title's drop shadow. A field left out keeps the usual look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct TitleShadow {
    /// `#rrggbb`, `#rgb` or a name such as `navy`. Usual: black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// From 0 to 1. On a title, it is in steps of 1/100. Usual: 0.75.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// `[x, y]`: how far it falls right and down, as fractions of the
    /// picture's width and height, each from -4 to 4. Usual: `[0, 0]`, which
    /// draws no shadow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// How soft its edge is, from 1 to 100, where the blur's radius is
    /// about 3% of the picture height. On a title, it is a whole number.
    /// Usual: 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur: Option<f64>,
    /// `true` draws no shadow and keeps these values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<bool>,
}

impl TitleShadow {
    pub const OPACITY: f64 = 0.75;
    pub const OFFSET: [f64; 2] = [0.0, 0.0];
    pub const BLUR: f64 = 20.0;
    pub const BLURS: (f64, f64) = (1.0, 100.0);
    pub const BLUR_PER_PICTURE: f64 = 3370.0;

    pub fn is_off(&self) -> bool {
        self.off == Some(true)
    }

    pub fn ink(&self) -> [u8; 3] {
        paint(self.color.as_deref(), [0, 0, 0])
    }

    pub fn alpha(&self) -> f64 {
        self.opacity.unwrap_or(Self::OPACITY)
    }

    pub fn shift(&self) -> [f64; 2] {
        self.offset.unwrap_or(Self::OFFSET)
    }

    pub fn softness(&self) -> f64 {
        self.blur.unwrap_or(Self::BLUR)
    }
}

impl TitleStyle {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub fn size_fits(v: f64, most: u32) -> bool {
    v.is_finite() && (1.0 / 1080.0..=f64::from(most) / 1080.0).contains(&v)
}

impl Title {
    pub const MOST_SIZE: u32 = 4096;
    pub const SIZES: (f64, f64) = (1.0 / 1080.0, Self::MOST_SIZE as f64 / 1080.0);
    pub const MOST_SPACING: f64 = 4096.0;
    pub const ZOOM: (f64, f64) = (0.25, 4.0);
    const TRACKING_SHARE: f64 = 100.0;
    const TRACKING_SHARE_LESS: f64 = 200.0;
    const TRACKING_FILE: f64 = 0.85;
    const PIXEL_STEPS: f64 = 64.0;
    const SHIFTED_SHARE: [f64; 2] = [2.0, 3.0];
    const WIDTH_SLACK: f64 = 1e-3;
    pub const BOX_MOST: f64 = 2.0;
    pub const BOX_WIDTH: f64 = 0.9;
    const BOX_WHOLE: f64 = 1e-6;
    pub const BOX_CORNER: f64 = 1.0 / 27.0;
    pub const BOX_MOST_OUTLINE: u32 = 30;
    pub(crate) const BOX_OPACITY: f64 = 0.5;
    pub const LINE: f64 = 1.31;
    pub const PADDING: f64 = 0.15;
    pub const SAFE: f64 = 0.9;
    const LOWER_IN: f64 = 0.1;
    const LOWER_DOWN: f64 = 0.78;
    pub const UPPER_DROP: f64 = 0.02;
    const SCROLL_IN: f64 = 0.01;
    const SCROLL_POINT: f64 = 4.0 / 3.0;
    const SCROLL_LEAD: f64 = 10.0;
    const SCROLL_SIZE: f64 = 108.0;
    const UPPER_SIZE: f64 = 48.0 / 1080.0;
    const UPPER_TRACKING: f64 = 11.0;
    pub const ACROSS: (f64, f64) = (-Picture::REACH, Picture::REACH);
    pub const DOWN: (f64, f64) = (1.0 - Picture::REACH, 1.0 + Picture::REACH);

    pub fn spacing_fits(v: f64) -> bool {
        v.is_finite() && v.abs() <= Self::MOST_SPACING
    }

    pub fn places([x, y]: [f64; 2]) -> bool {
        (Self::ACROSS.0..=Self::ACROSS.1).contains(&x) && (Self::DOWN.0..=Self::DOWN.1).contains(&y)
    }

    pub fn new(text: impl Into<String>) -> Self {
        Self {
            kind: TitleKind::Text,
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn align(&self) -> TitleAlign {
        match self.kind {
            TitleKind::Text => self.align.unwrap_or(TitleAlign::Middle),
            TitleKind::LowerThird | TitleKind::Scroll => self.align.unwrap_or_default(),
        }
    }

    pub fn usual_position(kind: TitleKind, align: TitleAlign) -> [f64; 2] {
        match (kind, align) {
            (TitleKind::Text, _) => [0.5, 0.5],
            (TitleKind::LowerThird, TitleAlign::Left) => [Self::LOWER_IN, Self::LOWER_DOWN],
            (TitleKind::LowerThird, TitleAlign::Middle) => [0.5, Self::LOWER_DOWN],
            (TitleKind::LowerThird, TitleAlign::Right) => [1.0 - Self::LOWER_IN, Self::LOWER_DOWN],
            (TitleKind::Scroll, TitleAlign::Left) => [Self::SCROLL_IN, 0.5],
            (TitleKind::Scroll, TitleAlign::Middle) => [0.5, 0.5],
            (TitleKind::Scroll, TitleAlign::Right) => [1.0 - Self::SCROLL_IN, 0.5],
        }
    }

    pub fn place(&self) -> [f64; 2] {
        self.position
            .unwrap_or_else(|| Self::usual_position(self.kind, self.align()))
    }

    pub fn usual_anchor(kind: TitleKind, align: TitleAlign, part: TitlePart) -> TitleAnchor {
        match (kind, part, align) {
            (TitleKind::LowerThird, TitlePart::Upper, TitleAlign::Left) => TitleAnchor::BottomLeft,
            (TitleKind::LowerThird, TitlePart::Upper, TitleAlign::Middle) => TitleAnchor::Bottom,
            (TitleKind::LowerThird, TitlePart::Upper, TitleAlign::Right) => {
                TitleAnchor::BottomRight
            }
            (TitleKind::LowerThird, _, TitleAlign::Left) => TitleAnchor::TopLeft,
            (TitleKind::LowerThird, _, TitleAlign::Middle) => TitleAnchor::Top,
            (TitleKind::LowerThird, _, TitleAlign::Right) => TitleAnchor::TopRight,
            (TitleKind::Text | TitleKind::Scroll, _, _) => TitleAnchor::Middle,
        }
    }

    pub fn anchor_of(&self, part: TitlePart) -> [f64; 2] {
        self.anchor
            .unwrap_or_else(|| Self::usual_anchor(self.kind, self.align(), part))
            .fractions()
    }

    pub fn usual_size(kind: TitleKind, timeline_height: u32) -> f64 {
        match kind {
            TitleKind::Text => 96.0 / 1080.0,
            TitleKind::Scroll => Self::SCROLL_SIZE / f64::from(timeline_height.max(1)),
            TitleKind::LowerThird => 76.0 / 1080.0,
        }
    }

    fn usual_upper(&self, text: &str) -> String {
        let size = match self.style.size {
            Some(_) => String::new(),
            None => format!(" size=\"{}\"", Self::UPPER_SIZE),
        };
        let tracking = match self.style.tracking {
            Some(_) => String::new(),
            None => format!(" tracking=\"{}\"", Self::UPPER_TRACKING),
        };
        if size.is_empty() && tracking.is_empty() {
            text.to_string()
        } else {
            format!("<font{size}{tracking}>{text}</font>")
        }
    }

    pub fn sized_text(&self) -> std::borrow::Cow<'_, str> {
        match (self.kind, self.text.split_once('\n')) {
            (TitleKind::LowerThird, Some((upper, lower))) => {
                format!("{}\n{lower}", self.usual_upper(upper)).into()
            }
            _ => self.text.as_str().into(),
        }
    }

    pub fn moves(&self) -> bool {
        self.kind == TitleKind::Scroll
    }

    pub fn is_animated(&self) -> bool {
        self.animation_in.is_some() || self.animation_out.is_some()
    }

    pub fn changes(&self) -> bool {
        self.is_keyed() || self.moves() || self.is_animated()
    }

    pub fn moment(&self, at: f64, last: f64, second: f64) -> Option<TitleMoment> {
        let length = |a: Option<TitleAnimation>| a.map_or(0.0, |a| a.seconds * second);
        let (into, out) = (length(self.animation_in), length(self.animation_out));
        let fit = if into + out > last {
            last / (into + out)
        } else {
            1.0
        };
        let near = |a: Option<TitleAnimation>, frames: f64, length: f64, leaving: bool| {
            a.filter(|_| frames < length).map(|a| TitleMoment {
                motion: a.motion,
                leaving,
                share: (frames / length).max(0.0),
            })
        };
        near(self.animation_in, at, into * fit, false)
            .or_else(|| near(self.animation_out, last - at, out * fit, true))
    }

    pub fn letters_shown(&self, moment: Option<TitleMoment>) -> Option<usize> {
        let moment = moment?;
        let text: Vec<char> = crate::rich::plain(&self.text).chars().collect();
        let inked = |i: usize| text.get(i).is_some_and(|c| !c.is_whitespace());
        let ends: Vec<usize> = (0..text.len())
            .filter(|&i| match moment.motion {
                TitleMotion::Letters => inked(i),
                TitleMotion::Words => inked(i) && !inked(i + 1),
                _ => false,
            })
            .map(|i| i + 1)
            .collect();
        let shown = (moment.share * ends.len() as f64 + 1e-9) as usize;
        (shown < ends.len()).then(|| shown.checked_sub(1).map_or(0, |i| ends[i]))
    }

    pub fn cut(&mut self, head: bool, tail: bool) {
        if head {
            self.animation_in = None;
        }
        if tail {
            self.animation_out = None;
        }
    }

    pub fn text_fraction(&self, timeline_height: u32) -> f64 {
        self.style
            .size
            .unwrap_or(Self::usual_size(self.kind, timeline_height))
    }

    fn tracking_share(tracking: f64) -> f64 {
        if tracking < 0.0 {
            Self::TRACKING_SHARE_LESS
        } else {
            Self::TRACKING_SHARE
        }
    }

    pub fn tracking_pixels(tracking: f64, letter: f64) -> f64 {
        let pixels = tracking * letter / Self::tracking_share(tracking);
        (pixels * Self::PIXEL_STEPS).trunc() / Self::PIXEL_STEPS
    }

    pub fn tracking_from_file(pixels: f64) -> f64 {
        pixels * Self::tracking_share(pixels) / (Self::TRACKING_SHARE * Self::TRACKING_FILE)
    }

    pub fn tracking_to_file(tracking: f64) -> f64 {
        tracking * Self::TRACKING_SHARE * Self::TRACKING_FILE / Self::tracking_share(tracking)
    }

    pub fn scroll_size(text: f64, scale: f64) -> f64 {
        (text / scale + Self::WIDTH_SLACK).floor().max(1.0) * scale
    }

    pub fn whole_size(text: f64, scale: f64) -> f64 {
        (text / scale + Self::WIDTH_SLACK).round().max(1.0) * scale
    }

    pub fn shifted_size(text: f64, scale: f64) -> f64 {
        let [part, whole] = Self::SHIFTED_SHARE;
        ((text / scale).round() * part / whole).floor().max(1.0) * scale
    }

    pub fn small_size(text: f64, scale: f64) -> f64 {
        ((text / scale).round() * TitleCase::SMALL_CAPS + Self::WIDTH_SLACK)
            .round()
            .max(1.0)
            * scale
    }

    pub fn underline_drop(thickness: f64) -> f64 {
        (thickness / 3.0 + 0.5).ceil() + 0.5
    }

    pub fn line_end(from_block: f64, scale: f64) -> f64 {
        (from_block / scale + Self::WIDTH_SLACK).floor() * scale
    }

    pub fn block_width(line: f64, freed: f64, pixel: f64) -> f64 {
        ((line - freed.min(pixel)) / pixel + Self::WIDTH_SLACK).floor() + 1.0
    }

    pub fn seated_left(
        &self,
        across: f64,
        middle: f64,
        width: f64,
        (widest, wrap): (f64, f64),
        pixel: f64,
    ) -> f64 {
        let lined = self.align().fraction();
        ((middle / pixel).round() - across * width) * pixel + lined * (widest - wrap)
    }

    pub fn line_gap(heights: [f64; 3], text: f64, pixel: f64, zoom: f64) -> f64 {
        let size = (text / zoom / pixel).round();
        let line: f64 = heights
            .iter()
            .map(|part| (part * size * Self::PIXEL_STEPS).floor() / Self::PIXEL_STEPS)
            .sum();
        line.ceil() * zoom * pixel
    }

    fn scroll_em(text: f64, pixel: f64) -> u32 {
        (text / pixel * Self::SCROLL_POINT).round().max(1.0) as u32
    }

    pub fn scroll_drawn(text: f64, pixel: f64, in_points: bool) -> f64 {
        let raw = Self::scroll_size(text, pixel);
        if in_points {
            f64::from(Self::scroll_em(raw, pixel)) * pixel
        } else {
            raw
        }
    }

    pub fn scroll_metrics_em(drawn: f64, pixel: f64, in_points: bool) -> u32 {
        if in_points {
            (drawn / pixel).round().max(1.0) as u32
        } else {
            Self::scroll_em(drawn, pixel)
        }
    }

    pub fn scroll_gap(screen: u32, pixel: f64) -> f64 {
        (f64::from(screen) + Self::SCROLL_LEAD) * pixel
    }

    pub fn scroll_travel(height: f64, gap: f64, lines: f64) -> f64 {
        gap * ((height / gap + 1e-6).floor() + 1.0) + lines
    }

    pub fn ink(&self) -> [u8; 3] {
        paint(self.style.color.as_deref(), [255, 255, 255])
    }

    pub fn stroke(&self) -> Option<TextStroke> {
        stroke_of(self.style.outline.as_ref(), 0.0, [0, 0, 0])
    }

    pub fn backing(&self) -> Option<([u8; 3], f64)> {
        backing_of(self.style.background.as_ref())
    }

    pub fn shape(&self) -> Option<&TitleShape> {
        self.backing().and(self.style.shape.as_ref())
    }

    pub fn shape_pixels(&self, pivot: [f64; 2], (width, height): (f64, f64)) -> Option<[f64; 4]> {
        let s = self.shape()?;
        let [ox, oy] = s.center.unwrap_or([0.0, 0.0]);
        let across = (s.size[0] * width + Self::BOX_WHOLE).floor();
        let down = (s.size[1] * height + Self::BOX_WHOLE).floor();
        let left = ((pivot[0] + ox) * width - across / 2.0 + 0.5).floor();
        let top = ((pivot[1] + oy) * height - down / 2.0 + 0.5).floor();
        Some([left, top, across, down])
    }

    pub fn shape_past_edge(&self, (width, height): (u32, u32), timeline: u32) -> bool {
        let (w, h) = (f64::from(width), f64::from(height));
        let pivot = self.block(TitlePart::Shape).pivot;
        let Some([left, top, across, down]) = self.shape_pixels(pivot, (w, h)) else {
            return false;
        };
        let ring = self.shape_outline().1 * h / f64::from(timeline.max(1)) / 2.0;
        left - ring < 0.0 || top - ring < 0.0 || left + across + ring > w || top + down + ring > h
    }

    pub fn shape_outline(&self) -> ([u8; 3], f64) {
        let s = self.style.shape.as_ref();
        (
            paint(s.and_then(|s| s.outline_color.as_deref()), [0, 0, 0]),
            s.and_then(|s| s.outline_width).map_or(0.0, f64::from),
        )
    }

    pub fn scale(&self) -> [f64; 2] {
        self.zoom.unwrap_or([1.0, 1.0])
    }

    pub fn turn(&self) -> f64 {
        self.rotation.unwrap_or(0.0)
    }

    pub fn lower_line(&self, timeline_height: u32) -> f64 {
        let lines = crate::rich::lines(&self.text);
        let base = self.text_fraction(timeline_height);
        let size = lines
            .last()
            .map_or(base, |line| crate::rich::largest(line, base));
        size * Self::LINE
    }

    pub fn line(&self) -> TitleLine {
        TitleLine {
            anchor: self.anchor,
            position: self.position,
            position_keys: self.position_keys.clone(),
            position_y: self.position_y.clone(),
            position_handles: self.position_handles.clone(),
            zoom: self.zoom,
            zoom_keys: self.zoom_keys.clone(),
            zoom_y: self.zoom_y.clone(),
            zoom_link: self.zoom_link,
            rotation: self.rotation,
            rotation_keys: self.rotation_keys.clone(),
        }
    }

    pub fn upper_with_lower(&self) -> TitleLine {
        let dropped = |y: f64| crate::clip_effects::rounded(y + Self::UPPER_DROP);
        let [x, y] = self.place();
        TitleLine {
            anchor: None,
            position: Some([x, dropped(y)]),
            position_y: self.position_y.iter().map(|y| dropped(*y)).collect(),
            ..self.line()
        }
    }

    pub fn part_lines(&mut self) {
        if self.upper.is_none() {
            self.upper = Some(self.upper_with_lower());
        }
    }

    pub fn swap_lines(&mut self) {
        let Some(mut u) = self.upper.take() else {
            return;
        };
        std::mem::swap(&mut self.anchor, &mut u.anchor);
        std::mem::swap(&mut self.position, &mut u.position);
        std::mem::swap(&mut self.position_keys, &mut u.position_keys);
        std::mem::swap(&mut self.position_y, &mut u.position_y);
        std::mem::swap(&mut self.position_handles, &mut u.position_handles);
        std::mem::swap(&mut self.zoom, &mut u.zoom);
        std::mem::swap(&mut self.zoom_keys, &mut u.zoom_keys);
        std::mem::swap(&mut self.zoom_y, &mut u.zoom_y);
        std::mem::swap(&mut self.zoom_link, &mut u.zoom_link);
        std::mem::swap(&mut self.rotation, &mut u.rotation);
        std::mem::swap(&mut self.rotation_keys, &mut u.rotation_keys);
        self.upper = Some(u);
    }

    pub fn upper_view(&self) -> Title {
        let mut t = self.clone();
        t.part_lines();
        t.swap_lines();
        let [x, y] = Self::usual_position(self.kind, self.align());
        t.position.get_or_insert([x, y + Self::UPPER_DROP]);
        t
    }

    pub(crate) fn each_line(&mut self, mut change: impl FnMut(&mut Title)) {
        change(self);
        if self.upper.is_some() {
            self.swap_lines();
            change(self);
            self.swap_lines();
        }
    }

    fn block(&self, part: TitlePart) -> TitleBlock {
        let place = self.place();
        TitleBlock {
            part,
            anchor: self.anchor_of(part),
            pivot: if part == TitlePart::Shape && self.kind == TitleKind::Scroll {
                [place[0] + 0.5 - self.align().fraction(), place[1]]
            } else {
                place
            },
            edge: if self.kind == TitleKind::Scroll {
                1.0
            } else {
                place[1]
            },
            zoom: if part == TitlePart::Shape {
                [1.0, 1.0]
            } else {
                self.scale()
            },
            turn: self.turn(),
        }
    }

    pub fn blocks(&self) -> Vec<TitleBlock> {
        let mut out = Vec::new();
        if self.shape().is_some() {
            out.push(self.block(TitlePart::Shape));
        }
        if self.kind != TitleKind::LowerThird {
            out.push(self.block(TitlePart::Whole));
            return out;
        }
        if self.backing().is_some() && self.shape().is_none() {
            out.push(self.block(TitlePart::Backing));
        }
        out.push(self.block(TitlePart::Lower));
        out.push(self.upper_view().block(TitlePart::Upper));
        out
    }

    pub fn block_text(&self, part: TitlePart) -> std::borrow::Cow<'_, str> {
        let lines = crate::rich::lines(&self.text);
        let none = crate::rich::Look::default();
        match part {
            TitlePart::Whole | TitlePart::Backing | TitlePart::Shape => self.sized_text(),
            TitlePart::Lower => lines
                .last()
                .map_or(String::new(), |l| crate::rich::write(l, &none))
                .into(),
            TitlePart::Upper if lines.len() < 2 => "".into(),
            TitlePart::Upper => self
                .usual_upper(&crate::rich::write(&lines[0], &none))
                .into(),
        }
    }

    pub fn label(&self) -> String {
        let text = crate::rich::plain(&self.text);
        let line = text.lines().find(|l| !l.trim().is_empty());
        line.map_or_else(|| "Title".to_string(), |l| l.trim().to_string())
    }
}

impl Hash for Title {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let Title {
            kind,
            align,
            anchor,
            text,
            style,
            position,
            zoom,
            zoom_link,
            rotation,
            upper,
            ..
        } = self;
        (kind, align, anchor, text, style).hash(h);
        pair_bits(*position).hash(h);
        (pair_bits(*zoom), zoom_link, floats_bits(*rotation)).hash(h);
        upper
            .as_ref()
            .map(|u| {
                (
                    u.anchor,
                    pair_bits(u.position),
                    pair_bits(u.zoom),
                    u.zoom_link,
                    floats_bits(u.rotation),
                )
            })
            .hash(h);
    }
}

impl Eq for Title {}

impl Hash for TitleStyle {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let TitleStyle {
            font,
            size,
            size_in_points,
            line_spacing,
            tracking,
            case,
            color,
            outline,
            background,
            shape,
            shadow,
        } = self;
        (
            font,
            floats_bits(*size),
            size_in_points,
            floats_bits(*line_spacing),
            floats_bits(*tracking),
            case,
            color,
            outline,
            background,
            shape,
            shadow,
        )
            .hash(h);
    }
}

impl Eq for TitleStyle {}

impl Hash for TitleShape {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let TitleShape {
            size,
            center,
            corner,
            outline_color,
            outline_width,
        } = self;
        (
            pair_bits(Some(*size)),
            pair_bits(*center),
            floats_bits(*corner),
            outline_color,
            outline_width,
        )
            .hash(h);
    }
}

impl Eq for TitleShape {}

impl Hash for TitleShadow {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let TitleShadow {
            color,
            opacity,
            offset,
            blur,
            off,
        } = self;
        (
            color,
            floats_bits(*opacity),
            pair_bits(*offset),
            floats_bits(*blur),
            off,
        )
            .hash(h);
    }
}

impl Eq for TitleShadow {}
