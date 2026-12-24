use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::*;

/// What a transition does at an edit point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Picture(PictureTransition),
    Audio(AudioTransition),
    Other,
}

/// A transition on an edit point. `transitions` places and writes them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Transition {
    pub id: TransitionId,
    /// The clip before the cut; none for a gap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ClipId>,
    /// The clip after the cut; none for a gap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<ClipId>,
    /// Frames it covers before the cut (OTIO's `in_offset`) and after it
    /// (`out_offset`).
    pub before: i64,
    pub after: i64,
    /// What the transition does at the edit point.
    pub kind: TransitionKind,
    /// Display name shown in the window and answers.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Closed OTIO data from another editor, kept for round-tripping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_otio: Option<Kept>,
}

/// How the pictures of a transition meet.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PictureTransition {
    /// A cross dissolve.
    #[default]
    Dissolve,
    /// A dissolve through `color` (`#rrggbb`, black if left out): the
    /// outgoing picture fades to it, then the incoming picture fades in.
    DipToColor {
        #[serde(default, with = "hex_rgb")]
        #[schemars(with = "String")]
        color: [u8; 3],
    },
    /// An edge wipe: a straight edge crosses the frame, and the incoming
    /// picture shows behind it.
    Wipe {
        #[serde(flatten)]
        wipe: EdgeWipe,
    },
    /// The outgoing picture morphs into the incoming picture, which hides a
    /// jump cut.
    SmoothCut {
        #[serde(default, skip_serializing_if = "SmoothMode::is_better")]
        mode: SmoothMode,
        #[serde(default, skip_serializing_if = "SmoothProcess::is_ai")]
        process: SmoothProcess,
        #[serde(flatten)]
        course: Course,
    },
    /// The incoming picture pushes the outgoing picture out of the frame.
    Push {
        preset: PushPreset,
        #[serde(flatten)]
        motion: Motion,
    },
    /// The incoming picture slides in over the outgoing picture, or with
    /// `out` the outgoing picture slides out over the incoming picture.
    Slide {
        preset: SlidePreset,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        out: bool,
        #[serde(flatten)]
        motion: Motion,
    },
}

/// The way the pictures of a Push go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PushPreset {
    /// The pictures move right: the incoming picture comes in from the left.
    Left,
    /// The pictures move left: the incoming picture comes in from the right.
    Right,
    /// The pictures move up: the incoming picture comes in from the bottom.
    Up,
    /// The pictures move down: the incoming picture comes in from the top.
    Down,
}

/// The edge or the corner that a Slide comes in from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlidePreset {
    /// From the left edge toward the right.
    LeftRight,
    /// From the right edge toward the left.
    RightLeft,
    /// From the bottom edge toward the top.
    BottomUp,
    /// From the top edge toward the bottom.
    TopDown,
    /// From the top-left corner toward the bottom-right.
    TopLeft,
    /// From the bottom-right corner toward the top-left.
    BottomRight,
}

impl PushPreset {
    pub const ALL: [PushPreset; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];
}

impl SlidePreset {
    pub const ALL: [SlidePreset; 6] = [
        Self::LeftRight,
        Self::RightLeft,
        Self::BottomUp,
        Self::TopDown,
        Self::TopLeft,
        Self::BottomRight,
    ];
}

/// The values of a Push or a Slide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Motion {
    /// A band of `color` on the moving edge, as a part of the shorter side
    /// of the frame, from 0 to 0.25.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub border: f64,
    /// The band fades one picture into the other and shows no color.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub feather: bool,
    /// The color of the band, `#rrggbb`. White if left out.
    #[serde(default = "white", with = "hex_rgb", skip_serializing_if = "is_white")]
    #[schemars(with = "String")]
    pub color: [u8; 3],
    /// A blur along the move, from 0 to 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub motion_blur: f64,
    #[serde(flatten)]
    pub course: Course,
}

/// The values of an edge wipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EdgeWipe {
    /// The angle of the edge in degrees, from -360 to 360. At 0 the
    /// incoming picture comes in from the bottom, at 90 from the left, at
    /// 30 from the bottom-left.
    #[serde(default, skip_serializing_if = "is_zero_angle")]
    pub angle: i32,
    /// The keyframes of the angle, in whole degrees, at frames from the
    /// start of the transition, in order and no two on one frame. With
    /// keyframes, `angle` does not play.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub angle_keys: Vec<Keyframe>,
    /// A band of `color` centered on the edge, as a part of the timeline
    /// width, from 0 to 0.25.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub border: f64,
    /// The keyframes of the border, at frames from the start of the
    /// transition, in order and no two on one frame. With keyframes,
    /// `border` does not play.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub border_keys: Vec<Keyframe>,
    /// The band fades the incoming picture into the outgoing picture and
    /// shows no color.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub feather: bool,
    /// The color of the band, `#rrggbb`. White if left out.
    #[serde(default = "white", with = "hex_rgb", skip_serializing_if = "is_white")]
    #[schemars(with = "String")]
    pub color: [u8; 3],
    #[serde(flatten)]
    pub course: Course,
}

impl EdgeWipe {
    pub const PLAIN: EdgeWipe = EdgeWipe {
        angle: 0,
        angle_keys: Vec::new(),
        border: 0.0,
        border_keys: Vec::new(),
        feather: false,
        color: WHITE,
        course: Course::PLAIN,
    };
}

pub const MAX_ANGLE: i32 = 360;

fn is_zero_angle(a: &i32) -> bool {
    *a == 0
}

impl Motion {
    pub const PLAIN: Motion = Motion {
        border: 0.0,
        feather: false,
        color: WHITE,
        motion_blur: 0.0,
        course: Course::PLAIN,
    };
}

/// How a wipe, a Push, a Slide or a Smooth Cut goes from the outgoing
/// picture to the incoming picture over its frames.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Course {
    /// How the transition speeds up and slows down.
    #[serde(default, skip_serializing_if = "MotionEase::is_none")]
    pub ease: MotionEase,
    /// With a `custom` ease, the keys of the transition: from 0, the
    /// outgoing picture, to 1, the incoming picture, at frames from the
    /// start of the transition, in order and no two on one frame. Without
    /// keys, the transition stays at `progress`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curve: Vec<Keyframe>,
    /// With a `custom` ease and no keys, the transition at each frame, from
    /// 0 to 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub progress: f64,
}

impl Course {
    pub const PLAIN: Course = Course {
        ease: MotionEase::None,
        curve: Vec::new(),
        progress: 0.0,
    };
}

/// Which frames a Smooth Cut morphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmoothMode {
    /// The outgoing picture stops at the first frame of the transition, and
    /// the incoming picture at its last frame. The morph goes from one still
    /// to the other.
    Faster,
    /// Both clips play on, as in a cross dissolve, and each frame morphs the
    /// outgoing frame into the incoming frame. Thus the motion of the
    /// subject stays.
    #[default]
    Better,
}

impl SmoothMode {
    pub const ALL: [SmoothMode; 2] = [Self::Faster, Self::Better];

    pub(crate) fn is_better(&self) -> bool {
        *self == Self::Better
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Faster => "Faster",
            Self::Better => "Better",
        }
    }
}

/// How a Smooth Cut makes each frame from the outgoing and the incoming
/// picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmoothProcess {
    /// The AI of the computer that plays or exports: the frame rate
    /// conversion of macOS on macOS, AI Fast (RIFE 4.25) elsewhere.
    #[default]
    Ai,
    /// EMA-VFI on the GPU: slower, and nearer to the real frames. Off on
    /// macOS.
    AiSlow,
    /// The two pictures, mixed by how far the transition is.
    FrameBlend,
}

impl SmoothProcess {
    fn is_ai(&self) -> bool {
        *self == Self::Ai
    }

    pub fn here() -> &'static [SmoothProcess] {
        if Retime::ai_here() == Retime::Macos {
            &[Self::Ai, Self::FrameBlend]
        } else {
            &[Self::Ai, Self::AiSlow, Self::FrameBlend]
        }
    }

    pub fn retime(self) -> Retime {
        match self {
            Self::Ai => Retime::ai_here(),
            Self::AiSlow => Retime::AiSlow,
            Self::FrameBlend => Retime::FrameBlend,
        }
    }

    pub fn title(&self) -> &'static str {
        self.retime().title()
    }
}

impl Default for Motion {
    fn default() -> Self {
        Self::PLAIN
    }
}

pub(crate) const WHITE: [u8; 3] = [255, 255, 255];

pub const MAX_BORDER: f64 = 0.25;

/// A gain curve for an audio cross fade (decision D50).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FadeGain {
    /// Equal power (`sqrt(x)`): +3 dB at the middle.
    #[serde(rename = "plus_3_db")]
    Plus3Db,
    /// Equal gain (`x`): 0 dB at the middle.
    #[default]
    #[serde(rename = "zero_db")]
    ZeroDb,
    /// Dipped (`x^1.5`): -3 dB at the middle.
    #[serde(rename = "minus_3_db")]
    Minus3Db,
}

impl FadeGain {
    pub const ALL: [Self; 3] = [Self::Plus3Db, Self::Minus3Db, Self::ZeroDb];
    pub const CHOICES: [Self; 3] = [Self::ZeroDb, Self::Plus3Db, Self::Minus3Db];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Plus3Db => "+3 dB",
            Self::ZeroDb => "0 dB",
            Self::Minus3Db => "-3 dB",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Plus3Db => "Cross Fade +3 dB",
            Self::ZeroDb => "Cross Fade 0 dB",
            Self::Minus3Db => "Cross Fade -3 dB",
        }
    }

    pub const fn render_curve(self) -> crate::fades::Curve {
        match self {
            Self::Plus3Db => crate::fades::Curve::Plus3Db,
            Self::ZeroDb => crate::fades::Curve::ZeroDb,
            Self::Minus3Db => crate::fades::Curve::Minus3Db,
        }
    }
}

/// How the sounds of an audio transition cross fade (decision D50).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AudioTransition {
    /// A cross fade whose preset curve is `curve` (`plus_3_db`, `zero_db` or
    /// `minus_3_db`). `fade_in` and `fade_out` override the incoming and
    /// outgoing curves independently; left out, each follows `curve`.
    CrossFade {
        #[serde(default)]
        curve: FadeGain,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fade_in: Option<FadeGain>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fade_out: Option<FadeGain>,
    },
}

impl Default for AudioTransition {
    fn default() -> Self {
        Self::cross_fade(FadeGain::ZeroDb)
    }
}

impl AudioTransition {
    pub const fn cross_fade(curve: FadeGain) -> Self {
        Self::CrossFade {
            curve,
            fade_in: None,
            fade_out: None,
        }
    }

    pub const fn curve(self) -> FadeGain {
        match self {
            Self::CrossFade { curve, .. } => curve,
        }
    }

    pub const fn in_curve(self) -> FadeGain {
        match self {
            Self::CrossFade { curve, fade_in, .. } => match fade_in {
                Some(g) => g,
                None => curve,
            },
        }
    }

    pub const fn out_curve(self) -> FadeGain {
        match self {
            Self::CrossFade {
                curve, fade_out, ..
            } => match fade_out {
                Some(g) => g,
                None => curve,
            },
        }
    }

    pub const fn with_fade_in(self, gain: FadeGain) -> Self {
        let Self::CrossFade {
            curve, fade_out, ..
        } = self;
        Self::CrossFade {
            curve,
            fade_in: Some(gain),
            fade_out,
        }
        .normalized()
    }

    pub const fn with_fade_out(self, gain: FadeGain) -> Self {
        let Self::CrossFade { curve, fade_in, .. } = self;
        Self::CrossFade {
            curve,
            fade_in,
            fade_out: Some(gain),
        }
        .normalized()
    }

    pub const fn normalized(self) -> Self {
        const fn same(a: FadeGain, b: FadeGain) -> bool {
            matches!(
                (a, b),
                (FadeGain::Plus3Db, FadeGain::Plus3Db)
                    | (FadeGain::ZeroDb, FadeGain::ZeroDb)
                    | (FadeGain::Minus3Db, FadeGain::Minus3Db)
            )
        }
        let Self::CrossFade {
            curve,
            fade_in,
            fade_out,
        } = self;
        Self::CrossFade {
            curve,
            fade_in: match fade_in {
                Some(g) if !same(g, curve) => Some(g),
                _ => None,
            },
            fade_out: match fade_out {
                Some(g) if !same(g, curve) => Some(g),
                _ => None,
            },
        }
    }

    pub const fn title(self) -> &'static str {
        self.curve().title()
    }
}

/// How a wipe, a Push, a Slide or a Smooth Cut goes over its frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MotionEase {
    /// At one speed.
    #[default]
    None,
    /// Slow at the start.
    In,
    /// Slow at the end.
    Out,
    /// Slow at the start and at the end.
    InOut,
    /// As the keys of `curve` give.
    Custom,
}

impl MotionEase {
    pub const ALL: [MotionEase; 5] = [Self::None, Self::In, Self::Out, Self::InOut, Self::Custom];

    pub(crate) fn is_none(&self) -> bool {
        *self == Self::None
    }
}

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

impl PictureTransition {
    pub fn is_dissolve(&self) -> bool {
        matches!(self, Self::Dissolve)
    }

    pub const fn title(&self) -> &'static str {
        match self {
            Self::Dissolve => "Cross Dissolve",
            Self::DipToColor { .. } => "Dip To Color Dissolve",
            Self::Wipe { .. } => "Edge Wipe",
            Self::SmoothCut { .. } => "Smooth Cut",
            Self::Push { .. } => "Push",
            Self::Slide { .. } => "Slide",
        }
    }

    pub fn motion(&self) -> Option<&Motion> {
        match self {
            Self::Push { motion, .. } | Self::Slide { motion, .. } => Some(motion),
            _ => None,
        }
    }

    pub fn motion_mut(&mut self) -> Option<&mut Motion> {
        match self {
            Self::Push { motion, .. } | Self::Slide { motion, .. } => Some(motion),
            _ => None,
        }
    }

    pub fn course(&self) -> Option<&Course> {
        match self {
            Self::SmoothCut { course, .. }
            | Self::Wipe {
                wipe: EdgeWipe { course, .. },
            } => Some(course),
            k => k.motion().map(|m| &m.course),
        }
    }

    pub fn course_mut(&mut self) -> Option<&mut Course> {
        match self {
            Self::SmoothCut { course, .. }
            | Self::Wipe {
                wipe: EdgeWipe { course, .. },
            } => Some(course),
            k => k.motion_mut().map(|m| &mut m.course),
        }
    }
}
