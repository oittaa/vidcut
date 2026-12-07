use std::ops::RangeInclusive;
use std::time::Instant;

use eframe::egui::{self, Align, Layout, RichText, vec2};
use egui_phosphor::regular::{
    ARROW_CLOCKWISE, ARROW_COUNTER_CLOCKWISE, ARROW_DOWN, ARROW_LINE_LEFT, ARROW_LINE_RIGHT,
    ARROW_UP, ARROWS_LEFT_RIGHT, CARET_DOWN, CARET_LEFT, CARET_LINE_LEFT, CARET_LINE_RIGHT,
    CARET_RIGHT, CHECK, DIAMOND, FLIP_HORIZONTAL, FLIP_VERTICAL, LINK_SIMPLE, LINK_SIMPLE_BREAK,
    LOCK_SIMPLE, LOCK_SIMPLE_OPEN, STOP, TRASH,
};
use serde_json::{Value, json};
use vidcut_core::color_spaces::Light;
use vidcut_core::composition::Corner;
use vidcut_core::effect_keys::Keyed;
use vidcut_core::generators::{Axis, CENTER};
use vidcut_core::keyframes::PictureValue;
use vidcut_core::model::{
    AdaptiveMode, Appearance, ApplyMode, Background, BackgroundFill, BlendMode, Blur, BlurClipping,
    BlurFilter, Border, BorderLevel, CellShape, CircleShape, Clip, ClipRetime, ClipScaling,
    ColorSpaceTransform, ColorType, CompositeMode, Composition, Connect, DaySky, DynamicZoom, Ease,
    EbuLevel, Effect, EffectKind, EffectMask, EffectMaskShape, EffectType, EffectValue, FastNoise,
    FillMethod, FilmGrain, FilterMethod, FindModel, FindValues, FitCharacters, GaussianBlur,
    Generator, Glow, GlowAlpha, GlowFraming, GlowOutput, Gradient, GradientRepeat, GradientStop,
    GradientType, GrainComposite, GrainPreset, ImageEdges, ImageSampling, InterpolationSpace,
    JoinStyle, Keyframe, Mandelbrot, MandelbrotGradient, MappingLevel, MappingType, Mask,
    MaskChannel, Merge, MergeEdges, MergeOperator, MosaicBlur, Node, NoiseColoring, NumberConnect,
    NumberOutput, PaintMode, PathCenter, PathFollow, Pattern, PatternChannel, PatternKind, Picture,
    PictureTool, PivotType, Plasma, PlasmaOperation, PointOutput, Project, ReferenceTime, Retime,
    RotationOrder, ShadingElement, ShadingMapping, Sharpen, SortBy, Speed, SubPixel, Subject,
    TextLayout, TextPlus, Tool, ToolType, TrackKind, Tracker, TrackerMerge, TrackerOperation,
    TransformGamma, TransformGamutMapping, TransformSpace, TransformToneMapping, Upscaler,
    Vignette, VignetteMode, VignetteShape, WindowMethod, ZoomBox,
};
use vidcut_core::ops::motion::{PathOption, available_paths};
use vidcut_core::ops::picture::{cleared, effect_checked, has_picture};
use vidcut_core::place::{crop_unit, mapped};
use vidcut_core::time::TimeSpec;
use vidcut_core::validate::{GAIN, PAN};

use super::dialog;
use super::isolation::{Isolate, heard};
use super::placing::{Overlay, changed, ease_label, mode_label, target};
use super::theme;
use super::timeline::SpeedDialog;
use super::timeline::tools::landing;
use super::viewer::timecode_input;
use super::workspace::{Workspace, dim};
use crate::live::PlayerId;

const SAME: f64 = 1e-9;
const FIELD_WIDTH: f32 = 76.0;
const TEXT_SIZE_SPEED: f64 = 0.0005;
const NAME_WIDTH: f32 = 140.0;
const BLUR_SIZE: [f64; 2] = [1.3, 1.3];
const BETTER_SIDE: u32 = 1920;
const FIND_SAME: f64 = 1e-6;
const FIND_VALUES: [(&str, &str, &str); 7] = [
    (
        "Search Picture Size (px)",
        "The model looks at the picture scaled to this size.",
        "Larger finds smaller things and takes much longer.",
    ),
    (
        "Min Score To Start (0-1)",
        "How sure the model must be to start following a thing.",
        "Lower finds more things, and more wrong ones.",
    ),
    (
        "Min Score To Follow (0-1)",
        "How sure the model must be on the other frames.",
        "Lower follows a thing through blur, turns and its first frames.",
    ),
    (
        "Min Box Overlap (0-1)",
        "How much a box must overlap the box of the frame before.",
        "Lower follows faster things, and can mix up neighbors.",
    ),
    (
        "Max Time Hidden (s)",
        "A thing hidden for longer than this counts as a new thing.",
        "Longer follows a thing behind trees and people.",
    ),
    (
        "Min Time Followed (s)",
        "A thing followed for less time than this is dropped.",
        "Longer removes more wrong finds, and more short ones.",
    ),
    (
        "Min Share Of Frames Seen (0-1)",
        "The share of its frames on which a thing must be seen.",
        "Higher removes things that flicker on and off.",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Zoom,
    ZoomX,
    ZoomY,
    LinkedZoomY,
    X,
    Y,
    Rotation,
    AnchorX,
    AnchorY,
    Pitch,
    Yaw,
    Left,
    Right,
    Top,
    Bottom,
    Softness,
    Opacity,
    StartZoom,
    StartX,
    StartY,
    EndZoom,
    EndX,
    EndY,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Picture(Field),
    Effect(usize, Knob),
    Node(usize, EffectValue, usize),
    Part(usize, Part, EffectValue, usize),
    Center(Axis),
    Volume,
    Pan,
    Speed,
    Rate,
    Length,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Element(u8),
    Pattern(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Knob {
    Gaussian(GaussianKnob),
    Mosaic(MosaicKnob),
    Glow(GlowKnob),
    Grain(GrainKnob),
    Vignette(VignetteKnob),
    Sharpen(SharpenKnob),
    Transform(TransformKnob),
    Blend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum GrainKnob {
    Opacity,
    Texture,
    Size,
    Aspect,
    Strength,
    Offset,
    Symmetry,
    Softness,
    Saturation,
    Detail,
    Gain(usize),
    Tone(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum GlowKnob {
    Threshold,
    AlphaThreshold,
    Spread,
    Ratio,
    Relative(usize),
    Gain,
    Gamma,
    Saturation,
    Filter(usize),
    SecondGain,
    SecondSpread,
    SecondColor(usize),
    Strength,
    Detail,
    Scale,
    NoiseRatio,
    Evolution,
    Seethe,
    Opacity,
    Recovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum GaussianKnob {
    Strength,
    HorizontalStrength,
    VerticalStrength,
    Horizontal(usize),
    Vertical(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum MosaicKnob {
    Frequency,
    Smooth,
    Aliasing,
    XOffset,
    YOffset,
    Aspect,
    PositionX,
    PositionY,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum VignetteKnob {
    Size,
    Rotation,
    Anamorphism,
    CenterX,
    CenterY,
    Softness,
    Transparency,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SharpenKnob {
    Amount,
    Size,
    Fine,
    Medium,
    Large,
    Chroma,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TransformKnob {
    MaxInput,
    MaxOutput,
    Adaptation,
    SatRolloffStart,
    SatRolloffLimit,
    SaturationKnee,
    SaturationMax,
}

struct Dial {
    label: &'static str,
    usual: f64,
    range: RangeInclusive<f64>,
    speed: f64,
}

const CHANNELS: [&str; 4] = ["Red", "Green", "Blue", "Alpha"];

const fn pair((low, high): (f64, f64)) -> RangeInclusive<f64> {
    low..=high
}

impl GaussianKnob {
    fn dial(self) -> Dial {
        let channel = |c: usize| Dial {
            label: CHANNELS[c],
            usual: 1.0,
            range: 0.0..=2.0,
            speed: 0.01,
        };
        let strength = |label| Dial {
            label,
            usual: GaussianBlur::STRENGTH,
            range: 0.0..=1.0,
            speed: 0.005,
        };
        match self {
            Self::Strength => strength("Strength"),
            Self::HorizontalStrength => strength("Horizontal Strength"),
            Self::VerticalStrength => strength("Vertical Strength"),
            Self::Horizontal(c) | Self::Vertical(c) => channel(c),
        }
    }

    fn read(self, g: &GaussianBlur) -> f64 {
        match self {
            Self::Strength | Self::HorizontalStrength => g.across(),
            Self::VerticalStrength => g.vertical_strength.unwrap_or(GaussianBlur::STRENGTH),
            Self::Horizontal(c) => g.across_channels()[c],
            Self::Vertical(c) => g.down_channels()[c],
        }
    }

    fn put(self, g: &mut GaussianBlur, v: f64) {
        match self {
            Self::Strength | Self::HorizontalStrength => g.strength = Some(v),
            Self::VerticalStrength => g.vertical_strength = Some(v),
            Self::Horizontal(c) => {
                let mut a = g.across_channels();
                a[c] = v;
                g.horizontal_channels = Some(a);
            }
            Self::Vertical(c) => {
                let mut a = g.down_channels();
                a[c] = v;
                g.vertical_channels = Some(a);
            }
        }
    }

    fn param(self, g: &GaussianBlur) -> (&'static str, Value) {
        match self {
            Self::Strength | Self::HorizontalStrength => ("strength", json!(g.across())),
            Self::VerticalStrength => ("vertical_strength", json!(self.read(g))),
            Self::Horizontal(_) => ("horizontal_channels", json!(g.across_channels())),
            Self::Vertical(_) => ("vertical_channels", json!(g.down_channels())),
        }
    }
}

impl MosaicKnob {
    fn dial(self) -> Dial {
        let dial = |label, usual, range, speed| Dial {
            label,
            usual,
            range,
            speed,
        };
        let offsets = pair(MosaicBlur::OFFSETS);
        let anywhere = pair(MosaicBlur::PLACES);
        match self {
            Self::Frequency => dial(
                "Pixel Frequency",
                MosaicBlur::FREQUENCY,
                pair(MosaicBlur::FREQUENCIES),
                0.5,
            ),
            Self::Smooth => dial("Smooth Strength", 0.0, pair(MosaicBlur::SMOOTHS), 0.005),
            Self::Aliasing => dial(
                "Aliasing",
                MosaicBlur::ALIASING,
                pair(MosaicBlur::ALIASINGS),
                0.005,
            ),
            Self::XOffset => dial("X Offset", 0.0, offsets, 0.005),
            Self::YOffset => dial("Y Offset", 0.0, offsets, 0.005),
            Self::Aspect => dial(
                "Aspect",
                MosaicBlur::STRETCH,
                pair(MosaicBlur::STRETCHES),
                0.005,
            ),
            Self::PositionX => dial("Position X", MosaicBlur::MIDDLE[0], anywhere, 0.001),
            Self::PositionY => dial("Position Y", MosaicBlur::MIDDLE[1], anywhere, 0.001),
        }
    }

    fn read(self, m: &MosaicBlur) -> f64 {
        match self {
            Self::Frequency => m.frequency(),
            Self::Smooth => m.smooth(),
            Self::Aliasing => m.box_size(),
            Self::XOffset => m.offsets()[0],
            Self::YOffset => m.offsets()[1],
            Self::Aspect => m.stretch(),
            Self::PositionX => m.place()[0],
            Self::PositionY => m.place()[1],
        }
    }

    fn put(self, m: &mut MosaicBlur, v: f64) {
        match self {
            Self::Frequency => m.pixel_frequency = Some(v),
            Self::Smooth => m.smooth_strength = Some(v),
            Self::Aliasing => m.aliasing = Some(v),
            Self::XOffset => m.x_offset = Some(v),
            Self::YOffset => m.y_offset = Some(v),
            Self::Aspect => m.aspect = Some(v),
            Self::PositionX => m.position = Some([v, m.place()[1]]),
            Self::PositionY => m.position = Some([m.place()[0], v]),
        }
    }

    fn param(self, m: &MosaicBlur) -> (&'static str, Value) {
        match self {
            Self::Frequency => ("pixel_frequency", json!(m.frequency())),
            Self::Smooth => ("smooth_strength", json!(m.smooth())),
            Self::Aliasing => ("aliasing", json!(m.box_size())),
            Self::XOffset => ("x_offset", json!(m.offsets()[0])),
            Self::YOffset => ("y_offset", json!(m.offsets()[1])),
            Self::Aspect => ("aspect", json!(m.stretch())),
            Self::PositionX | Self::PositionY => ("position", json!(m.place())),
        }
    }
}

impl GlowKnob {
    fn dial(self) -> Dial {
        let dial = |label, usual, range, speed| Dial {
            label,
            usual,
            range,
            speed,
        };
        let unit = pair(Glow::UNIT);
        let gains = pair(Glow::GAINS);
        let spreads = pair(Glow::SPREADS);
        let colors = pair(Glow::COLORS);
        match self {
            Self::Threshold => dial("Shine Threshold", Glow::THRESHOLD, unit, 0.005),
            Self::AlphaThreshold => {
                dial("Alpha Level Threshold", Glow::ALPHA_THRESHOLD, unit, 0.005)
            }
            Self::Spread => dial("Spread", Glow::SPREAD, spreads, 0.005),
            Self::Ratio => dial("H vs V Ratio", 0.0, pair(Glow::RATIOS), 0.005),
            Self::Relative(c) => dial(CHANNELS[c], 1.0, pair(Glow::RELATIVES), 0.005),
            Self::Gain => dial("Gain", Glow::GAIN, gains, 0.005),
            Self::Gamma => dial("Gamma", 1.0, pair(Glow::GAMMAS), 0.005),
            Self::Saturation => dial("Saturation", 1.0, pair(Glow::SATURATIONS), 0.005),
            Self::Filter(c) | Self::SecondColor(c) => dial(CHANNELS[c], 1.0, colors, 0.005),
            Self::SecondGain => dial("Gain", Glow::SECONDARY_GAIN, gains, 0.005),
            Self::SecondSpread => dial("Spread", Glow::SECONDARY_SPREAD, spreads, 0.005),
            Self::Strength => dial("Strength", Glow::STRENGTH, pair(Glow::STRENGTHS), 0.005),
            Self::Detail => dial("Detail", Glow::DETAIL, unit, 0.005),
            Self::Scale => dial("Scale", Glow::SCALE, pair(Glow::SCALES), 0.005),
            Self::NoiseRatio => dial("H vs V Ratio", 0.0, pair(Glow::NOISE_RATIOS), 0.005),
            Self::Evolution => dial("Evolution", 0.0, pair(Glow::EVOLUTIONS), 0.005),
            Self::Seethe => dial("Seethe", Glow::SEETHE, pair(Glow::SEETHES), 0.005),
            Self::Opacity => dial("Opacity", 1.0, unit, 0.005),
            Self::Recovery => dial("Source Recovery", 0.0, pair(Glow::RECOVERIES), 0.005),
        }
    }

    fn read(self, g: &Glow) -> f64 {
        match self {
            Self::Threshold => g.shine(),
            Self::AlphaThreshold => g.alpha_shine(),
            Self::Spread => g.wide(),
            Self::Ratio => g.ratio(),
            Self::Relative(c) => g.relative()[c],
            Self::Gain => g.bright(),
            Self::Gamma => g.curve(),
            Self::Saturation => g.colorful(),
            Self::Filter(c) => g.filter()[c],
            Self::SecondGain => g.second_bright(),
            Self::SecondSpread => g.second_wide(),
            Self::SecondColor(c) => g.second_color()[c],
            Self::Strength => g.noise_strength(),
            Self::Detail => g.noise_detail(),
            Self::Scale => g.noise_scale(),
            Self::NoiseRatio => g.noise_ratio(),
            Self::Evolution => g.noise_evolution(),
            Self::Seethe => g.noise_seethe(),
            Self::Opacity => g.shown(),
            Self::Recovery => g.recovers(),
        }
    }

    fn put(self, g: &mut Glow, v: f64) {
        let with = |mut all: [f64; 3], c: usize| {
            all[c] = v;
            Some(all)
        };
        match self {
            Self::Threshold => g.threshold = Some(v),
            Self::AlphaThreshold => g.alpha_threshold = Some(v),
            Self::Spread => g.spread = Some(v),
            Self::Ratio => g.hv_ratio = Some(v),
            Self::Relative(c) => g.relative_spread = with(g.relative(), c),
            Self::Gain => g.gain = Some(v),
            Self::Gamma => g.gamma = Some(v),
            Self::Saturation => g.saturation = Some(v),
            Self::Filter(c) => g.color_filter = with(g.filter(), c),
            Self::SecondGain => g.secondary_gain = Some(v),
            Self::SecondSpread => g.secondary_spread = Some(v),
            Self::SecondColor(c) => g.secondary_color = with(g.second_color(), c),
            Self::Strength => g.atmosphere_strength = Some(v),
            Self::Detail => g.atmosphere_detail = Some(v),
            Self::Scale => g.atmosphere_scale = Some(v),
            Self::NoiseRatio => g.atmosphere_ratio = Some(v),
            Self::Evolution => g.atmosphere_evolution = Some(v),
            Self::Seethe => g.atmosphere_seethe = Some(v),
            Self::Opacity => g.opacity = Some(v),
            Self::Recovery => g.recovery = Some(v),
        }
    }

    fn param(self, g: &Glow) -> (&'static str, Value) {
        match self {
            Self::Threshold => ("threshold", json!(g.shine())),
            Self::AlphaThreshold => ("alpha_threshold", json!(g.alpha_shine())),
            Self::Spread => ("spread", json!(g.wide())),
            Self::Ratio => ("hv_ratio", json!(g.ratio())),
            Self::Relative(_) => ("relative_spread", json!(g.relative())),
            Self::Gain => ("gain", json!(g.bright())),
            Self::Gamma => ("gamma", json!(g.curve())),
            Self::Saturation => ("saturation", json!(g.colorful())),
            Self::Filter(_) => ("color_filter", json!(g.filter())),
            Self::SecondGain => ("secondary_gain", json!(g.second_bright())),
            Self::SecondSpread => ("secondary_spread", json!(g.second_wide())),
            Self::SecondColor(_) => ("secondary_color", json!(g.second_color())),
            Self::Strength => ("atmosphere_strength", json!(g.noise_strength())),
            Self::Detail => ("atmosphere_detail", json!(g.noise_detail())),
            Self::Scale => ("atmosphere_scale", json!(g.noise_scale())),
            Self::NoiseRatio => ("atmosphere_ratio", json!(g.noise_ratio())),
            Self::Evolution => ("atmosphere_evolution", json!(g.noise_evolution())),
            Self::Seethe => ("atmosphere_seethe", json!(g.noise_seethe())),
            Self::Opacity => ("opacity", json!(g.shown())),
            Self::Recovery => ("recovery", json!(g.recovers())),
        }
    }
}

const TONES: [&str; 3] = ["Shadows", "Midtones", "Highlights"];

impl GrainKnob {
    fn dial(self) -> Dial {
        let dial = |label, usual, range, speed| Dial {
            label,
            usual,
            range,
            speed,
        };
        let unit = pair(FilmGrain::UNIT);
        match self {
            Self::Opacity => dial("Opacity", FilmGrain::OPACITY, unit, 0.005),
            Self::Texture => dial("Texture", FilmGrain::TEXTURE, unit, 0.005),
            Self::Size => dial("Grain Size", FilmGrain::SIZE, unit, 0.005),
            Self::Aspect => dial("Grain Aspect Ratio", 1.0, pair(FilmGrain::ASPECTS), 0.005),
            Self::Strength => dial("Grain Strength", FilmGrain::STRENGTH, unit, 0.005),
            Self::Offset => dial("Offset", FilmGrain::OFFSET, unit, 0.005),
            Self::Symmetry => dial("Symmetry", FilmGrain::SYMMETRY, unit, 0.005),
            Self::Softness => dial("Softness", FilmGrain::SOFTNESS, unit, 0.005),
            Self::Saturation => dial("Saturation", 0.0, unit, 0.005),
            Self::Detail => dial("Detail Loss", 0.0, pair(FilmGrain::DETAILS), 0.005),
            Self::Gain(c) => dial(CHANNELS[c], 1.0, pair(FilmGrain::GAINS), 0.005),
            Self::Tone(t) => dial(TONES[t], FilmGrain::TONE, unit, 0.005),
        }
    }

    fn read(self, g: &FilmGrain) -> f64 {
        match self {
            Self::Opacity => g.shown(),
            Self::Texture => g.rough(),
            Self::Size => g.large(),
            Self::Aspect => g.stretch(),
            Self::Strength => g.strong(),
            Self::Offset => g.middle(),
            Self::Symmetry => g.lean(),
            Self::Softness => g.soft(),
            Self::Saturation => g.colorful(),
            Self::Detail => g.lost(),
            Self::Gain(c) => g.gains()[c],
            Self::Tone(t) => g.tones()[t],
        }
    }

    fn put(self, g: &mut FilmGrain, v: f64) {
        match self {
            Self::Opacity => g.opacity = Some(v),
            Self::Texture => g.texture = Some(v),
            Self::Size => g.grain_size = Some(v),
            Self::Aspect => g.grain_aspect = Some(v),
            Self::Strength => g.grain_strength = Some(v),
            Self::Offset => g.offset = Some(v),
            Self::Symmetry => g.symmetry = Some(v),
            Self::Softness => g.softness = Some(v),
            Self::Saturation => g.saturation = Some(v),
            Self::Detail => g.detail_loss = Some(v),
            Self::Gain(c) => {
                let mut all = g.gains();
                all[c] = v;
                g.channel_gains = Some(all);
            }
            Self::Tone(0) => g.shadows = Some(v),
            Self::Tone(1) => g.midtones = Some(v),
            Self::Tone(_) => g.highlights = Some(v),
        }
    }

    fn param(self, g: &FilmGrain) -> (&'static str, Value) {
        match self {
            Self::Opacity => ("opacity", json!(g.shown())),
            Self::Texture => ("texture", json!(g.rough())),
            Self::Size => ("grain_size", json!(g.large())),
            Self::Aspect => ("grain_aspect", json!(g.stretch())),
            Self::Strength => ("grain_strength", json!(g.strong())),
            Self::Offset => ("offset", json!(g.middle())),
            Self::Symmetry => ("symmetry", json!(g.lean())),
            Self::Softness => ("softness", json!(g.soft())),
            Self::Saturation => ("saturation", json!(g.colorful())),
            Self::Detail => ("detail_loss", json!(g.lost())),
            Self::Gain(_) => ("channel_gains", json!(g.gains())),
            Self::Tone(0) => ("shadows", json!(g.tones()[0])),
            Self::Tone(1) => ("midtones", json!(g.tones()[1])),
            Self::Tone(_) => ("highlights", json!(g.tones()[2])),
        }
    }
}

impl VignetteKnob {
    fn dial(self) -> Dial {
        let dial = |label, usual, range, speed| Dial {
            label,
            usual,
            range,
            speed,
        };
        let anywhere = pair(Vignette::PLACES);
        let share = pair(Vignette::SHARES);
        match self {
            Self::Size => dial("Size", Vignette::SIZE, pair(Vignette::SIZES), 0.005),
            Self::Rotation => dial("Rotation", 0.0, pair(Vignette::TURNS), 0.5),
            Self::Anamorphism => dial(
                "Anamorphism",
                Vignette::STRETCH,
                pair(Vignette::STRETCHES),
                0.005,
            ),
            Self::CenterX => dial("Center X", Vignette::MIDDLE[0], anywhere, 0.001),
            Self::CenterY => dial("Center Y", Vignette::MIDDLE[1], anywhere, 0.001),
            Self::Softness => dial("Softness", Vignette::SOFTNESS, share, 0.005),
            Self::Transparency => dial("Transparency", 0.0, share, 0.005),
        }
    }

    fn read(self, v: &Vignette) -> f64 {
        match self {
            Self::Size => v.large(),
            Self::Rotation => v.turn(),
            Self::Anamorphism => v.stretch(),
            Self::CenterX => v.middle()[0],
            Self::CenterY => v.middle()[1],
            Self::Softness => v.soft(),
            Self::Transparency => v.through(),
        }
    }

    fn put(self, v: &mut Vignette, to: f64) {
        match self {
            Self::Size => v.size = Some(to),
            Self::Rotation => v.rotation = Some(to),
            Self::Anamorphism => v.anamorphism = Some(to),
            Self::CenterX => v.center = Some([to, v.middle()[1]]),
            Self::CenterY => v.center = Some([v.middle()[0], to]),
            Self::Softness => v.softness = Some(to),
            Self::Transparency => v.transparency = Some(to),
        }
    }

    fn param(self, v: &Vignette) -> (&'static str, Value) {
        match self {
            Self::Size => ("size", json!(v.large())),
            Self::Rotation => ("rotation", json!(v.turn())),
            Self::Anamorphism => ("anamorphism", json!(v.stretch())),
            Self::CenterX | Self::CenterY => ("center", json!(v.middle())),
            Self::Softness => ("softness", json!(v.soft())),
            Self::Transparency => ("transparency", json!(v.through())),
        }
    }
}

impl SharpenKnob {
    fn dial(self) -> Dial {
        let gain = |label, usual| Dial {
            label,
            usual,
            range: pair(Sharpen::GAINS),
            speed: 0.01,
        };
        match self {
            Self::Amount => gain("Sharpen Amount", Sharpen::AMOUNT),
            Self::Size => Dial {
                label: "Fine Detail Size",
                usual: Sharpen::SIZE,
                range: pair(Sharpen::SIZES),
                speed: 0.0005,
            },
            Self::Fine => gain("Fine Details", Sharpen::GAIN),
            Self::Medium => gain("Medium Details", Sharpen::GAIN),
            Self::Large => gain("Large Details", Sharpen::GAIN),
            Self::Chroma => gain("Sharpen Chroma", Sharpen::GAIN),
        }
    }

    fn read(self, s: &Sharpen) -> f64 {
        match self {
            Self::Amount => s.amount(),
            Self::Size => s.size(),
            Self::Fine => s.fine(),
            Self::Medium => s.medium(),
            Self::Large => s.large(),
            Self::Chroma => s.chroma(),
        }
    }

    fn put(self, s: &mut Sharpen, to: f64) {
        match self {
            Self::Amount => s.sharpen_amount = Some(to),
            Self::Size => s.fine_detail_size = Some(to),
            Self::Fine => s.fine_details = Some(to),
            Self::Medium => s.medium_details = Some(to),
            Self::Large => s.large_details = Some(to),
            Self::Chroma => s.sharpen_chroma = Some(to),
        }
    }

    fn param(self, s: &Sharpen) -> (&'static str, Value) {
        match self {
            Self::Amount => ("sharpen_amount", json!(s.amount())),
            Self::Size => ("fine_detail_size", json!(s.size())),
            Self::Fine => ("fine_details", json!(s.fine())),
            Self::Medium => ("medium_details", json!(s.medium())),
            Self::Large => ("large_details", json!(s.large())),
            Self::Chroma => ("sharpen_chroma", json!(s.chroma())),
        }
    }
}

impl TransformKnob {
    fn dial(self) -> Dial {
        match self {
            Self::MaxInput => Dial {
                label: "Max. Input",
                usual: ColorSpaceTransform::MAX_INPUT,
                range: pair(ColorSpaceTransform::MAX_INPUTS),
                speed: 1.0,
            },
            Self::MaxOutput => Dial {
                label: "Max. Output",
                usual: ColorSpaceTransform::MAX_OUTPUT,
                range: pair(ColorSpaceTransform::MAX_OUTPUTS),
                speed: 1.0,
            },
            Self::Adaptation => Dial {
                label: "Adaptation",
                usual: ColorSpaceTransform::ADAPTATION,
                range: pair(ColorSpaceTransform::ADAPTATIONS),
                speed: 0.1,
            },
            Self::SatRolloffStart => Dial {
                label: "Sat. Rolloff Start",
                usual: ColorSpaceTransform::SAT_ROLLOFF_START,
                range: pair(ColorSpaceTransform::SAT_ROLLOFF_STARTS),
                speed: 1.0,
            },
            Self::SatRolloffLimit => Dial {
                label: "Sat. Rolloff Limit",
                usual: ColorSpaceTransform::SAT_ROLLOFF_LIMIT,
                range: pair(ColorSpaceTransform::SAT_ROLLOFF_LIMITS),
                speed: 10.0,
            },
            Self::SaturationKnee => Dial {
                label: "Saturation Knee",
                usual: ColorSpaceTransform::SATURATION_KNEE,
                range: pair(ColorSpaceTransform::SATURATION_KNEES),
                speed: 0.005,
            },
            Self::SaturationMax => Dial {
                label: "Saturation Max.",
                usual: ColorSpaceTransform::SATURATION_MAX,
                range: pair(ColorSpaceTransform::SATURATION_MAXES),
                speed: 0.005,
            },
        }
    }

    fn read(self, t: &ColorSpaceTransform) -> f64 {
        match self {
            Self::MaxInput => t.max_in_nits(),
            Self::MaxOutput => t.max_nits(),
            Self::Adaptation => t.adapt(),
            Self::SatRolloffStart => t.rolloff_start(),
            Self::SatRolloffLimit => t.rolloff_limit(),
            Self::SaturationKnee => t.sat_knee(),
            Self::SaturationMax => t.sat_max(),
        }
    }

    fn put(self, t: &mut ColorSpaceTransform, to: f64) {
        match self {
            Self::MaxInput => t.max_input = Some(to),
            Self::MaxOutput => t.max_output = Some(to),
            Self::Adaptation => t.adaptation = Some(to),
            Self::SatRolloffStart => t.sat_rolloff_start = Some(to),
            Self::SatRolloffLimit => t.sat_rolloff_limit = Some(to),
            Self::SaturationKnee => t.saturation_knee = Some(to),
            Self::SaturationMax => t.saturation_max = Some(to),
        }
    }

    fn param(self, t: &ColorSpaceTransform) -> (&'static str, Value) {
        match self {
            Self::MaxInput => ("max_input", json!(t.max_in_nits())),
            Self::MaxOutput => ("max_output", json!(t.max_nits())),
            Self::Adaptation => ("adaptation", json!(t.adapt())),
            Self::SatRolloffStart => ("sat_rolloff_start", json!(t.rolloff_start())),
            Self::SatRolloffLimit => ("sat_rolloff_limit", json!(t.rolloff_limit())),
            Self::SaturationKnee => ("saturation_knee", json!(t.sat_knee())),
            Self::SaturationMax => ("saturation_max", json!(t.sat_max())),
        }
    }
}

impl Knob {
    fn dial(self) -> Dial {
        match self {
            Knob::Gaussian(k) => k.dial(),
            Knob::Mosaic(k) => k.dial(),
            Knob::Glow(k) => k.dial(),
            Knob::Grain(k) => k.dial(),
            Knob::Vignette(k) => k.dial(),
            Knob::Sharpen(k) => k.dial(),
            Knob::Transform(k) => k.dial(),
            Knob::Blend => Dial {
                label: "Blend",
                usual: 1.0,
                range: 0.0..=1.0,
                speed: 0.005,
            },
        }
    }

    fn read(self, e: &Effect) -> f64 {
        match (self, &e.kind) {
            (Knob::Gaussian(k), EffectKind::GaussianBlur(g)) => k.read(g),
            (Knob::Mosaic(k), EffectKind::MosaicBlur(m)) => k.read(m),
            (Knob::Glow(k), EffectKind::Glow(g)) => k.read(g),
            (Knob::Grain(k), EffectKind::FilmGrain(g)) => k.read(g),
            (Knob::Vignette(k), EffectKind::Vignette(s)) => k.read(s),
            (Knob::Sharpen(k), EffectKind::Sharpen(s)) => k.read(s),
            (Knob::Transform(k), EffectKind::ColorSpaceTransform(t)) => k.read(t),
            (Knob::Blend, _) => e.mixed(),
            _ => self.dial().usual,
        }
    }

    fn written(self, e: &Effect, v: f64) -> Effect {
        let r = self.dial().range;
        let v = v.clamp(*r.start(), *r.end());
        let mut out = e.clone();
        match (self, &mut out.kind) {
            (Knob::Gaussian(k), EffectKind::GaussianBlur(g)) => k.put(g, v),
            (Knob::Mosaic(k), EffectKind::MosaicBlur(m)) => k.put(m, v),
            (Knob::Glow(k), EffectKind::Glow(g)) => k.put(g, v),
            (Knob::Grain(k), EffectKind::FilmGrain(g)) => k.put(g, v),
            (Knob::Vignette(k), EffectKind::Vignette(s)) => k.put(s, v),
            (Knob::Sharpen(k), EffectKind::Sharpen(s)) => k.put(s, v),
            (Knob::Transform(k), EffectKind::ColorSpaceTransform(t)) => k.put(t, v),
            (Knob::Blend, _) => out.blend = Some(v),
            _ => {}
        }
        out
    }

    fn put(self, e: &Effect, v: f64) -> Effect {
        effect_checked(&self.written(e, v)).unwrap_or_else(|_| e.clone())
    }

    fn keyed_value(self, e: &Effect) -> Option<(EffectValue, usize)> {
        self.value_where(e, |v| !e.keys_of(v).is_empty())
    }

    fn value_of(self, e: &Effect) -> Option<(EffectValue, usize)> {
        self.value_where(e, |_| true)
    }

    fn value_where(
        self,
        e: &Effect,
        take: impl Fn(EffectValue) -> bool,
    ) -> Option<(EffectValue, usize)> {
        let values = e.values();
        let mut probe = e.clone();
        for value in &values {
            probe.write_point(*value, [f64::NAN; 2]);
        }
        let out = self.written(&probe, 0.0);
        values
            .into_iter()
            .filter(|value| take(*value))
            .find_map(|value| {
                let axes = if value.pair() { 2 } else { 1 };
                let axis = out.point(value)[..axes].iter().position(|n| !n.is_nan())?;
                Some((value, axis))
            })
    }

    fn param(self, e: &Effect) -> (&'static str, Value) {
        match (self, &e.kind) {
            (Knob::Gaussian(k), EffectKind::GaussianBlur(g)) => k.param(g),
            (Knob::Mosaic(k), EffectKind::MosaicBlur(m)) => k.param(m),
            (Knob::Glow(k), EffectKind::Glow(g)) => k.param(g),
            (Knob::Grain(k), EffectKind::FilmGrain(g)) => k.param(g),
            (Knob::Vignette(k), EffectKind::Vignette(s)) => k.param(s),
            (Knob::Sharpen(k), EffectKind::Sharpen(s)) => k.param(s),
            (Knob::Transform(k), EffectKind::ColorSpaceTransform(t)) => k.param(t),
            _ => ("blend", json!(e.mixed())),
        }
    }
}

fn border_label(b: Border) -> &'static str {
    match b {
        Border::Black => "Black",
        Border::Replicate => "Replicate",
        Border::Reflect => "Reflect",
        Border::WrapAround => "Wrap-Around",
    }
}

fn knob_picture(c: &Chosen, (n, k): (usize, Knob), v: f64) -> Option<Picture> {
    let e = c.shown.effects.get(n)?;
    let mut p = c.shown.clone();
    p.effects[n] = match k.keyed_value(e) {
        Some((value, axis)) => {
            let mut keyed = e.clone();
            let r = k.dial().range;
            let mut point = e.point_at(value, c.frame as f64);
            point[axis] = v.clamp(*r.start(), *r.end());
            keyed.put_point(value, c.frame, point);
            keyed
        }
        None => k.put(e, v),
    };
    Some(p)
}

fn effect_key_times(c: &Clip, n: usize) -> Vec<i64> {
    let effects = c.picture.as_ref().map_or(&[][..], |p| &p.effects);
    effects.get(n).map_or_else(Vec::new, |e| {
        e.keys
            .iter()
            .flat_map(|k| k.keys.iter())
            .map(|k| c.key_time(k.frame).round() as i64)
            .collect()
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Forward,
    Reverse,
    Freeze,
}

impl Direction {
    const ALL: [Direction; 3] = [Direction::Forward, Direction::Reverse, Direction::Freeze];

    fn of(speed: f64) -> Self {
        if speed == 0.0 {
            Direction::Freeze
        } else if speed < 0.0 {
            Direction::Reverse
        } else {
            Direction::Forward
        }
    }

    fn label(self) -> &'static str {
        match self {
            Direction::Forward => "Forward",
            Direction::Reverse => "Reverse",
            Direction::Freeze => "Freeze",
        }
    }

    fn turn(self, d: &mut SpeedDialog) {
        d.freeze = self == Direction::Freeze;
        if !d.freeze {
            d.reverse = self == Direction::Reverse;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Shape {
    pub(super) frame: [f64; 2],
    pub(super) mapped: [f64; 2],
    pub(super) crop: [f64; 2],
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Field::Zoom => "Zoom",
            Field::ZoomX => "Zoom X",
            Field::ZoomY | Field::LinkedZoomY => "Zoom Y",
            Field::X => "Position X",
            Field::Y => "Position Y",
            Field::Rotation => "Rotation",
            Field::AnchorX => "Anchor X",
            Field::AnchorY => "Anchor Y",
            Field::Pitch => "Pitch",
            Field::Yaw => "Yaw",
            Field::Left => "Left",
            Field::Right => "Right",
            Field::Top => "Top",
            Field::Bottom => "Bottom",
            Field::Softness => "Softness",
            Field::Opacity => "Opacity",
            Field::StartZoom => "Start Zoom",
            Field::StartX => "Start X",
            Field::StartY => "Start Y",
            Field::EndZoom => "End Zoom",
            Field::EndX => "End X",
            Field::EndY => "End Y",
        }
    }

    fn starts(self) -> Option<bool> {
        match self {
            Field::StartZoom | Field::StartX | Field::StartY => Some(true),
            Field::EndZoom | Field::EndX | Field::EndY => Some(false),
            _ => None,
        }
    }

    fn zoom_box(self, z: &DynamicZoom) -> ZoomBox {
        if self.starts() == Some(false) {
            z.end
        } else {
            z.start
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Field::StartZoom | Field::EndZoom | Field::Opacity => "%",
            Field::Rotation => "°",
            _ => "",
        }
    }

    fn speed(self) -> f64 {
        match self {
            Field::Zoom | Field::ZoomX | Field::ZoomY | Field::LinkedZoomY => 0.005,
            Field::Rotation
            | Field::StartZoom
            | Field::EndZoom
            | Field::Softness
            | Field::Opacity => 0.5,
            Field::Pitch | Field::Yaw => 0.01,
            _ => 1.0,
        }
    }

    fn usual(self) -> f64 {
        match self {
            Field::Zoom | Field::ZoomX | Field::ZoomY | Field::LinkedZoomY => 1.0,
            Field::EndZoom | Field::Opacity => 100.0,
            Field::StartZoom => 100.0 / DynamicZoom::default().start.size,
            _ => 0.0,
        }
    }

    fn axes(self) -> Vec<Field> {
        match self {
            Field::Zoom | Field::ZoomX | Field::ZoomY | Field::LinkedZoomY => {
                vec![Field::ZoomX, Field::ZoomY]
            }
            Field::X | Field::Y => vec![Field::X, Field::Y],
            Field::AnchorX | Field::AnchorY => vec![Field::AnchorX, Field::AnchorY],
            f => vec![f],
        }
    }

    fn channel(self) -> Option<PictureValue> {
        match self {
            Field::Zoom | Field::ZoomX | Field::ZoomY | Field::LinkedZoomY => {
                Some(PictureValue::Zoom)
            }
            Field::X | Field::Y => Some(PictureValue::Position),
            Field::Rotation => Some(PictureValue::Rotation),
            Field::AnchorX | Field::AnchorY => Some(PictureValue::Anchor),
            Field::Pitch => Some(PictureValue::Pitch),
            Field::Yaw => Some(PictureValue::Yaw),
            Field::Left => Some(PictureValue::CropLeft),
            Field::Right => Some(PictureValue::CropRight),
            Field::Top => Some(PictureValue::CropTop),
            Field::Bottom => Some(PictureValue::CropBottom),
            Field::Softness => Some(PictureValue::CropSoftness),
            Field::Opacity => Some(PictureValue::Opacity),
            _ => None,
        }
    }

    fn read(self, p: &Picture, s: &Shape, frame: Option<i64>) -> f64 {
        let owned = frame
            .filter(|_| self.channel().is_some_and(|v| p.has_keys(v)))
            .map(|f| p.sampled(f as f64));
        let p = owned.as_ref().unwrap_or(p);
        let ([x, y], [zx, zy], c) = (p.place(), p.scale(), p.crop);
        let ([w, h], [fw, fh], [ax, ay]) = (s.frame, s.mapped, p.pivot());
        let [cw, ch] = s.crop;
        let b = self.zoom_box(&p.dynamic_zoom.unwrap_or_default());
        match self {
            Field::Zoom | Field::ZoomX => zx,
            Field::ZoomY | Field::LinkedZoomY => zy,
            Field::X => (x - 0.5) * w,
            Field::Y => (0.5 - y) * h,
            Field::Rotation => p.turn(),
            Field::AnchorX => (ax - 0.5) * cw,
            Field::AnchorY => (0.5 - ay) * ch,
            Field::Pitch => p.pitch(),
            Field::Yaw => p.yaw(),
            Field::Left => c.left * cw,
            Field::Right => c.right * cw,
            Field::Top => c.top * ch,
            Field::Bottom => c.bottom * ch,
            Field::Softness => p.softness(),
            Field::Opacity => p.opaque() * 100.0,
            Field::StartZoom | Field::EndZoom => 100.0 / b.size,
            Field::StartX | Field::EndX => (0.5 - b.center[0]) / b.size * fw,
            Field::StartY | Field::EndY => (b.center[1] - 0.5) / b.size * fh,
        }
    }

    fn is_usual(self, p: &Picture) -> bool {
        let ([x, y], [zx, zy], [ax, ay], c) = (p.place(), p.scale(), p.pivot(), p.crop);
        let usual = self.zoom_box(&DynamicZoom::default());
        let b = p.dynamic_zoom.map_or(usual, |z| self.zoom_box(&z));
        match self {
            Field::Zoom | Field::LinkedZoomY => zx == 1.0 && zy == 1.0,
            Field::ZoomX => zx == 1.0,
            Field::ZoomY => zy == 1.0,
            Field::X => x == 0.5,
            Field::Y => y == 0.5,
            Field::Rotation => p.turn() == 0.0,
            Field::AnchorX => ax == 0.5,
            Field::AnchorY => ay == 0.5,
            Field::Pitch => p.pitch() == 0.0,
            Field::Yaw => p.yaw() == 0.0,
            Field::Left => c.left == 0.0,
            Field::Right => c.right == 0.0,
            Field::Top => c.top == 0.0,
            Field::Bottom => c.bottom == 0.0,
            Field::Softness => p.softness() == 0.0,
            Field::Opacity => p.opaque() == 1.0,
            Field::StartZoom | Field::EndZoom => b.size == usual.size,
            Field::StartX | Field::EndX => b.center[0] == usual.center[0],
            Field::StartY | Field::EndY => b.center[1] == usual.center[1],
        }
    }

    fn range(self, s: &Shape) -> RangeInclusive<f64> {
        let ([w, h], [fw, fh]) = (s.frame, s.mapped);
        let (reach, turns, lean, soft) =
            (Picture::REACH, Picture::TURNS, Picture::LEAN, Picture::SOFT);
        let (box_reach, box_size) = (DynamicZoom::REACH, DynamicZoom::SIZE);
        match self {
            Field::Zoom | Field::ZoomX | Field::ZoomY | Field::LinkedZoomY => {
                Picture::ZOOM.0..=Picture::ZOOM.1
            }
            Field::X => -reach * w..=reach * w,
            Field::Y => -reach * h..=reach * h,
            Field::Rotation => -turns..=turns,
            Field::AnchorX => -reach * s.crop[0]..=reach * s.crop[0],
            Field::AnchorY => -reach * s.crop[1]..=reach * s.crop[1],
            Field::Pitch | Field::Yaw => -lean..=lean,
            Field::Left | Field::Right => 0.0..=s.crop[0],
            Field::Top | Field::Bottom => 0.0..=s.crop[1],
            Field::Softness => -soft..=soft,
            Field::Opacity => 0.0..=100.0,
            Field::StartZoom | Field::EndZoom => 100.0 / box_size.1..=100.0 / box_size.0,
            Field::StartX | Field::EndX => {
                -box_reach * fw / box_size.0..=box_reach * fw / box_size.0
            }
            Field::StartY | Field::EndY => {
                -box_reach * fh / box_size.0..=box_reach * fh / box_size.0
            }
        }
    }

    fn put_at(self, p: &Picture, s: &Shape, v: f64, frame: Option<i64>) -> Picture {
        let r = self.range(s);
        let v = v.clamp(*r.start(), *r.end());
        if (self.read(p, s, frame) - v).abs() < SAME {
            return p.clone();
        }
        let at = frame.unwrap_or(0) as f64;
        let place = frame
            .filter(|_| p.has_keys(PictureValue::Position))
            .map(|_| p.place_at(at))
            .unwrap_or_else(|| p.place());
        let scale = frame
            .filter(|_| p.has_keys(PictureValue::Zoom))
            .map(|_| p.scale_at(at))
            .unwrap_or_else(|| p.scale());
        let pivot = frame
            .filter(|_| p.has_keys(PictureValue::Anchor))
            .map(|_| p.pivot_at(at))
            .unwrap_or_else(|| p.pivot());
        let ([x, y], [zx, zy], [ax, ay]) = (place, scale, pivot);
        let ([w, h], [fw, fh]) = (s.frame, s.mapped);
        let zoom = |v: f64| v.clamp(Picture::ZOOM.0, Picture::ZOOM.1);
        let at = |v: f64| v.clamp(0.5 - Picture::REACH, 0.5 + Picture::REACH);
        let box_at = |v: f64| v.clamp(-DynamicZoom::REACH, DynamicZoom::REACH);
        let mut out = p.clone();
        match self {
            Field::Zoom | Field::LinkedZoomY => out.zoom = Some([zoom(v); 2]),
            Field::ZoomX => out.zoom = Some([zoom(v), zy]),
            Field::ZoomY => out.zoom = Some([zx, zoom(v)]),
            Field::X => out.position = Some([at(0.5 + v / w), y]),
            Field::Y => out.position = Some([x, at(0.5 - v / h)]),
            Field::Rotation => out.rotation = Some(v),
            Field::AnchorX => out.anchor = Some([at(0.5 + v / s.crop[0]), ay]),
            Field::AnchorY => out.anchor = Some([ax, at(0.5 - v / s.crop[1])]),
            Field::Pitch => out.pitch = Some(v),
            Field::Yaw => out.yaw = Some(v),
            Field::Left => out.crop.left = v / s.crop[0],
            Field::Right => out.crop.right = v / s.crop[0],
            Field::Top => out.crop.top = v / s.crop[1],
            Field::Bottom => out.crop.bottom = v / s.crop[1],
            Field::Softness => out.crop_softness = Some(v),
            Field::Opacity => out.opacity = Some(v / 100.0),
            Field::StartZoom
            | Field::StartX
            | Field::StartY
            | Field::EndZoom
            | Field::EndX
            | Field::EndY => {
                let mut z = p.dynamic_zoom.unwrap_or_default();
                let b = if self.starts() == Some(true) {
                    &mut z.start
                } else {
                    &mut z.end
                };
                match self {
                    Field::StartZoom | Field::EndZoom => {
                        let size = (100.0 / v).clamp(DynamicZoom::SIZE.0, DynamicZoom::SIZE.1);
                        let keep = |c: f64| box_at(0.5 - (0.5 - c) / b.size * size);
                        b.center = [keep(b.center[0]), keep(b.center[1])];
                        b.size = size;
                    }
                    Field::StartX | Field::EndX => b.center[0] = box_at(0.5 - v / fw * b.size),
                    _ => b.center[1] = box_at(0.5 + v / fh * b.size),
                }
                out.dynamic_zoom = Some(z);
            }
        }
        out
    }
}

impl Key {
    fn label(self) -> &'static str {
        match self {
            Key::Picture(f) => f.label(),
            Key::Effect(_, k) => k.dial().label,
            Key::Node(..) | Key::Part(..) => "",
            Key::Center(Axis::X) => "Center X",
            Key::Center(Axis::Y) => "Center Y",
            Key::Volume => "Volume",
            Key::Pan => "Pan",
            Key::Speed => "Speed",
            Key::Rate => "Frames per Second",
            Key::Length => "Duration",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Key::Picture(Field::Zoom | Field::ZoomX | Field::X | Field::AnchorX) => "X ",
            Key::Picture(Field::LinkedZoomY | Field::ZoomY | Field::Y | Field::AnchorY) => "Y ",
            _ => "",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Key::Picture(f) => f.suffix(),
            Key::Volume => " dB",
            Key::Speed => "%",
            Key::Rate => " fps",
            Key::Effect(..)
            | Key::Node(..)
            | Key::Part(..)
            | Key::Center(_)
            | Key::Length
            | Key::Pan => "",
        }
    }

    fn speed(self) -> f64 {
        match self {
            Key::Picture(f) => f.speed(),
            Key::Effect(_, k) => k.dial().speed,
            Key::Part(_, Part::Pattern(_), ..) => 0.001,
            Key::Node(_, v, _) | Key::Part(_, _, v, _) => node_speed(v),
            Key::Center(_) => 0.005,
            Key::Volume => 0.1,
            Key::Pan => 0.5,
            Key::Speed | Key::Length => 1.0,
            Key::Rate => 0.1,
        }
    }

    fn decimals(self) -> (usize, usize) {
        match self {
            Key::Picture(
                Field::Pitch
                | Field::Yaw
                | Field::Zoom
                | Field::ZoomX
                | Field::ZoomY
                | Field::LinkedZoomY,
            ) => (3, 3),
            Key::Picture(_) => (0, 2),
            Key::Effect(..) | Key::Node(..) | Key::Part(..) | Key::Center(_) => (3, 3),
            Key::Volume | Key::Pan => (1, 1),
            Key::Speed => (0, 2),
            Key::Rate => (0, 3),
            Key::Length => (0, 0),
        }
    }

    fn usual(self) -> f64 {
        match self {
            Key::Picture(f) => f.usual(),
            Key::Effect(_, k) => k.dial().usual,
            Key::Node(..) | Key::Part(..) | Key::Center(_) | Key::Volume | Key::Pan => 0.0,
            Key::Speed => 100.0,
            Key::Rate | Key::Length => 0.0,
        }
    }
}

const NODE: usize = usize::MAX;
const NODES: usize = 1 << 16;

fn node_slot(k: usize) -> usize {
    NODE - k
}

fn slot_node(n: usize) -> Option<usize> {
    let k = NODE - n;
    (k < NODES).then_some(k)
}

fn node_speed(v: EffectValue) -> f64 {
    match v {
        EffectValue::Size | EffectValue::YSize => 0.05,
        EffectValue::Angle
        | EffectValue::ZRotation
        | EffectValue::XRotation
        | EffectValue::YRotation
        | EffectValue::CharacterAngle
        | EffectValue::WordAngle
        | EffectValue::LineAngle
        | EffectValue::CharacterXRotation
        | EffectValue::CharacterYRotation
        | EffectValue::WordXRotation
        | EffectValue::WordYRotation
        | EffectValue::LineXRotation
        | EffectValue::LineYRotation
        | EffectValue::ShadingAngle
        | EffectValue::MappingAngle
        | EffectValue::ShadingXRotation
        | EffectValue::ShadingYRotation => 0.5,
        EffectValue::Blend
        | EffectValue::SubtractiveAdditive
        | EffectValue::AlphaGain
        | EffectValue::BurnIn
        | EffectValue::BackgroundSubtractiveAdditive
        | EffectValue::Opacity
        | EffectValue::ColorRed
        | EffectValue::ColorGreen
        | EffectValue::ColorBlue
        | EffectValue::Tracking
        | EffectValue::LineSpacing
        | EffectValue::LayoutSize
        | EffectValue::PositionOnPath
        | EffectValue::WordSpacing
        | EffectValue::CharacterShearX
        | EffectValue::CharacterShearY
        | EffectValue::CharacterSizeX
        | EffectValue::CharacterSizeY
        | EffectValue::WordShearX
        | EffectValue::WordShearY
        | EffectValue::WordSizeX
        | EffectValue::WordSizeY
        | EffectValue::LineShearX
        | EffectValue::LineShearY
        | EffectValue::LineSizeX
        | EffectValue::LineSizeY
        | EffectValue::CenterZ
        | EffectValue::Perspective
        | EffectValue::CharacterPivotZ
        | EffectValue::WordPivotZ
        | EffectValue::LinePivotZ
        | EffectValue::VerticalJustify
        | EffectValue::HorizontalJustify
        | EffectValue::ShadingOffset
        | EffectValue::ShadingOffsetZ
        | EffectValue::ShadingPivot
        | EffectValue::ShadingPivotZ
        | EffectValue::ShadingShearX
        | EffectValue::ShadingShearY
        | EffectValue::ShadingSizeX
        | EffectValue::ShadingSizeY
        | EffectValue::MappingSize
        | EffectValue::MappingAspect
        | EffectValue::ExtendHorizontal
        | EffectValue::ExtendVertical
        | EffectValue::Round => 0.005,
        EffectValue::SoftnessX | EffectValue::SoftnessY | EffectValue::Priority => 0.05,
        EffectValue::Thickness => 0.0005,
        EffectValue::ForegroundZOffset => 0.01,
        EffectValue::ReferenceWidth | EffectValue::ReferenceHeight => 1.0,
        _ => 0.002,
    }
}

fn row_speed(tool: &Tool, v: EffectValue) -> Option<f64> {
    match (tool, v) {
        (Tool::TextPlus(_), EffectValue::Size) => Some(TEXT_SIZE_SPEED),
        _ => None,
    }
}

fn node_effect(n: &Node) -> Option<Effect> {
    let Tool::Effect(kind) = &n.tool else {
        return None;
    };
    let mut e = EffectType::of(kind).made();
    e.kind = kind.clone();
    e.blend = n.blend;
    e.keys = n.keys.clone();
    Some(e)
}

fn node_value_of(f: Key, n: &Node) -> Option<EffectValue> {
    match f {
        Key::Node(_, v, _) | Key::Part(_, _, v, _) => Some(v),
        Key::Effect(_, k) => node_effect(n).and_then(|e| k.value_of(&e)).map(|(v, _)| v),
        _ => None,
    }
}

fn sensed_label(ui: &mut egui::Ui, text: &str, set: bool) -> egui::Response {
    let c = theme::colors();
    let text = RichText::new(text).color(if set { c.accent } else { c.text_dim });
    ui.add(egui::Label::new(text).sense(egui::Sense::click()))
}

fn part_of(f: Key) -> Option<Part> {
    match f {
        Key::Part(_, part, ..) => Some(part),
        _ => None,
    }
}

fn part_keyed(f: Key, mut params: Value) -> Value {
    match part_of(f) {
        Some(Part::Element(e)) => params["element"] = json!(e),
        Some(Part::Pattern(k)) => params["pattern"] = json!(k),
        None => {}
    }
    params
}

fn element_set(slot: usize, e: u8, put: &str, value: Value) -> Act {
    let mut params = json!({ "element": e });
    params[put] = value;
    Act::EffectSet(slot, params)
}

fn of_element(e: u8, acts: Vec<Act>) -> impl Iterator<Item = Act> {
    acts.into_iter().map(move |a| match a {
        Act::EffectSet(slot, mut params) => {
            params["element"] = json!(e);
            Act::EffectSet(slot, params)
        }
        a => a,
    })
}

fn node_value(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n): (usize, &Node),
    (v, text): (EffectValue, &str),
    acts: &mut Vec<Act>,
) {
    if let Some(k) = n.connect_numbers.iter().find(|k| k.value == v) {
        linked_row(ui, (slot, n, k), text, trackers, acts);
        return;
    }
    let r = node_value_in(ui, i, (slot, n), (v, text), None, acts);
    let Some(r) = r.filter(|_| n.tool.tracker().is_none() && !v.pair() && !v.switch()) else {
        return;
    };
    r.context_menu(|ui| {
        if let Some(to) = number_menu(ui, (n, v), trackers) {
            acts.push(node_set(slot, "connect_numbers", to));
        }
    });
}

const NUMBER_OUTPUTS: [(NumberOutput, &str); 4] = [
    (NumberOutput::SteadyAngle, "Steady Angle"),
    (NumberOutput::SteadySize, "Steady Size"),
    (NumberOutput::UnsteadyAngle, "Unsteady Angle"),
    (NumberOutput::UnsteadySize, "Unsteady Size"),
];

fn number_label(o: NumberOutput) -> &'static str {
    NUMBER_OUTPUTS
        .iter()
        .find(|(x, _)| *x == o)
        .map_or("", |(_, text)| text)
}

fn number_menu(
    ui: &mut egui::Ui,
    (n, v): (&Node, EffectValue),
    trackers: &[Hooked],
) -> Option<Value> {
    let now = n.connect_numbers.iter().find(|k| k.value == v);
    let others = || -> Vec<NumberConnect> {
        (n.connect_numbers.iter())
            .filter(|k| k.value != v)
            .cloned()
            .collect()
    };
    let mut put = None;
    ui.menu_button("Connect To", |ui| {
        if trackers.is_empty() {
            ui.label(dim("No Tracker"));
        }
        for t in trackers {
            ui.menu_button(&t.name, |ui| {
                for (output, text) in NUMBER_OUTPUTS {
                    let on = now.is_some_and(|k| k.tracker == t.name && k.output == output);
                    if ui.radio(on, text).clicked() {
                        let mut list = others();
                        list.push(NumberConnect {
                            value: v,
                            tracker: t.name.clone(),
                            output,
                        });
                        put = Some(json!(list));
                        ui.close();
                    }
                }
            });
        }
    });
    if now.is_some() && ui.button("Disconnect").clicked() {
        put = Some(json!(others()));
        ui.close();
    }
    put
}

fn linked_row(
    ui: &mut egui::Ui,
    (slot, n, k): (usize, &Node, &NumberConnect),
    text: &str,
    trackers: &[Hooked],
    acts: &mut Vec<Act>,
) {
    let accent = theme::colors().accent;
    let r = ui.add(egui::Label::new(RichText::new(text).color(accent)).sense(egui::Sense::click()));
    r.context_menu(|ui| {
        if let Some(to) = number_menu(ui, (n, k.value), trackers) {
            acts.push(node_set(slot, "connect_numbers", to));
        }
    });
    ui.label(dim(format!("{}: {}", k.tracker, number_label(k.output))));
    if reset(ui, true) {
        let list: Vec<NumberConnect> = (n.connect_numbers.iter())
            .filter(|o| o.value != k.value)
            .cloned()
            .collect();
        acts.push(node_set(slot, "connect_numbers", json!(list)));
    }
    ui.end_row();
}

fn node_value_in(
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n): (usize, &Node),
    (v, text): (EffectValue, &str),
    units: Option<[f64; 2]>,
    acts: &mut Vec<Act>,
) -> Option<egui::Response> {
    let point = n.read_point(v)?.0;
    let usual = n.usual_point(v).unwrap_or(point);
    let look = Look {
        speed: row_speed(&n.tool, v),
        units,
        ..Look::default()
    };
    keyed_row(ui, i, (slot, n, None), (v, text, usual), look, acts)
}

fn element_value(
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, s): (usize, &ShadingElement),
    (v, text): (EffectValue, &str),
    acts: &mut Vec<Act>,
) {
    let Some((point, _)) = s.read_point(v) else {
        return;
    };
    let usual = ShadingElement::new(s.element)
        .read_point(v)
        .map_or(point, |(p, _)| p);
    let part = (slot, s, Some(Part::Element(s.element)));
    keyed_row(ui, i, part, (v, text, usual), Look::default(), acts);
}

fn keyed_row<K: Keyed>(
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n, part): (usize, &K, Option<Part>),
    (v, text, usual): (EffectValue, &str, [f64; 2]),
    look: Look<'_>,
    acts: &mut Vec<Act>,
) -> Option<egui::Response> {
    let (Some(k), Some((point, (lo, hi)))) = (slot_node(slot), n.read_point(v)) else {
        return None;
    };
    let keys = i.part_mark(slot, part, v);
    let field = |axis: usize| match part {
        Some(part) => Key::Part(k, part, v, axis),
        None => Key::Node(k, v, axis),
    };
    let fields = match v.pair() {
        true => vec![field(0), field(1)],
        false => vec![field(0)],
    };
    let set = match v.pair() {
        true => point != usual,
        false => point[0] != usual[0],
    };
    let r = sensed_label(ui, text, set);
    ui.horizontal(|ui| {
        for (f, now) in fields.iter().zip(point) {
            drag(ui, *f, i, (now, lo..=hi), &look, acts);
        }
        if let Some(keys) = keys {
            key_acts(ui, fields[0], &keys, acts);
        }
    });
    if reset(ui, set) {
        let to = match v.pair() {
            true => json!(usual),
            false => json!(usual[0]),
        };
        acts.push(match part {
            Some(Part::Element(e)) => element_set(slot, e, &v.name(), to),
            Some(Part::Pattern(_)) => Act::Put(fields[0], usual[0]),
            None => node_set(slot, &v.name(), to),
        });
    }
    ui.end_row();
    Some(r)
}

fn fixed_row(ui: &mut egui::Ui, text: &str, mut now: f64) {
    label(ui, text, false);
    ui.add_enabled_ui(false, |ui| {
        let size = vec2(FIELD_WIDTH, ui.spacing().interact_size.y);
        ui.add(egui::DragValue::new(&mut now).min_size(size));
    });
    ui.end_row();
}

fn number_row(
    ui: &mut egui::Ui,
    (id, text): (egui::Id, &str),
    (now, usual): (f64, f64),
    ((lo, hi), speed): ((f64, f64), f64),
) -> Option<f64> {
    numbered(ui, (id, text, None), (now, usual), ((lo, hi), speed))
}

fn numbered(
    ui: &mut egui::Ui,
    (id, text, tip): (egui::Id, &str, Option<&str>),
    (now, usual): (f64, f64),
    ((lo, hi), speed): ((f64, f64), f64),
) -> Option<f64> {
    let set = now != usual;
    let c = theme::colors();
    let shown = ui.label(RichText::new(text).color(if set { c.accent } else { c.text_dim }));
    if let Some(tip) = tip {
        shown.on_hover_text(tip);
    }
    let mut v = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(now);
    let r = ui.add(
        egui::DragValue::new(&mut v)
            .range(lo..=hi)
            .speed(speed)
            .max_decimals(4),
    );
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
    }
    let mut out = None;
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        ui.data_mut(|d| d.remove::<f64>(id));
        out = (v != now).then_some(v);
    }
    if reset(ui, set) {
        out = Some(usual);
    }
    ui.end_row();
    out
}

fn node_set(slot: usize, put: &str, value: Value) -> Act {
    let mut params = json!({});
    params[put] = value;
    Act::EffectSet(slot, params)
}

fn passes_row(ui: &mut egui::Ui, slot: usize, (now, usual): (u32, u32), acts: &mut Vec<Act>) {
    label(ui, "Num Passes", now != usual);
    let id = ui.scope_id().with(("node-passes", slot));
    let mut v = ui.data(|d| d.get_temp::<u32>(id)).unwrap_or(now);
    let r = ui.add(
        egui::DragValue::new(&mut v)
            .range(1..=Blur::MOST_PASSES)
            .speed(0.1),
    );
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
    }
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        ui.data_mut(|d| d.remove::<u32>(id));
        if v != now {
            acts.push(node_set(slot, "passes", json!(v)));
        }
    }
    if reset(ui, now != usual) {
        acts.push(node_set(slot, "passes", json!(usual)));
    }
    ui.end_row();
}

fn channels_row(ui: &mut egui::Ui, slot: usize, now: [bool; 4], acts: &mut Vec<Act>) {
    label(ui, "Color Channels", now != Blur::ALL);
    ui.horizontal(|ui| {
        for (k, name) in ["Red", "Green", "Blue", "Alpha"].into_iter().enumerate() {
            let mut on = now[k];
            if ui.checkbox(&mut on, name).clicked() {
                let mut to = now;
                to[k] = on;
                acts.push(node_set(slot, "channels", json!(to)));
            }
        }
    });
    if reset(ui, now != Blur::ALL) {
        acts.push(node_set(slot, "channels", json!(Blur::ALL)));
    }
    ui.end_row();
}

fn fill_label(f: FillMethod) -> &'static str {
    match f {
        FillMethod::Alternate => "Alternate",
        FillMethod::NonZeroWinding => "Non Zero Winding",
    }
}

const FILLS: [FillMethod; 2] = [FillMethod::Alternate, FillMethod::NonZeroWinding];

struct Hooked {
    name: String,
    patterns: Vec<String>,
}

struct Sight {
    trackers: Vec<Hooked>,
    pixels: [f64; 2],
}

fn hooks(comp: &Composition) -> Vec<Hooked> {
    let trackers = comp
        .nodes
        .iter()
        .filter_map(|n| Some((n, n.tool.tracker()?)));
    trackers
        .map(|(n, t)| Hooked {
            name: n.name.clone(),
            patterns: t.patterns.iter().map(|p| p.name.clone()).collect(),
        })
        .collect()
}

const PATTERN_POINTS: [(PointOutput, &str); 4] = [
    (PointOutput::OffsetPosition, "Offset position"),
    (
        PointOutput::PerspectiveOffsetPosition,
        "Perspective Offset position",
    ),
    (PointOutput::SteadyPosition, "Steady Position"),
    (PointOutput::UnsteadyPosition, "Unsteady Position"),
];

const TRACKER_POINTS: [(PointOutput, &str); 3] = [
    (PointOutput::SteadyAxis, "Steady Axis"),
    (PointOutput::SteadyPosition, "Steady Position"),
    (PointOutput::UnsteadyPosition, "Unsteady Position"),
];

fn point_label(o: PointOutput) -> &'static str {
    (PATTERN_POINTS.iter().chain(&TRACKER_POINTS))
        .find(|(x, _)| *x == o)
        .map_or("", |(_, text)| text)
}

fn connect_menu(ui: &mut egui::Ui, now: Option<&Connect>, trackers: &[Hooked]) -> Option<Value> {
    let mut put = None;
    ui.menu_button("Connect To", |ui| {
        if trackers.is_empty() {
            ui.label(dim("No Tracker"));
        }
        for t in trackers {
            ui.menu_button(&t.name, |ui| {
                let mut item = |ui: &mut egui::Ui, pattern: Option<u32>, output, text: String| {
                    let offset = output == PointOutput::OffsetPosition;
                    let to = Connect {
                        tracker: t.name.clone(),
                        pattern,
                        output: (!offset).then_some(output),
                        size: offset && now.is_some_and(|c| c.size),
                    };
                    let on = now.is_some_and(|c| {
                        c.tracker == to.tracker
                            && c.pattern == to.pattern
                            && c.output.unwrap_or_default() == output
                    });
                    if ui.radio(on, text).clicked() {
                        put = Some(json!(to));
                        ui.close();
                    }
                };
                for (k, name) in t.patterns.iter().enumerate() {
                    for (output, text) in PATTERN_POINTS {
                        item(ui, Some(k as u32 + 1), output, format!("{name}: {text}"));
                    }
                }
                for (output, text) in TRACKER_POINTS {
                    item(ui, None, output, text.to_string());
                }
            });
        }
    });
    if now.is_some() && ui.button("Disconnect").clicked() {
        put = Some(Value::Null);
        ui.close();
    }
    put
}

fn text_row(ui: &mut egui::Ui, (slot, name): (usize, &str), now: &str, acts: &mut Vec<Act>) {
    label(ui, "Styled Text", !now.is_empty());
    let id = ui.make_persistent_id(("inspector-styled-text", slot, name));
    let typed = ui.data_mut(|d| d.get_temp::<String>(id));
    let mut text = typed.unwrap_or_else(|| now.to_string());
    let field = ui.add(
        egui::TextEdit::multiline(&mut text)
            .desired_rows(3)
            .desired_width(NAME_WIDTH),
    );
    if field.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    if field.lost_focus() && text != now {
        acts.push(node_set(slot, "text", json!(text)));
    }
    if reset(ui, !now.is_empty()) {
        acts.push(node_set(slot, "text", json!("")));
    }
    ui.end_row();
}

fn font_row(ui: &mut egui::Ui, slot: usize, t: &TextPlus, acts: &mut Vec<Act>) {
    let shown = (t.font.clone())
        .or_else(vidcut_av::burn::usual_family)
        .unwrap_or_default();
    label(ui, "Font", t.font.is_some());
    egui::ComboBox::from_id_salt(("inspector-text-font", slot))
        .selected_text(&shown)
        .show_ui(ui, |ui| {
            for name in vidcut_av::burn::families() {
                if ui.selectable_label(name == shown, &name).clicked() && name != shown {
                    acts.push(node_set(slot, "font", json!(name)));
                }
            }
        });
    if reset(ui, t.font.is_some()) {
        acts.push(node_set(slot, "font", json!("")));
    }
    ui.end_row();
}

fn style_row(ui: &mut egui::Ui, slot: usize, t: &TextPlus, acts: &mut Vec<Act>) {
    let shown = t.face();
    label(ui, "Style", t.style.is_some());
    egui::ComboBox::from_id_salt(("inspector-text-style", slot))
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for name in vidcut_av::burn::styles(t.font.as_deref()) {
                if ui.selectable_label(name == shown, &name).clicked() && name != shown {
                    acts.push(node_set(slot, "style", json!(name)));
                }
            }
        });
    if reset(ui, t.style.is_some()) {
        acts.push(node_set(slot, "style", json!("")));
    }
    ui.end_row();
}

fn ink_row(ui: &mut egui::Ui, slot: usize, s: &ShadingElement, acts: &mut Vec<Act>) {
    let set = s.ink() != s.usual_ink();
    label(ui, "Color", set);
    let mut rgb = s.ink().map(|c| c as f32);
    if ui.color_edit_button_rgb(&mut rgb).changed() {
        let to = json!(rgb.map(f64::from));
        acts.push(element_set(slot, s.element, "color", to));
    }
    if reset(ui, set) {
        acts.push(element_set(slot, s.element, "color", json!(s.usual_ink())));
    }
    ui.end_row();
}

fn text_layout_rows(ui: &mut egui::Ui, (slot, t): (usize, &TextPlus), acts: &mut Vec<Act>) {
    let layouts = (
        &TextLayout::ALL[..],
        TextLayout::label as fn(TextLayout) -> &'static str,
    );
    let now = (t.arrangement(), TextLayout::default());
    choice_row(ui, (slot, "Layout Type", "layout_type"), now, layouts, acts);
    if t.arrangement() == TextLayout::Circle {
        let fits = (
            &FitCharacters::ALL[..],
            FitCharacters::label as fn(FitCharacters) -> &'static str,
        );
        let now = (t.fit(), FitCharacters::default());
        choice_row(
            ui,
            (slot, "Fit Characters", "fit_characters"),
            now,
            fits,
            acts,
        );
    }
    if t.arrangement() != TextLayout::TextBox {
        return;
    }
    check(
        ui,
        (slot, "Wrap to Text Box", t.wraps(), true),
        "wrap_to_box",
        acts,
    );
    let clip = (slot, "Clip to Text Box", t.clip_to_box, false);
    check(ui, clip, "clip_to_box", acts);
}

const TRANSFORM_ROWS: [&str; 10] = [
    "Spacing", "Pivot", "Pivot Z", "Angle X", "Angle Y", "Angle Z", "Shear X", "Shear Y", "Size X",
    "Size Y",
];

fn order_row(
    ui: &mut egui::Ui,
    (slot, put): (usize, &str),
    now: RotationOrder,
    acts: &mut Vec<Act>,
) {
    let orders = (
        &RotationOrder::ALL[..],
        RotationOrder::label as fn(RotationOrder) -> &'static str,
    );
    let row = (slot, "Rotation", put);
    choice_row(ui, row, (now, RotationOrder::default()), orders, acts);
}

fn transform_level(ui: &mut egui::Ui, (slot, name): (usize, &str)) -> u8 {
    let id = ui.make_persistent_id(("inspector-text-transform", slot, name));
    let mut now = ui.data(|d| d.get_temp::<u8>(id)).unwrap_or(0);
    label(ui, "Transform", false);
    ui.horizontal(|ui| {
        for (k, text) in (0..).zip(["Characters", "Words", "Lines"]) {
            if ui.selectable_label(now == k, text).clicked() {
                now = k;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, now));
    ui.end_row();
    now
}

fn element_row(ui: &mut egui::Ui, now: u8, t: &TextPlus, acts: &mut Vec<Act>) {
    label(ui, "Shading Element", false);
    ui.horizontal(|ui| {
        for e in 1..=ShadingElement::ELEMENTS {
            let text = RichText::new(e.to_string());
            let text = if t.element(e).on() { text } else { text.weak() };
            let r = ui.selectable_label(e == now, text);
            if r.on_hover_text(t.element(e).title()).clicked() {
                acts.push(Act::Element(e));
            }
        }
    });
    ui.end_row();
}

fn element_name_row(
    ui: &mut egui::Ui,
    (slot, name): (usize, &str),
    s: &ShadingElement,
    acts: &mut Vec<Act>,
) {
    let now = s.title();
    let set = s.name.is_some();
    label(ui, "Name", set);
    let id = ui.make_persistent_id(("inspector-shading-name", slot, name, s.element));
    let typed = ui.data_mut(|d| d.get_temp::<String>(id));
    let mut text = typed.unwrap_or_else(|| now.clone());
    let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(NAME_WIDTH));
    if field.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    if field.lost_focus() && text != now {
        acts.push(element_set(slot, s.element, "element_name", json!(text)));
    }
    if reset(ui, set) {
        acts.push(element_set(slot, s.element, "element_name", json!("")));
    }
    ui.end_row();
}

fn shading_rows(
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n, t, picked): (usize, &Node, &TextPlus, u8),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let sorts = (
        &SortBy::ALL[..],
        SortBy::label as fn(SortBy) -> &'static str,
    );
    let usual = SortBy::default();
    choice_row(
        ui,
        (slot, "Sort By", "sort_by"),
        (t.sorting(), usual),
        sorts,
        acts,
    );
    element_row(ui, picked, t, acts);
    let s = t.element(picked);
    let e = s.element;
    let mut own = Vec::new();
    let usual = ShadingElement::new(e);
    check(
        ui,
        (slot, "Enabled", s.on(), usual.on()),
        "enabled",
        &mut own,
    );
    if !s.on() {
        acts.extend(of_element(e, own));
        return;
    }
    element_name_row(ui, (slot, &n.name), &s, &mut own);
    let looks = (
        &Appearance::ALL[..],
        Appearance::label as fn(Appearance) -> &'static str,
    );
    choice_row(
        ui,
        (slot, "Appearance", "appearance"),
        (s.look(), usual.look()),
        looks,
        &mut own,
    );
    let value = |ui: &mut egui::Ui, own: &mut Vec<Act>, v: V, text: &str| {
        element_value(ui, i, (slot, &s), (v, text), own);
    };
    value(ui, &mut own, V::Opacity, "Opacity");
    if s.outlined() {
        value(ui, &mut own, V::Thickness, "Thickness");
        check(
            ui,
            (slot, "Outside Only", s.outside_only, false),
            "outside_only",
            &mut own,
        );
        let joins = (
            &JoinStyle::ALL[..],
            JoinStyle::label as fn(JoinStyle) -> &'static str,
        );
        choice_row(
            ui,
            (slot, "Join Style", "join_style"),
            (s.join(), usual.join()),
            joins,
            &mut own,
        );
    }
    if s.boxed() {
        let levels = (
            &BorderLevel::ALL[..],
            BorderLevel::label as fn(BorderLevel) -> &'static str,
        );
        choice_row(
            ui,
            (slot, "Level", "border_level"),
            (s.reach(), usual.reach()),
            levels,
            &mut own,
        );
        value(ui, &mut own, V::ExtendHorizontal, "Extend Horizontal");
        value(ui, &mut own, V::ExtendVertical, "Extend Vertical");
        value(ui, &mut own, V::Round, "Round");
    }
    let types = (
        &ColorType::ALL[..],
        ColorType::label as fn(ColorType) -> &'static str,
    );
    let now = (s.coloring(), ColorType::default());
    choice_row(ui, (slot, "Type", "color_type"), now, types, &mut own);
    match s.coloring() {
        ColorType::Solid => ink_row(ui, slot, &s, &mut own),
        ColorType::Gradient => {
            let stops = (s.colors(), !s.stops.is_empty(), None);
            let name = format!("{} {e}", n.name);
            gradient_rows(ui, (slot, &name), stops, &mut own);
        }
        ColorType::Image => {
            let samplings = (
                &ImageSampling::ALL[..],
                ImageSampling::label as fn(ImageSampling) -> &'static str,
            );
            let now = (s.sampling(), ImageSampling::default());
            let row = (slot, "Image Sampling", "image_sampling");
            choice_row(ui, row, now, samplings, &mut own);
            let edges = (
                &ImageEdges::ALL[..],
                ImageEdges::label as fn(ImageEdges) -> &'static str,
            );
            let now = (s.edges(), ImageEdges::default());
            choice_row(
                ui,
                (slot, "Image Edges", "image_edges"),
                now,
                edges,
                &mut own,
            );
            let fits = (
                &ShadingMapping::ALL[..],
                ShadingMapping::label as fn(ShadingMapping) -> &'static str,
            );
            let now = (s.fitting(), ShadingMapping::default());
            let row = (slot, "Shading Mapping", "shading_mapping");
            choice_row(ui, row, now, fits, &mut own);
        }
    }
    if s.coloring().mapped() {
        let levels = (
            &MappingLevel::ALL[..],
            MappingLevel::label as fn(MappingLevel) -> &'static str,
        );
        let now = (s.mapped(), MappingLevel::default());
        choice_row(
            ui,
            (slot, "Mapping Level", "mapping_level"),
            now,
            levels,
            &mut own,
        );
        value(ui, &mut own, V::MappingAngle, "Mapping Angle");
        value(ui, &mut own, V::MappingSize, "Mapping Size");
        value(ui, &mut own, V::MappingAspect, "Mapping Aspect");
    }
    value(ui, &mut own, V::SoftnessX, "Softness X");
    value(ui, &mut own, V::SoftnessY, "Softness Y");
    value(ui, &mut own, V::SoftnessGlow, "Softness Glow");
    value(ui, &mut own, V::SoftnessBlend, "Softness Blend");
    if t.sorting() == SortBy::Priority {
        value(ui, &mut own, V::Priority, "Priority");
    }
    value(ui, &mut own, V::ShadingOffset, "Offset");
    value(ui, &mut own, V::ShadingOffsetZ, "Offset Z");
    let turns = [
        V::ShadingPivot,
        V::ShadingPivotZ,
        V::ShadingXRotation,
        V::ShadingYRotation,
        V::ShadingAngle,
        V::ShadingShearX,
        V::ShadingShearY,
        V::ShadingSizeX,
        V::ShadingSizeY,
    ];
    for (v, text) in turns.into_iter().zip(&TRANSFORM_ROWS[1..]) {
        value(ui, &mut own, v, text);
    }
    acts.extend(of_element(e, own));
}

fn center_row(
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n): (usize, &Node),
    sight: &Sight,
    acts: &mut Vec<Act>,
) {
    let trackers = &sight.trackers[..];
    let Some(k) = &n.connect else {
        let units = match &n.tool {
            Tool::Merge(m) => Some(m.reference(sight.pixels)),
            _ => None,
        };
        let center = (EffectValue::Center, "Center");
        if let Some(r) = node_value_in(ui, i, (slot, n), center, units, acts) {
            r.context_menu(|ui| {
                if let Some(v) = connect_menu(ui, None, trackers) {
                    acts.push(node_set(slot, "connect", v));
                }
            });
        }
        return;
    };
    let accent = theme::colors().accent;
    let text = RichText::new("Center").color(accent);
    let r = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
    r.context_menu(|ui| {
        if let Some(v) = connect_menu(ui, Some(k), trackers) {
            acts.push(node_set(slot, "connect", v));
        }
    });
    let hooked = trackers.iter().find(|t| t.name == k.tracker);
    let output = k.output.unwrap_or_default();
    let pattern = k
        .pattern
        .and_then(|q| hooked?.patterns.get((q as usize).checked_sub(1)?));
    let shown = match (k.pattern, output) {
        (Some(_), PointOutput::OffsetPosition) => {
            format!("{}: {}", k.tracker, pattern.map_or("", String::as_str))
        }
        (Some(_), _) => format!(
            "{}: {}: {}",
            k.tracker,
            pattern.map_or("", String::as_str),
            point_label(output)
        ),
        (None, _) => format!("{}: {}", k.tracker, point_label(output)),
    };
    ui.label(dim(shown));
    if reset(ui, true) {
        acts.push(node_set(slot, "connect", Value::Null));
    }
    ui.end_row();
    if !n.tool.is_mask() || output != PointOutput::OffsetPosition {
        return;
    }
    label(ui, "Follow Size", k.size);
    let mut on = k.size;
    if ui.checkbox(&mut on, "").changed() {
        let to = Connect {
            size: on,
            ..k.clone()
        };
        acts.push(node_set(slot, "connect", json!(to)));
    }
    ui.end_row();
}

fn corner_label(fill: BackgroundFill, c: Corner) -> &'static str {
    match (fill, c) {
        (BackgroundFill::SolidColor, _) => "Color",
        (BackgroundFill::Horizontal, Corner::TopLeft) => "Left",
        (BackgroundFill::Horizontal, _) => "Right",
        (BackgroundFill::Vertical, Corner::TopLeft) => "Top",
        (BackgroundFill::Vertical, _) => "Bottom",
        (_, Corner::TopLeft) => "Top Left",
        (_, Corner::TopRight) => "Top Right",
        (_, Corner::BottomLeft) => "Bottom Left",
        (_, Corner::BottomRight) => "Bottom Right",
    }
}

fn swatch_row(
    ui: &mut egui::Ui,
    (slot, name, put): (usize, &str, &str),
    (now, usual): ([f64; 4], [f64; 4]),
    acts: &mut Vec<Act>,
) {
    let set = now != usual;
    label(ui, name, set);
    let mut rgba = now.map(|v| v as f32);
    if ui.color_edit_button_rgba_unmultiplied(&mut rgba).changed() {
        acts.push(node_set(slot, put, json!(rgba.map(f64::from))));
    }
    if reset(ui, set) {
        acts.push(node_set(slot, put, json!(usual)));
    }
    ui.end_row();
}

const GRADIENT_HIGH: f32 = 18.0;
const STOP_HIGH: f32 = 10.0;
const STOP_REACH: f32 = 6.0;
const STOP_GONE: f32 = 12.0;

#[derive(Clone, Default)]
struct Dragged {
    stops: Vec<GradientStop>,
    stop: usize,
}

fn shown_color(c: [f64; 4]) -> egui::Color32 {
    let [r, g, b, a] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn stops_sorted(mut stops: Vec<GradientStop>, stop: usize) -> (Vec<GradientStop>, usize) {
    let moved = stops[stop];
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    let at = stops.iter().position(|s| *s == moved).unwrap_or(0);
    (stops, at)
}

fn colors_of(tool: &Tool) -> Vec<(&'static str, [EffectValue; 4], [f64; 4])> {
    match tool {
        Tool::Background(b) => Corner::ALL
            .map(|c| (c.key(), c.values(), b.color(c)))
            .to_vec(),
        Tool::FastNoise(f) => vec![
            ("color1", FastNoise::color_values(false), f.first()),
            ("color2", FastNoise::color_values(true), f.second()),
        ],
        _ => Vec::new(),
    }
}

fn channels_folded(tool: &Tool, mut params: Value) -> Value {
    for (put, channels, now) in colors_of(tool) {
        for (i, v) in channels.into_iter().enumerate() {
            let Some(x) = params.as_object_mut().and_then(|o| o.remove(&v.name())) else {
                continue;
            };
            let mut color = (params.get(put).cloned())
                .and_then(|c| serde_json::from_value::<[f64; 4]>(c).ok())
                .unwrap_or(now);
            color[i] = x.as_f64().unwrap_or(color[i]);
            params[put] = json!(color);
        }
    }
    params
}

fn gradient_rows(
    ui: &mut egui::Ui,
    (slot, name): (usize, &str),
    (colors, set, space): (&[GradientStop], bool, Option<InterpolationSpace>),
    acts: &mut Vec<Act>,
) {
    let id = ui.make_persistent_id(("inspector-gradient", slot, name));
    let held = ui.data(|d| d.get_temp::<Dragged>(id));
    let (stops, dragged) = match held.as_ref() {
        Some(h) => {
            let (sorted, k) = stops_sorted(h.stops.clone(), h.stop);
            (sorted, Some(k))
        }
        None => (colors.to_vec(), None),
    };
    let most = Background::STOPS.1;
    let picked_id = id.with("picked");
    let picked = ui.data(|d| d.get_temp::<usize>(picked_id)).unwrap_or(0);
    let picked = dragged.unwrap_or(picked).min(stops.len().saturating_sub(1));
    label(ui, "Gradient", set);
    let width = ui.available_width().clamp(120.0, 240.0);
    let size = egui::vec2(width, GRADIENT_HIGH + STOP_HIGH);
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let bar = egui::Rect::from_min_size(rect.min, egui::vec2(width, GRADIENT_HIGH));
    let painter = ui.painter_at(rect.expand(1.0));
    let columns = width.max(2.0) as usize;
    for k in 0..columns {
        let t = k as f64 / (columns - 1) as f64;
        let x = bar.left() + k as f32 * width / columns as f32;
        let column =
            egui::Rect::from_x_y_ranges(x..=x + width / columns as f32 + 0.5, bar.y_range());
        painter.rect_filled(
            column,
            0.0,
            shown_color(Background::color_at(&stops, t, space.unwrap_or_default())),
        );
    }
    let x_of = |s: &GradientStop| bar.left() + s.position as f32 * width;
    for (k, s) in stops.iter().enumerate() {
        let x = x_of(s);
        let points = vec![
            egui::pos2(x, bar.bottom()),
            egui::pos2(x - STOP_HIGH * 0.5, rect.bottom()),
            egui::pos2(x + STOP_HIGH * 0.5, rect.bottom()),
        ];
        let fill = if k == picked {
            theme::colors().accent
        } else {
            egui::Color32::GRAY
        };
        painter.add(egui::Shape::convex_polygon(
            points,
            fill,
            egui::Stroke::NONE,
        ));
    }
    let at = |p: egui::Pos2| f64::from(((p.x - bar.left()) / width).clamp(0.0, 1.0));
    let near = |p: egui::Pos2| {
        let under = p.y >= bar.bottom();
        let close = |s: &&GradientStop| (x_of(s) - p.x).abs() <= STOP_REACH;
        stops
            .iter()
            .enumerate()
            .filter(|(_, s)| under && close(s))
            .map(|(k, _)| k)
            .next()
    };
    let pointer = r.interact_pointer_pos();
    if r.clicked()
        && let Some(p) = pointer.filter(|p| p.y >= bar.bottom())
    {
        match near(p) {
            Some(k) => {
                ui.data_mut(|d| d.insert_temp(picked_id, k));
            }
            None if stops.len() < most => {
                let t = at(p);
                let mut more = stops.clone();
                more.push(GradientStop {
                    position: t,
                    color: Background::color_at(&stops, t, space.unwrap_or_default()),
                });
                let (more, k) = stops_sorted(more, stops.len());
                ui.data_mut(|d| d.insert_temp(picked_id, k));
                acts.push(node_set(slot, "stops", json!(more)));
            }
            None => {}
        }
    }
    let pressed = ui.input(|i| i.pointer.press_origin());
    if r.drag_started()
        && let Some(k) = pressed.and_then(near)
    {
        let mut start = stops.clone();
        let copy = ui.input(|i| i.modifiers.command) && stops.len() < most;
        let stop = match copy {
            true => {
                start.push(stops[k]);
                start.len() - 1
            }
            false => k,
        };
        ui.data_mut(|d| d.insert_temp(id, Dragged { stops: start, stop }));
    }
    if let (Some(mut h), Some(p)) = (held, pointer)
        && r.dragged()
    {
        h.stops[h.stop].position = at(p);
        ui.data_mut(|d| d.insert_temp(id, h));
    }
    if r.drag_stopped()
        && let Some(h) = ui.data_mut(|d| d.remove_temp::<Dragged>(id))
    {
        let gone = pointer.is_some_and(|p| p.y < bar.top() - STOP_GONE);
        let mut next = h.stops.clone();
        let k = match gone && next.len() > Background::STOPS.0 {
            true => {
                next.remove(h.stop);
                0
            }
            false => {
                let (sorted, k) = stops_sorted(next, h.stop);
                next = sorted;
                k
            }
        };
        ui.data_mut(|d| d.insert_temp(picked_id, k));
        if next != colors {
            acts.push(node_set(slot, "stops", json!(next)));
        }
    }
    if reset(ui, set) {
        acts.push(node_set(slot, "stops", json!(Background::STOPS_USUAL)));
    }
    ui.end_row();
    if let Some(stop) = stops.get(picked) {
        label(ui, "Stop Color", false);
        let mut rgba = stop.color.map(|v| v as f32);
        if ui.color_edit_button_rgba_unmultiplied(&mut rgba).changed() {
            let mut next = stops.clone();
            next[picked].color = rgba.map(f64::from);
            acts.push(node_set(slot, "stops", json!(next)));
        }
        ui.end_row();
    }
    let Some(space) = space else {
        return;
    };
    let spaces = (
        &InterpolationSpace::ALL[..],
        InterpolationSpace::label as fn(InterpolationSpace) -> &'static str,
    );
    let now = (space, InterpolationSpace::default());
    let row = (slot, "Interpolation Space", "interpolation_space");
    choice_row(ui, row, now, spaces, acts);
}

fn background_rows(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, b): (usize, &Node, &Background),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
    };
    let fills = (
        &BackgroundFill::ALL[..],
        BackgroundFill::label as fn(BackgroundFill) -> &'static str,
    );
    let fill = (b.filled(), BackgroundFill::default());
    choice_row(ui, (slot, "Type", "fill"), fill, fills, acts);
    for &c in b.shown() {
        let name = corner_label(b.filled(), c);
        swatch_row(
            ui,
            (slot, name, c.key()),
            (b.color(c), Background::COLOR),
            acts,
        );
        for (v, text) in c
            .values()
            .into_iter()
            .zip(["Red", "Green", "Blue", "Alpha"])
        {
            value(ui, acts, v, text);
        }
    }
    if b.filled() == BackgroundFill::Gradient {
        let forms = (
            &GradientType::ALL[..],
            GradientType::label as fn(GradientType) -> &'static str,
        );
        let form = (b.form(), GradientType::default());
        choice_row(
            ui,
            (slot, "Gradient Type", "gradient_type"),
            form,
            forms,
            acts,
        );
        value(ui, acts, V::Start, "Start");
        value(ui, acts, V::End, "End");
        let stops = (b.colors(), !b.stops.is_empty(), Some(b.space()));
        gradient_rows(ui, (slot, &n.name), stops, acts);
        value(ui, acts, V::Offset, "Offset");
        let repeats = (
            &GradientRepeat::ALL[..],
            GradientRepeat::label as fn(GradientRepeat) -> &'static str,
        );
        let repeat = (b.repeats(), GradientRepeat::default());
        choice_row(ui, (slot, "Repeat", "repeat"), repeat, repeats, acts);
        sub_pixel_row(ui, slot, b.samples(), acts);
    }
    value(ui, acts, V::Blend, "Blend");
}

fn sub_pixel_row(ui: &mut egui::Ui, slot: usize, now: SubPixel, acts: &mut Vec<Act>) {
    let all = (
        &SubPixel::ALL[..],
        SubPixel::label as fn(SubPixel) -> &'static str,
    );
    let now = (now, SubPixel::default());
    choice_row(ui, (slot, "Sub-Pixel", "sub_pixel"), now, all, acts);
}

fn noise_rows(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, f): (usize, &Node, &FastNoise),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
    };
    let discontinuous = (slot, "Discontinuous", f.discontinuous, false);
    check(ui, discontinuous, "discontinuous", acts);
    check(ui, (slot, "Inverted", f.inverted, false), "inverted", acts);
    value(ui, acts, V::Center, "Center");
    value(ui, acts, V::Detail, "Detail");
    value(ui, acts, V::Brightness, "Brightness");
    value(ui, acts, V::Contrast, "Contrast");
    check(ui, (slot, "Lock X/Y", f.lock_xy, true), "lock_xy", acts);
    match f.lock_xy {
        true => value(ui, acts, V::Scale, "Scale"),
        false => {
            value(ui, acts, V::Scale, "X Scale");
            value(ui, acts, V::YScale, "Y Scale");
        }
    }
    value(ui, acts, V::Angle, "Angle");
    value(ui, acts, V::Seethe, "Seethe");
    value(ui, acts, V::SeetheRate, "Seethe Rate");
    let colorings = (
        &NoiseColoring::ALL[..],
        NoiseColoring::label as fn(NoiseColoring) -> &'static str,
    );
    let coloring = (f.colored(), NoiseColoring::default());
    choice_row(ui, (slot, "Type", "coloring"), coloring, colorings, acts);
    match f.colored() {
        NoiseColoring::TwoColor => {
            let pairs = [
                (false, "Color 1", "color1", f.first(), FastNoise::COLOR1),
                (true, "Color 2", "color2", f.second(), FastNoise::COLOR2),
            ];
            for (second, name, put, now, usual) in pairs {
                swatch_row(ui, (slot, name, put), (now, usual), acts);
                let channels = FastNoise::color_values(second);
                for (v, text) in channels.into_iter().zip(["Red", "Green", "Blue", "Alpha"]) {
                    value(ui, acts, v, text);
                }
            }
        }
        NoiseColoring::Gradient => {
            let stops = (f.colors(), !f.stops.is_empty(), Some(f.space()));
            gradient_rows(ui, (slot, &n.name), stops, acts);
            value(ui, acts, V::Offset, "Offset");
            let repeats = (
                &GradientRepeat::ALL[..],
                GradientRepeat::label as fn(GradientRepeat) -> &'static str,
            );
            let repeat = (f.repeats(), GradientRepeat::default());
            choice_row(ui, (slot, "Repeat", "repeat"), repeat, repeats, acts);
            sub_pixel_row(ui, slot, f.samples(), acts);
        }
    }
    value(ui, acts, V::Blend, "Blend");
}

fn sky_rows(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, s): (usize, &Node, &DaySky),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
    };
    value(ui, acts, V::Latitude, "Latitude");
    value(ui, acts, V::Longitude, "Longitude");
    let (day, month) = s.date();
    let (first, last) = DaySky::DAYS;
    number_choice_row(ui, (slot, "Day", "day"), (day, first), first..=last, acts);
    let (first, last) = DaySky::MONTHS;
    let names = (first..=last).zip(DaySky::MONTH_NAMES);
    label(ui, "Month", month != first);
    let shown = DaySky::MONTH_NAMES[usize::from(month.clamp(first, last) - first)];
    egui::ComboBox::from_id_salt(("inspector-sky-month", slot))
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (m, name) in names {
                if ui.selectable_label(m == month, name).clicked() && m != month {
                    acts.push(Act::EffectSet(slot, json!({ "month": m })));
                }
            }
        });
    ui.end_row();
    value(ui, acts, V::Time, "Time");
    value(ui, acts, V::Turbidity, "Turbidity");
    check(
        ui,
        (slot, "Do Tone Mapping", s.tone_mapping, true),
        "tone_mapping",
        acts,
    );
    if s.tone_mapping {
        value(ui, acts, V::Exposure, "Exposure");
    }
    value(ui, acts, V::HorizonBrightness, "Horizon Brightness");
    value(ui, acts, V::HorizonLuminance, "Horizon Luminance Gradient");
    value(
        ui,
        acts,
        V::CircumsolarIntensity,
        "Circumsolar Region Intensity",
    );
    value(ui, acts, V::CircumsolarWidth, "Circumsolar Region Width");
    value(ui, acts, V::BackscatteredLight, "Backscattered Light");
    value(ui, acts, V::Blend, "Blend");
}

fn number_choice_row(
    ui: &mut egui::Ui,
    (slot, name, put): (usize, &str, &str),
    (now, usual): (u8, u8),
    all: std::ops::RangeInclusive<u8>,
    acts: &mut Vec<Act>,
) {
    label(ui, name, now != usual);
    egui::ComboBox::from_id_salt(("inspector-number-choice", slot, put))
        .selected_text(now.to_string())
        .show_ui(ui, |ui| {
            for v in all {
                if ui.selectable_label(v == now, v.to_string()).clicked() && v != now {
                    let mut params = json!({});
                    params[put] = json!(v);
                    acts.push(Act::EffectSet(slot, params));
                }
            }
        });
    ui.end_row();
}

fn mandelbrot_rows(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, m): (usize, &Node, &Mandelbrot),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
    };
    value(ui, acts, V::XPosition, "X Position");
    value(ui, acts, V::YPosition, "Y Position");
    value(ui, acts, V::Zoom, "Zoom");
    value(ui, acts, V::EscapeLimit, "Escape Limit");
    value(ui, acts, V::Iterations, "Iterations");
    value(ui, acts, V::Rotation, "Rotation");
    let methods = (
        &MandelbrotGradient::ALL[..],
        MandelbrotGradient::label as fn(MandelbrotGradient) -> &'static str,
    );
    let method = (m.method(), MandelbrotGradient::default());
    choice_row(
        ui,
        (slot, "Grad Method", "gradient_method"),
        method,
        methods,
        acts,
    );
    value(ui, acts, V::GradientCurve, "Gradient Curve");
    let channels = [
        (V::RedPhase, V::RedRepetitions, "Red"),
        (V::GreenPhase, V::GreenRepetitions, "Green"),
        (V::BluePhase, V::BlueRepetitions, "Blue"),
        (V::AlphaPhase, V::AlphaRepetitions, "Alpha"),
    ];
    for (phase, repeats, name) in channels {
        value(ui, acts, phase, &format!("{name} Phase"));
        value(ui, acts, repeats, &format!("{name} Repetitions"));
    }
    value(ui, acts, V::Blend, "Blend");
}

fn plasma_rows(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, p): (usize, &Node, &Plasma),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
    };
    value(ui, acts, V::Scale, "Scale");
    let operations = (
        &PlasmaOperation::ALL[..],
        PlasmaOperation::label as fn(PlasmaOperation) -> &'static str,
    );
    let operation = (p.joined(), PlasmaOperation::default());
    choice_row(
        ui,
        (slot, "Operation", "circle_operation"),
        operation,
        operations,
        acts,
    );
    let shapes = (
        &CircleShape::ALL[..],
        CircleShape::label as fn(CircleShape) -> &'static str,
    );
    for k in 0..Plasma::CIRCLES {
        let Some([center, scale]) = Plasma::circle_values(k) else {
            continue;
        };
        let put = format!("circle{}_shape", k + 1);
        let name = format!("Circle {} Type", k + 1);
        let shape = (p.shape(k), Plasma::usual_shape(k));
        choice_row(ui, (slot, &name, &put), shape, shapes, acts);
        value(ui, acts, center, &format!("Circle {} Center", k + 1));
        value(ui, acts, scale, &format!("Circle {} Scale", k + 1));
    }
    value(ui, acts, V::Phase, "Phase");
    value(ui, acts, V::RedPhase, "Red Phase");
    value(ui, acts, V::GreenPhase, "Green Phase");
    value(ui, acts, V::BluePhase, "Blue Phase");
    value(ui, acts, V::AlphaPhase, "Alpha Phase");
    value(ui, acts, V::Blend, "Blend");
}

fn node_folds(
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n): (usize, &Node),
    sight: &Sight,
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    if let Some(e) = node_effect(n) {
        effect_folds(ui, i, (slot, &e), acts);
    }
    let Tool::Merge(m) = &n.tool else {
        return;
    };
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, &sight.trackers), (slot, n), (v, text), acts);
    };
    fold(ui, (slot, "Reference Size"), |ui| {
        if m.auto_resolution {
            fixed_row(ui, "Width", sight.pixels[0]);
            fixed_row(ui, "Height", sight.pixels[1]);
        } else {
            value(ui, acts, V::ReferenceWidth, "Width");
            value(ui, acts, V::ReferenceHeight, "Height");
        }
        let auto = (slot, "Auto Resolution", m.auto_resolution, false);
        check(ui, auto, "auto_resolution", acts);
    });
    fold(ui, (slot, "Depth Merge"), |ui| {
        let depth = (slot, "Enable Depth Merge", m.depth_merge, false);
        check(ui, depth, "depth_merge", acts);
        value(ui, acts, V::ForegroundZOffset, "Foreground Z Offset");
        let text = "Background Subtractive/Additive";
        value(ui, acts, V::BackgroundSubtractiveAdditive, text);
    });
}

fn node_rows(
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n, element, pictured): (usize, &Node, u8, bool),
    sight: &Sight,
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, &sight.trackers), (slot, n), (v, text), acts);
    };
    let filters = (
        &BlurFilter::ALL[..],
        BlurFilter::name as fn(BlurFilter) -> &'static str,
    );
    match &n.tool {
        Tool::Blur(b) => {
            let filter = (b.filter(), BlurFilter::default());
            choice_row(ui, (slot, "Filter", "filter"), filter, filters, acts);
            if b.filter() == BlurFilter::MultiBox {
                passes_row(ui, slot, (b.passes(), Blur::PASSES), acts);
            }
            channels_row(ui, slot, b.channels(), acts);
            check(ui, (slot, "Lock X/Y", b.lock_xy, true), "lock_xy", acts);
            value(ui, acts, V::Size, "Blur Size");
            value(ui, acts, V::YSize, "Y Blur Size");
            let modes = (
                &BlurClipping::ALL[..],
                BlurClipping::name as fn(BlurClipping) -> &'static str,
            );
            let mode = (b.clipping(), BlurClipping::default());
            choice_row(ui, (slot, "Clipping Mode", "clipping"), mode, modes, acts);
            value(ui, acts, V::Blend, "Blend");
        }
        Tool::Effect(kind) => {
            let Some(e) = node_effect(n) else {
                return;
            };
            effect_main(ui, i, (slot, &e), acts);
            if matches!(kind, EffectKind::GaussianBlur(_)) {
                check(
                    ui,
                    (slot, "Blur Alpha", n.blur_alpha, true),
                    "blur_alpha",
                    acts,
                );
            }
            knob(ui, i, (slot, Knob::Blend), &e, acts);
        }
        Tool::TextPlus(t) => {
            text_row(ui, (slot, &n.name), &t.text, acts);
            font_row(ui, slot, t, acts);
            style_row(ui, slot, t, acts);
            ink_row(ui, slot, &t.element(1), acts);
            value(ui, acts, V::Size, "Size");
            value(ui, acts, V::Tracking, "Tracking");
            value(ui, acts, V::LineSpacing, "Line Spacing");
            value(ui, acts, V::VerticalAnchor, "V Anchor");
            value(ui, acts, V::VerticalJustify, "V Justify");
            value(ui, acts, V::HorizontalAnchor, "H Anchor");
            value(ui, acts, V::HorizontalJustify, "H Justify");
            text_layout_rows(ui, (slot, t), acts);
            center_row(ui, i, (slot, n), sight, acts);
            value(ui, acts, V::CenterZ, "Center Z");
            value(ui, acts, V::LayoutSize, "Layout Size");
            value(ui, acts, V::Perspective, "Perspective");
            if t.arrangement() == TextLayout::Path {
                value(ui, acts, V::PositionOnPath, "Position on Path");
            }
            if matches!(t.arrangement(), TextLayout::TextBox | TextLayout::Circle) {
                value(ui, acts, V::Width, "Width");
            }
            if t.arrangement() == TextLayout::TextBox {
                value(ui, acts, V::Height, "Height");
            }
            order_row(ui, (slot, "rotation_order"), t.order(), acts);
            value(ui, acts, V::XRotation, "Angle X");
            value(ui, acts, V::YRotation, "Angle Y");
            value(ui, acts, V::Angle, "Angle Z");
            let (rows, put, now) = match transform_level(ui, (slot, &n.name)) {
                1 => (
                    [
                        V::WordSpacing,
                        V::WordPivot,
                        V::WordPivotZ,
                        V::WordXRotation,
                        V::WordYRotation,
                        V::WordAngle,
                        V::WordShearX,
                        V::WordShearY,
                        V::WordSizeX,
                        V::WordSizeY,
                    ],
                    "word_rotation_order",
                    t.word.order(),
                ),
                2 => (
                    [
                        V::LineSpacing,
                        V::LinePivot,
                        V::LinePivotZ,
                        V::LineXRotation,
                        V::LineYRotation,
                        V::LineAngle,
                        V::LineShearX,
                        V::LineShearY,
                        V::LineSizeX,
                        V::LineSizeY,
                    ],
                    "line_rotation_order",
                    t.line.order(),
                ),
                _ => (
                    [
                        V::Tracking,
                        V::CharacterPivot,
                        V::CharacterPivotZ,
                        V::CharacterXRotation,
                        V::CharacterYRotation,
                        V::CharacterAngle,
                        V::CharacterShearX,
                        V::CharacterShearY,
                        V::CharacterSizeX,
                        V::CharacterSizeY,
                    ],
                    "character_rotation_order",
                    t.character.order(),
                ),
            };
            for (k, (v, text)) in rows.into_iter().zip(TRANSFORM_ROWS).enumerate() {
                if k == 3 {
                    order_row(ui, (slot, put), now, acts);
                }
                value(ui, acts, v, text);
            }
            value(ui, acts, V::Blend, "Blend");
            shading_rows(ui, i, (slot, n, t, element), acts);
        }
        Tool::Background(b) => background_rows(ui, (i, &sight.trackers), (slot, n, b), acts),
        Tool::FastNoise(f) => noise_rows(ui, (i, &sight.trackers), (slot, n, f), acts),
        Tool::Plasma(p) => plasma_rows(ui, (i, &sight.trackers), (slot, n, p), acts),
        Tool::Mandelbrot(m) => mandelbrot_rows(ui, (i, &sight.trackers), (slot, n, m), acts),
        Tool::DaySky(s) => sky_rows(ui, (i, &sight.trackers), (slot, n, s), acts),
        Tool::Merge(m) => {
            center_row(ui, i, (slot, n), sight, acts);
            value(ui, acts, V::Size, "Size");
            value(ui, acts, V::Angle, "Angle");
            let flip = (slot, "Flip Horizontal", m.flip_horizontal, false);
            check(ui, flip, "flip_horizontal", acts);
            let flip = (slot, "Flip Vertical", m.flip_vertical, false);
            check(ui, flip, "flip_vertical", acts);
            let modes = (
                &ApplyMode::ALL[..],
                ApplyMode::label as fn(ApplyMode) -> &'static str,
                ApplyMode::opens_group as fn(ApplyMode) -> bool,
            );
            let mode = (m.mode(), ApplyMode::default());
            grouped_choice_row(ui, (slot, "Apply Mode", "apply_mode"), mode, modes, acts);
            if m.mode().has_operator() {
                let ops = (
                    &MergeOperator::ALL[..],
                    MergeOperator::label as fn(MergeOperator) -> &'static str,
                );
                let op = (m.operator(), MergeOperator::default());
                choice_row(ui, (slot, "Operator", "operator"), op, ops, acts);
            }
            let normal = m.mode() == ApplyMode::Normal;
            if normal {
                value(ui, acts, V::SubtractiveAdditive, "Subtractive/Additive");
                value(ui, acts, V::AlphaGain, "Alpha Gain");
            } else {
                value(ui, acts, V::AlphaGain, "Gain");
            }
            if normal && m.operator() == MergeOperator::Over {
                value(ui, acts, V::BurnIn, "Burn In");
            }
            value(ui, acts, V::Blend, "Blend");
            if m.mode().has_operator() {
                let clamp = (slot, "Clamp Coverage", m.clamps(), true);
                check(ui, clamp, "clamp_coverage", acts);
            }
            let edges = (
                &MergeEdges::ALL[..],
                MergeEdges::label as fn(MergeEdges) -> &'static str,
            );
            let edge = (m.edges(), MergeEdges::default());
            choice_row(ui, (slot, "Edges", "edges"), edge, edges, acts);
            filter_rows(ui, slot, m, acts);
            let invert = (slot, "Invert Transform", m.invert_transform, false);
            check(ui, invert, "invert_transform", acts);
            let flat = (slot, "Flatten Transform", m.flatten_transform, false);
            check(ui, flat, "flatten_transform", acts);
        }
        t => {
            let Some(m) = t.mask() else {
                ui.label(dim("No values"));
                ui.end_row();
                return;
            };
            let shows = (slot, "Show View Controls", m.show_view_controls, true);
            check(ui, shows, "show_view_controls", acts);
            value(ui, acts, V::Level, "Level");
            let filter = (m.filter(), BlurFilter::default());
            choice_row(ui, (slot, "Filter", "filter"), filter, filters, acts);
            if m.filter() == BlurFilter::MultiBox {
                passes_row(ui, slot, (m.passes(), Blur::PASSES), acts);
            }
            value(ui, acts, V::SoftEdge, "Soft Edge");
            value(ui, acts, V::BorderWidth, "Border Width");
            if n.effect_mask.is_some() {
                let paints = (
                    &PaintMode::ALL[..],
                    PaintMode::name as fn(PaintMode) -> &'static str,
                );
                let paint = (m.paint(), PaintMode::default());
                choice_row(ui, (slot, "Paint Mode", "paint_mode"), paint, paints, acts);
            }
            check(ui, (slot, "Invert", m.invert, false), "invert", acts);
            check(ui, (slot, "Solid", m.solid, true), "solid", acts);
            if matches!(t, Tool::Rectangle(_)) {
                join_row(ui, slot, m.join(), acts);
            }
            center_row(ui, i, (slot, n), sight, acts);
            value(ui, acts, V::Width, "Width");
            value(ui, acts, V::Height, "Height");
            value(ui, acts, V::CornerRadius, "Corner Radius");
            value(ui, acts, V::Angle, "Angle");
            value(ui, acts, V::Size, "Size");
            value(ui, acts, V::XRotation, "X Rotation");
            value(ui, acts, V::YRotation, "Y Rotation");
            value(ui, acts, V::ZRotation, "Z Rotation");
            if matches!(t, Tool::Polygon(_)) {
                let fills = (&FILLS[..], fill_label as fn(FillMethod) -> &'static str);
                let now = (m.fill_method.unwrap_or_default(), FillMethod::default());
                choice_row(ui, (slot, "Fill Method", "fill_method"), now, fills, acts);
            }
            let modes = (
                &BlurClipping::MASK[..],
                BlurClipping::name as fn(BlurClipping) -> &'static str,
            );
            let mode = (m.clipping(), BlurClipping::None);
            choice_row(ui, (slot, "Clipping Mode", "clipping"), mode, modes, acts);
        }
    }
    if n.tool.multiplies() {
        let multiply = (slot, "Multiply by Mask", n.multiply_by_mask, false);
        check(ui, multiply, "multiply_by_mask", acts);
    }
    if pictured {
        picture_mask_rows(ui, slot, n, acts);
    }
}

fn mask_join_label(j: JoinStyle) -> &'static str {
    match j {
        JoinStyle::Beveled => "Bevel",
        JoinStyle::Rounded => "Round",
        JoinStyle::Sharp => "Miter",
    }
}

fn join_row(ui: &mut egui::Ui, slot: usize, now: JoinStyle, acts: &mut Vec<Act>) {
    let joins = [JoinStyle::Beveled, JoinStyle::Rounded, JoinStyle::Sharp];
    label(ui, "Border Style", now != Mask::JOIN);
    dialog::switch(ui, |ui| {
        for j in joins {
            if ui.selectable_label(j == now, mask_join_label(j)).clicked() && j != now {
                acts.push(node_set(slot, "join_style", json!(j)));
            }
        }
    });
    if reset(ui, now != Mask::JOIN) {
        acts.push(node_set(slot, "join_style", json!(Mask::JOIN)));
    }
    ui.end_row();
}

fn picture_mask_rows(ui: &mut egui::Ui, slot: usize, n: &Node, acts: &mut Vec<Act>) {
    let channels = (
        &MaskChannel::ALL[..],
        MaskChannel::name as fn(MaskChannel) -> &'static str,
    );
    let channel = (n.mask_channel(), MaskChannel::default());
    choice_row(
        ui,
        (slot, "Channel", "mask_channel"),
        channel,
        channels,
        acts,
    );
    let range = n.mask_range();
    for (k, name) in ["Low", "High"].into_iter().enumerate() {
        let id = ui.scope_id().with(("mask-range", slot, k));
        let now = (range[k], Node::MASK_RANGE[k]);
        if let Some(v) = number_row(ui, (id, name), now, (Node::MASK_RANGES, 0.01)) {
            let to = match k {
                0 => [v, range[1].max(v)],
                _ => [range[0].min(v), v],
            };
            acts.push(node_set(slot, "mask_range", json!(to)));
        }
    }
    let clip = n.mask_clip();
    label(ui, "Clip", clip != [true; 2]);
    let mut to = clip;
    ui.horizontal(|ui| {
        ui.checkbox(&mut to[0], "Black");
        ui.checkbox(&mut to[1], "White");
    });
    if reset(ui, clip != [true; 2]) {
        to = [true; 2];
    }
    if to != clip {
        acts.push(node_set(slot, "mask_clip", json!(to)));
    }
    ui.end_row();
}

fn filter_rows(ui: &mut egui::Ui, slot: usize, m: &Merge, acts: &mut Vec<Act>) {
    let filters = (
        &FilterMethod::ALL[..],
        FilterMethod::label as fn(FilterMethod) -> &'static str,
    );
    let filter = (m.filter(), FilterMethod::default());
    choice_row(
        ui,
        (slot, "Filter Method", "filter_method"),
        filter,
        filters,
        acts,
    );
    if m.filter().windowed() {
        let windows = (
            &WindowMethod::ALL[..],
            WindowMethod::label as fn(WindowMethod) -> &'static str,
        );
        let window = (m.window(), WindowMethod::default());
        choice_row(
            ui,
            (slot, "Window Method", "window_method"),
            window,
            windows,
            acts,
        );
    }
}

fn tracker_edge_label(e: MergeEdges) -> &'static str {
    match e {
        MergeEdges::Canvas => "Black",
        e => e.label(),
    }
}

fn corner_rows(
    ui: &mut egui::Ui,
    (slot, clip, node): (usize, &str, &str),
    t: &Tracker,
    acts: &mut Vec<Act>,
) {
    let maps = (
        &MappingType::ALL[..],
        MappingType::label as fn(MappingType) -> &'static str,
    );
    let map = (t.mapping(), MappingType::default());
    choice_row(ui, (slot, "Mapping Type", "mapping_type"), map, maps, acts);
    let now = t.corner_patterns();
    let names = ["Top Left", "Top Right", "Bottom Left", "Bottom Right"];
    for (i, name) in names.into_iter().enumerate() {
        let (k, usual) = (now[i], Tracker::CORNER_PATTERNS[i]);
        let shown = (k as usize).checked_sub(1).and_then(|j| t.patterns.get(j));
        let mut set = |n: u32| {
            let mut to = now;
            to[i] = n;
            acts.push(node_set(slot, "corners", json!(to)));
        };
        label(ui, name, k != usual);
        egui::ComboBox::from_id_salt(("tracker-corner", clip, node, i))
            .selected_text(shown.map_or("", |p| p.name.as_str()))
            .show_ui(ui, |ui| {
                for (j, p) in t.patterns.iter().enumerate() {
                    let n = j as u32 + 1;
                    if ui.selectable_label(n == k, p.name.as_str()).clicked() && n != k {
                        set(n);
                    }
                }
            });
        if reset(ui, k != usual) {
            set(usual);
        }
        ui.end_row();
    }
    label(ui, "Rotate", false);
    ui.horizontal(|ui| {
        let turns = [
            (ARROW_CLOCKWISE, "Rotate Clockwise", true),
            (ARROW_COUNTER_CLOCKWISE, "Rotate Counter-Clockwise", false),
        ];
        for (icon, tip, clockwise) in turns {
            if ui.button(icon).on_hover_text(tip).clicked() {
                let to = t.turned_corners(clockwise);
                acts.push(node_set(slot, "corners", json!(to)));
            }
        }
    });
    ui.end_row();
}

fn operation_rows(
    ui: &mut egui::Ui,
    (slot, clip, node): (usize, &str, &str),
    (t, at): (&Tracker, i64),
    acts: &mut Vec<Act>,
) -> Option<i64> {
    let ops = (
        &TrackerOperation::ALL[..],
        TrackerOperation::label as fn(TrackerOperation) -> &'static str,
    );
    let op = (t.operation(), TrackerOperation::default());
    choice_row(ui, (slot, "Operation", "operation"), op, ops, acts);
    if t.operation() == TrackerOperation::None {
        return None;
    }
    let corners = t.operation().takes_corners();
    let merges = (
        &TrackerMerge::ALL[..],
        TrackerMerge::label as fn(TrackerMerge) -> &'static str,
    );
    let merge = (t.merged(), TrackerMerge::default());
    choice_row(ui, (slot, "Merge", "merge"), merge, merges, acts);
    let m = t.merging();
    let base = ui.scope_id();
    let id = |what: &str| base.with(("tracker-operation", clip, node, what));
    if t.merged().sums() {
        let modes = (
            &ApplyMode::ALL[..],
            ApplyMode::label as fn(ApplyMode) -> &'static str,
            ApplyMode::opens_group as fn(ApplyMode) -> bool,
        );
        let mode = (m.mode(), ApplyMode::default());
        grouped_choice_row(ui, (slot, "Apply Mode", "apply_mode"), mode, modes, acts);
        if m.mode().has_operator() {
            let ops = (
                &MergeOperator::ALL[..],
                MergeOperator::label as fn(MergeOperator) -> &'static str,
            );
            let op = (m.operator(), MergeOperator::default());
            choice_row(ui, (slot, "Operator", "operator"), op, ops, acts);
        }
        let named = (id("additive"), "Subtractive/Additive");
        let range = (Merge::SLIDES, 0.01);
        if let Some(v) = number_row(ui, named, (m.additive(), 1.0), range) {
            acts.push(node_set(slot, "subtractive_additive", json!(v)));
        }
    }
    if !corners {
        filter_rows(ui, slot, &m, acts);
    }
    let edges = (
        &MergeEdges::ALL[..],
        tracker_edge_label as fn(MergeEdges) -> &'static str,
    );
    let edge = (m.edges(), MergeEdges::default());
    choice_row(ui, (slot, "Edges", "edges"), edge, edges, acts);
    if corners {
        corner_rows(ui, (slot, clip, node), t, acts);
    } else {
        let follows = [
            ("Position", t.match_position, "match_position"),
            ("Rotation", t.match_rotation, "match_rotation"),
            ("Scaling", t.match_scaling, "match_scaling"),
        ];
        for (name, now, put) in follows {
            check(ui, (slot, name, now, true), put, acts);
        }
        let flat = (slot, "Flatten Transform", t.flatten_transform, false);
        check(ui, flat, "flatten_transform", acts);
    }
    let pivots = (
        &PivotType::ALL[..],
        PivotType::label as fn(PivotType) -> &'static str,
    );
    let pivot = (t.pivot_kind(), PivotType::default());
    choice_row(ui, (slot, "Pivot Type", "pivot_type"), pivot, pivots, acts);
    match t.pivot_kind() {
        PivotType::Selected => {
            let k = t.pivot_pattern();
            let shown = (k as usize).checked_sub(1).and_then(|i| t.patterns.get(i));
            label(ui, "Pattern", k != 1);
            egui::ComboBox::from_id_salt(("tracker-pivot", clip, node))
                .selected_text(shown.map_or("", |p| p.name.as_str()))
                .show_ui(ui, |ui| {
                    for (i, p) in t.patterns.iter().enumerate() {
                        let n = i as u32 + 1;
                        if ui.selectable_label(n == k, p.name.as_str()).clicked() && n != k {
                            acts.push(node_set(slot, "pivot_tracker", json!(n)));
                        }
                    }
                });
            if reset(ui, k != 1) {
                acts.push(node_set(slot, "pivot_tracker", json!(1)));
            }
            ui.end_row();
        }
        PivotType::Manual => {
            let now = t.manual_pivot();
            for (axis, name) in ["Pivot X", "Pivot Y"].into_iter().enumerate() {
                let range = (Pattern::PLACES, 0.001);
                let usual = (now[axis], Tracker::PIVOT[axis]);
                if let Some(v) = number_row(ui, (id(name), name), usual, range) {
                    let mut to = now;
                    to[axis] = v;
                    acts.push(node_set(slot, "pivot", json!(to)));
                }
            }
        }
        PivotType::Average => {}
    }
    let times = (
        &ReferenceTime::ALL[..],
        ReferenceTime::label as fn(ReferenceTime) -> &'static str,
    );
    let time = (t.reference(), ReferenceTime::default());
    choice_row(
        ui,
        (slot, "Reference Time", "reference_time"),
        time,
        times,
        acts,
    );
    if t.reference() == ReferenceTime::StartEnd {
        let named = (id("points"), "Reference Intermediate Points");
        let now = (f64::from(t.intermediate()), 0.0);
        let range = ((0.0, f64::from(Tracker::MOST_POINTS)), 0.1);
        if let Some(v) = number_row(ui, named, now, range) {
            acts.push(node_set(
                slot,
                "intermediate_points",
                json!(v.round() as u32),
            ));
        }
        let named = (id("fade"), "Incomplete Tracker Fade In/Out Frames");
        let range = (Tracker::FADES, 1.0);
        if let Some(v) = number_row(ui, named, (t.fade(), Tracker::FADE), range) {
            acts.push(node_set(slot, "fade_frames", json!(v)));
        }
    }
    if t.reference() != ReferenceTime::Custom {
        return None;
    }
    let now = t.custom();
    label(ui, "Custom Time", now != 0.0);
    let mut go = None;
    ui.horizontal(|ui| {
        let key = id("custom");
        let mut v = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(now);
        let (lo, hi) = Tracker::TIMES;
        let r = ui.add(egui::DragValue::new(&mut v).range(lo..=hi).speed(1.0));
        if r.dragged() {
            ui.data_mut(|d| d.insert_temp(key, v));
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            ui.data_mut(|d| d.remove::<f64>(key));
            if v != now {
                acts.push(node_set(slot, "custom_time", json!(v)));
            }
        }
        if ui.button("Set").clicked() {
            acts.push(node_set(slot, "custom_time", json!(at as f64)));
        }
        if ui.button("Go").clicked() {
            go = Some(now.round() as i64);
        }
    });
    if reset(ui, now != 0.0) {
        acts.push(node_set(slot, "custom_time", json!(0.0)));
    }
    ui.end_row();
    go
}

fn node_header(
    ui: &mut egui::Ui,
    (slot, n): (usize, &Node),
    (active, open, view): (bool, bool, View<'_>),
    acts: &mut Vec<Act>,
) {
    let header = ui.horizontal(|ui| {
        if !n.tool.is_media() {
            let mut on = !n.pass_through;
            if ui.checkbox(&mut on, "").on_hover_text("Node On").changed() {
                acts.push(node_set(slot, "pass_through", json!(!on)));
            }
        }
        let caret = if open { CARET_DOWN } else { CARET_RIGHT };
        let name = RichText::new(format!("{caret} {}", n.name)).strong();
        let name = if active {
            name.color(theme::colors().accent)
        } else {
            name
        };
        if ui.add(egui::Button::new(name).frame(false)).clicked() && !active {
            acts.push(Act::NodeActive);
        }
        ui.label(dim(n.tool.label()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let changed = n.tool != n.tool.made()
                || n.blend.is_some()
                || n.multiply_by_mask
                || n.mask_channel.is_some()
                || n.mask_range.is_some()
                || n.mask_clip.is_some()
                || !n.keys.is_empty();
            if ui
                .add_enabled(changed && !n.locked, egui::Button::new("Reset"))
                .clicked()
            {
                acts.push(Act::NodeReset);
            }
            let lock = if n.locked {
                LOCK_SIMPLE
            } else {
                LOCK_SIMPLE_OPEN
            };
            if icon(ui, lock, "Lock", true) {
                acts.push(node_set(slot, "locked", json!(!n.locked)));
            }
        });
    });
    header.response.container_context_menu(|ui| {
        if let Some(side) = super::effects_page::view_on_menu(ui, view.0, view.1, &n.name) {
            acts.push(Act::ViewOn(side));
        }
    });
}

type View<'a> = (&'a [String; 3], &'a [Option<String>; 2]);

impl Inspector {
    fn mark_of(&self, slot: usize, v: EffectValue) -> Option<KeyMark> {
        self.part_mark(slot, None, v)
    }

    fn part_mark(&self, slot: usize, part: Option<Part>, v: EffectValue) -> Option<KeyMark> {
        self.marks
            .iter()
            .find(|(n, p, w, _)| *n == slot && *p == part && *w == v)
            .map(|(.., m)| m.clone())
    }
}

impl Workspace {
    pub(super) fn node_inspector(&mut self, ui: &mut egui::Ui) {
        self.inspector.marks.clear();
        self.inspector.timeline = self.timeline_colors();
        let Some(p) = self.project_shared() else {
            return;
        };
        let clip = self.effects_clip().and_then(|id| p.clip(&id).cloned());
        let Some(clip) = clip else {
            ui.label(dim("No clip at the playhead"));
            return;
        };
        let mut comp = super::effects_page::stored_composition(&clip);
        self.typed_text_plus(&mut comp, &clip.id);
        let picked: Vec<usize> = self
            .effects_page
            .nodes
            .iter()
            .filter_map(|name| comp.index(name))
            .collect();
        if picked.is_empty() {
            ui.label(dim("Select a node"));
            return;
        }
        let sight = Sight {
            trackers: hooks(&comp),
            pixels: {
                let (w, h) = vidcut_core::render::composition_size(&p, &clip);
                [w, h].map(f64::from)
            },
        };
        let at = self.page_at();
        let source = at as f64;
        for &k in &picked {
            let n = &comp.nodes[k];
            for v in n.values() {
                let m = frame_mark(n.keys_of(v), at);
                self.inspector.marks.push((node_slot(k), None, v, m));
            }
            if let Tool::TextPlus(t) = &n.tool {
                for s in (1..=ShadingElement::ELEMENTS).map(|e| t.element(e)) {
                    for v in s.values() {
                        let m = frame_mark(s.keys_of(v), at);
                        let part = (node_slot(k), Some(Part::Element(s.element)), v, m);
                        self.inspector.marks.push(part);
                    }
                }
            }
            if let Tool::Tracker(t) = &n.tool {
                for (p, pattern) in (1..).zip(&t.patterns) {
                    for v in pattern.values() {
                        let m = frame_mark(pattern.keys_of(v), at);
                        let part = (node_slot(k), Some(Part::Pattern(p)), v, m);
                        self.inspector.marks.push(part);
                    }
                }
            }
        }
        let active = self.effects_page.picked().map(str::to_owned);
        let open = active.is_some();
        let shown: Vec<Node> = picked
            .iter()
            .map(|&k| comp.nodes[k].sampled(source))
            .collect();
        let element = self.effects_page.element;
        let viewed = self.viewers_now();
        let keys = super::effects_page::view_keys(&self.snap.bindings);
        let mut all: Vec<Vec<Act>> = Vec::new();
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (&k, n) in picked.iter().zip(&shown) {
                    let mut acts = Vec::new();
                    let on = active.as_deref() == Some(n.name.as_str());
                    let slot = node_slot(k);
                    node_header(ui, (slot, n), (on, open, (&keys, &viewed)), &mut acts);
                    if open && n.tool.tracker().is_some() {
                        let node = &comp.nodes[k];
                        ui.add_enabled_ui(!n.locked, |ui| {
                            self.tracker_section(ui, (&clip, &comp), node, (slot, &mut acts));
                        });
                    } else if open {
                        let i = &self.inspector;
                        let pictured = comp.mask_picture(&comp.nodes[k]).is_some();
                        ui.add_enabled_ui(!n.locked, |ui| {
                            rows(ui, (slot, "node"), |ui| {
                                let row = (slot, n, element, pictured);
                                node_rows(ui, i, row, &sight, &mut acts);
                            });
                            node_folds(ui, i, (slot, n), &sight, &mut acts);
                        });
                    }
                    ui.separator();
                    all.push(acts);
                }
            });
        for ((&k, n), acts) in picked.iter().zip(&shown).zip(all) {
            self.node_acts(acts, &clip, (&comp.nodes[k], n));
        }
    }

    fn tracker_section(
        &mut self,
        ui: &mut egui::Ui,
        (clip, comp): (&Clip, &Composition),
        node: &Node,
        (slot, acts): (usize, &mut Vec<Act>),
    ) {
        let Some(t) = node.tool.tracker() else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let frames = vidcut_core::composition::Frames::of(&p, clip);
        let at = self.page_at();
        let moving = vidcut_core::ops::motion::takes(clip);
        let running = self.tracks_running();
        let on: Vec<usize> = (0..t.patterns.len())
            .filter(|&k| t.patterns[k].enabled)
            .collect();
        let mine = |c: &String, n: &String| *c == clip.id && *n == node.name;
        let mut kept_pick = (self.inspector.pattern_picked.as_ref())
            .filter(|(c, n, _)| mine(c, n))
            .map_or(0, |x| x.2);
        let mut pick = kept_pick.min(t.patterns.len().saturating_sub(1));
        let set = |mut params: Value| {
            params["clip"] = json!(clip.id);
            params["node"] = json!(node.name);
            ("comp.set", params)
        };
        let track = |frame: i64, way: &str, length: Option<u32>| -> Vec<(&'static str, Value)> {
            let one = |k: &usize| {
                let params = json!({
                    "clip": clip.id,
                    "node": node.name,
                    "pattern": k + 1,
                    "frame": frame,
                    "way": way,
                    "length": length,
                });
                ("motion.track", params)
            };
            on.iter().map(one).collect()
        };
        let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let mut naming = self.inspector.naming.take();
        let i = &self.inspector;
        let kept = t.find.unwrap_or_default();
        let subject = kept.subject.unwrap_or_default();
        let model = kept.model.unwrap_or_default().for_subject(subject);
        let side = vidcut_av::subjects::side(subject, model);
        let better = kept.size.is_some_and(|s| s > side);
        let mut find = kept;
        let mut open = self.inspector.find_open;
        let mut sends: Vec<(&'static str, Value)> = Vec::new();
        let mut tracks: Vec<(&'static str, Value)> = Vec::new();
        let mut stop = false;
        let mut stepped = None;
        let mut asked = None;
        let mut go = None;
        rows(ui, (0, node.name.as_str()), |ui| {
            let can = moving && !on.is_empty() && running.is_empty();
            label(ui, "Track", false);
            ui.horizontal(|ui| {
                let whole = [
                    (CARET_LINE_LEFT, "Track Reverse", at, "backward"),
                    (ARROWS_LEFT_RIGHT, "Track Fwd Then Reverse", at, "both"),
                    (CARET_LINE_RIGHT, "Track Forward", at, "forward"),
                ];
                for (glyph, name, frame, way) in whole {
                    if icon(ui, glyph, name, can) {
                        tracks = track(frame, way, None);
                    }
                }
            });
            ui.end_row();
            label(ui, "", false);
            ui.horizontal(|ui| {
                let back = (at - 1).max(frames.mark_in);
                if icon(ui, CARET_LEFT, "Track Reverse One Frame", can) {
                    tracks = track(at, "backward", Some(1));
                    stepped = Some(back);
                }
                if icon(ui, STOP, "Stop Tracking", !running.is_empty()) {
                    stop = true;
                }
                let ahead = (at + 1).min(frames.mark_out);
                if icon(ui, CARET_RIGHT, "Track Forward One Frame", can) {
                    tracks = track(at, "forward", Some(1));
                    stepped = Some(ahead);
                }
            });
            ui.end_row();
            label(ui, "Trim", false);
            ui.horizontal(|ui| {
                let picked = t.patterns.get(pick).filter(|x| x.path.is_some());
                let can = moving && picked.is_some() && running.is_empty();
                let trims = [
                    (ARROW_LINE_LEFT, "Trim to Start", "start"),
                    (TRASH, "Delete Selected Tracker Data", "all"),
                    (ARROW_LINE_RIGHT, "Trim to End", "end"),
                ];
                for (glyph, name, trim) in trims {
                    if icon(ui, glyph, name, can) {
                        let params =
                            json!({ "pattern": pick + 1, "pattern_trim": trim, "frame": at });
                        sends.push(set(params));
                    }
                }
            });
            ui.end_row();
            let centers = (
                &PathCenter::ALL[..],
                PathCenter::label as fn(PathCenter) -> &'static str,
            );
            let center = (t.path_center(), PathCenter::default());
            choice_row(
                ui,
                (slot, "Path Center", "path_center"),
                center,
                centers,
                acts,
            );
            for (k, pattern) in t.patterns.iter().enumerate() {
                label(ui, if k == 0 { "Patterns" } else { "" }, false);
                ui.horizontal(|ui| {
                    let mut enabled = pattern.enabled;
                    if ui
                        .checkbox(&mut enabled, "")
                        .on_hover_text("Enabled")
                        .changed()
                    {
                        let params = json!({ "pattern": k + 1, "pattern_enabled": enabled });
                        sends.push(set(params));
                    }
                    if ui
                        .selectable_label(k == pick, pattern.name.as_str())
                        .clicked()
                    {
                        pick = k;
                        kept_pick = k;
                    }
                });
                if icon(ui, TRASH, "Delete", true) {
                    sends.push(set(json!({ "pattern": k + 1, "remove_pattern": true })));
                    kept_pick = if k <= pick {
                        pick.saturating_sub(1)
                    } else {
                        pick
                    };
                }
                ui.end_row();
            }
            label(
                ui,
                if t.patterns.is_empty() {
                    "Patterns"
                } else {
                    ""
                },
                false,
            );
            let full = t.patterns.len() >= vidcut_core::model::Tracker::PATTERNS_KEPT;
            ui.horizontal(|ui| {
                let adds = [("Add Pattern", "add_pattern"), ("Add Point", "add_point")];
                for (name, put) in adds {
                    if ui.add_enabled(!full, egui::Button::new(name)).clicked() {
                        let mut params = json!({ "frame": at });
                        params[put] = json!(true);
                        sends.push(set(params));
                        kept_pick = t.patterns.len();
                    }
                }
            });
            ui.end_row();
            if let Some(pattern) = t.patterns.get(pick) {
                label(ui, "Name", false);
                let typed = (naming.as_ref())
                    .filter(|n| mine(&n.clip, &n.node) && n.pattern == pick)
                    .map(|n| n.text.clone());
                let mut text = typed.clone().unwrap_or_else(|| pattern.name.clone());
                let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(NAME_WIDTH));
                let name = text.trim();
                if field.lost_focus() && !cancelled && name != pattern.name && !name.is_empty() {
                    sends.push(set(json!({ "pattern": pick + 1, "pattern_name": name })));
                }
                if field.has_focus() {
                    naming = Some(Naming {
                        clip: clip.id.clone(),
                        node: node.name.clone(),
                        pattern: pick,
                        text,
                    });
                } else if typed.is_some() {
                    naming = None;
                }
                ui.end_row();
                let shown = pattern.adopted(at as f64);
                let k = u32::try_from(pick + 1).unwrap_or(u32::MAX);
                let part = (slot, &shown, Some(Part::Pattern(k)));
                if pattern.kind() == PatternKind::Point {
                    let now = [pattern.wide(), pattern.high()];
                    let sides = [
                        ("Pattern Width", "pattern_width"),
                        ("Pattern Height", "pattern_height"),
                    ];
                    let rows = [
                        (now[0], Pattern::POINT_SIDE, Pattern::SIDES),
                        (now[1], Pattern::POINT_SIDE, Pattern::SIDES),
                    ];
                    for (i, ((name, put), (now, usual, range))) in
                        sides.into_iter().zip(rows).enumerate()
                    {
                        let id =
                            ui.scope_id()
                                .with(("pattern-size", &clip.id, &node.name, pick, i));
                        if let Some(v) = number_row(ui, (id, name), (now, usual), (range, 0.001)) {
                            let mut params = json!({ "pattern": pick + 1 });
                            params[put] = json!(v);
                            sends.push(set(params));
                        }
                    }
                    let searches = [
                        (EffectValue::SearchWidth, "Search Width"),
                        (EffectValue::SearchHeight, "Search Height"),
                    ];
                    for (v, name) in searches {
                        let usual = [Pattern::SEARCH, 0.0];
                        keyed_row(ui, i, part, (v, name, usual), Look::default(), acts);
                    }
                }
                let offsets = [
                    (EffectValue::XOffset, "X Offset"),
                    (EffectValue::YOffset, "Y Offset"),
                ];
                for (v, name) in offsets {
                    keyed_row(ui, i, part, (v, name, [0.0; 2]), Look::default(), acts);
                }
                if pattern.kind() == PatternKind::Point {
                    label(ui, "Select Time", false);
                    ui.horizontal(|ui| {
                        let mut shown = pattern.selected();
                        ui.add_enabled_ui(false, |ui| {
                            let size = vec2(FIELD_WIDTH, ui.spacing().interact_size.y);
                            ui.add(egui::DragValue::new(&mut shown).min_size(size));
                        });
                        if ui.button("Go").clicked() {
                            go = Some(pattern.selected());
                        }
                    });
                    ui.end_row();
                    let channel = pattern.channel();
                    let changed = channel != PatternChannel::default();
                    label(ui, "Channel", changed);
                    let mut to = None;
                    egui::ComboBox::from_id_salt(("pattern-channel", &clip.id, &node.name, pick))
                        .selected_text(channel.label())
                        .show_ui(ui, |ui| {
                            for c in PatternChannel::ALL {
                                if ui.selectable_label(c == channel, c.label()).clicked() {
                                    to = Some(c).filter(|c| *c != channel);
                                }
                            }
                        });
                    if reset(ui, changed) {
                        to = Some(PatternChannel::default());
                    }
                    ui.end_row();
                    if let Some(c) = to {
                        sends.push(set(json!({ "pattern": pick + 1, "pattern_channel": c })));
                    }
                    let modes = (
                        &AdaptiveMode::ALL[..],
                        AdaptiveMode::label as fn(AdaptiveMode) -> &'static str,
                    );
                    let mode = (t.adaptive(), AdaptiveMode::default());
                    choice_row(
                        ui,
                        (slot, "Adaptive Mode", "adaptive_mode"),
                        mode,
                        modes,
                        acts,
                    );
                    if t.adaptive() == AdaptiveMode::BestMatch {
                        let id = ui
                            .scope_id()
                            .with(("match-tolerance", &clip.id, &node.name));
                        let usual = (t.tolerance(), Tracker::TOLERANCE);
                        if let Some(v) =
                            number_row(ui, (id, "Match Tolerance"), usual, ((0.0, 1.0), 0.01))
                        {
                            acts.push(node_set(slot, "match_tolerance", json!(v)));
                        }
                    }
                }
            }
            let moved = operation_rows(ui, (slot, &clip.id, &node.name), (t, at), acts);
            go = go.or(moved);
            node_value(
                ui,
                (i, &[]),
                (slot, node),
                (EffectValue::Blend, "Blend"),
                acts,
            );
            let multiply = (slot, "Multiply by Mask", node.multiply_by_mask, false);
            check(ui, multiply, "multiply_by_mask", acts);
            if comp.mask_picture(node).is_some() {
                picture_mask_rows(ui, slot, node, acts);
            }
            if !moving {
                return;
            }
            let picked = subject != Subject::default();
            label(ui, "Subject", picked);
            ui.horizontal(|ui| {
                let mut to = subject;
                egui::ComboBox::from_id_salt(("inspector-motion-subject", &node.name))
                    .selected_text(subject.many())
                    .show_ui(ui, |ui| {
                        for s in Subject::ALL {
                            ui.selectable_value(&mut to, s, s.many());
                        }
                    });
                if to != subject {
                    find.subject = Some(to).filter(|s| *s != Subject::default());
                }
                if ui.button("Find").clicked() {
                    asked = Some(find_request(clip, node, subject));
                }
                let blur = page_blur(clip, comp, node);
                let button = egui::Button::new("Blur");
                if ui.add_enabled(blur.is_some(), button).clicked() {
                    sends.extend(blur);
                }
                if ui.add(egui::Button::selectable(open, "Advanced")).clicked() {
                    open = !open;
                }
            });
            if reset(ui, picked) {
                find.subject = None;
            }
            ui.end_row();
            if subject == Subject::Face {
                let changed = model != FindModel::default();
                label(ui, "Model", changed);
                let mut to = model;
                dialog::switch(ui, |ui| {
                    for m in FindModel::ALL {
                        ui.selectable_value(&mut to, m, m.title());
                    }
                });
                if to != model {
                    find.model = Some(to).filter(|m| *m != FindModel::default());
                }
                if reset(ui, changed) {
                    find.model = None;
                }
                ui.end_row();
            }
            label(ui, "Quality", better);
            dialog::switch(ui, |ui| {
                let quick = ui.selectable_label(!better, "Faster");
                if quick
                    .on_hover_text("The model looks at a small picture. It is quick.")
                    .clicked()
                {
                    find.size = None;
                }
                let slow = ui.selectable_label(better, "Better");
                let tip = [
                    "The model looks at a larger picture.",
                    "It finds smaller things and takes much longer.",
                ]
                .join("\n");
                if slow.on_hover_text(tip.as_str()).clicked() {
                    find.size = Some(BETTER_SIDE);
                }
            });
            if reset(ui, better) {
                find.size = None;
            }
            ui.end_row();
            if open {
                find_rows(ui, (&clip.id, &node.name), (subject, side), &mut find);
            }
        });
        let find = find.fitted();
        if find != kept {
            acts.push(node_set(slot, "find", json!(find)));
        }
        self.inspector.naming = naming;
        let kept_pick = kept_pick.min(t.patterns.len());
        self.inspector.pattern_picked = Some((clip.id.clone(), node.name.clone(), kept_pick));
        self.inspector.find_open = open;
        for (method, params) in sends {
            self.send(method, params);
        }
        if let Some(at) = go {
            self.send("gui.page_time", json!({ "at": at }));
        }
        if stop {
            self.inspector.stopping = Some(true);
        }
        if !tracks.is_empty() {
            let point = |params: &Value| {
                let k = params["pattern"].as_u64().unwrap_or(1) as usize;
                let kind = t.patterns.get(k.saturating_sub(1)).map(Pattern::kind);
                kind == Some(PatternKind::Point)
            };
            let (points, models): (Vec<_>, Vec<_>) =
                tracks.into_iter().partition(|(_, params)| point(params));
            for (method, params) in points {
                self.send(method, params);
            }
            if !models.is_empty() {
                self.ask(models, Wanted::Tracker);
            }
            if let Some(at) = stepped {
                self.page_ask(json!({ "at": at }));
            }
        }
        if let Some(found) = asked {
            self.ask(vec![found], Wanted::Finder(subject, model));
        }
    }

    fn node_acts(&mut self, acts: Vec<Act>, clip: &Clip, (stored, shown): (&Node, &Node)) {
        let held_on = |i: &Inspector, f: Key| i.held.as_ref().is_some_and(|h| h.field == f);
        for act in acts {
            match act {
                Act::Hold(field, value) => {
                    self.inspector.held = Some(Held {
                        field,
                        value,
                        from: value,
                        start: Vec::new(),
                        dragging: true,
                    });
                }
                Act::Drag(field, value) => {
                    if let Some(h) = self.inspector.held.as_mut().filter(|h| h.field == field) {
                        h.value = value;
                    }
                }
                Act::Land(field) => {
                    let held = self
                        .inspector
                        .held
                        .take_if(|h| h.field == field && h.dragging);
                    if let Some(h) = held.filter(|h| h.value != h.from) {
                        self.put_node(field, h.value, clip, shown);
                    }
                }
                Act::Put(field, value) => {
                    if held_on(&self.inspector, field) {
                        self.inspector.held = None;
                    }
                    self.put_node(field, value, clip, shown);
                }
                Act::Edit(field, value) => {
                    if !held_on(&self.inspector, field) {
                        self.inspector.held = Some(Held {
                            field,
                            value,
                            from: value,
                            start: Vec::new(),
                            dragging: false,
                        });
                    }
                }
                Act::Release(field) => {
                    let mine = self.inspector.held.as_ref();
                    if mine.is_some_and(|h| h.field == field && !h.dragging) {
                        self.inspector.held = None;
                    }
                }
                Act::EffectSet(_, params) => {
                    let params = channels_folded(&shown.tool, params);
                    self.send_node("comp.set", clip, stored, params);
                }
                Act::Tint(_, _, to) => {
                    let color = to.map(|c| f64::from(c) / 255.0);
                    self.send_node("comp.set", clip, stored, json!({ "color": color }));
                }
                Act::Toggle(f) => {
                    if let Some(v) = node_value_of(f, stored) {
                        let params = part_keyed(f, json!({ "value": v }));
                        self.send_node("comp.key", clip, stored, params);
                    }
                }
                Act::KeyEase(f, ease) => {
                    if let Some(v) = node_value_of(f, stored) {
                        let params = part_keyed(f, json!({ "value": v, "ease": ease }));
                        self.send_node("comp.key", clip, stored, params);
                    }
                }
                Act::Step(f, dir) => {
                    let Some(v) = node_value_of(f, stored) else {
                        continue;
                    };
                    let times: Vec<i64> = match (part_of(f), &stored.tool) {
                        (Some(Part::Element(e)), Tool::TextPlus(t)) => {
                            t.element(e).keys_of(v).iter().map(|k| k.frame).collect()
                        }
                        (Some(Part::Pattern(k)), Tool::Tracker(t)) => (t.patterns)
                            .get((k as usize).saturating_sub(1))
                            .map_or_else(Vec::new, |p| {
                                p.keys_of(v).iter().map(|k| k.frame).collect()
                            }),
                        _ => stored.keys_of(v).iter().map(|k| k.frame).collect(),
                    };
                    if let Some(t) = next_key(times.into_iter(), self.page_at(), dir) {
                        self.send("gui.page_time", json!({ "at": t }));
                    }
                }
                Act::NodeReset => self.send_node("comp.reset", clip, stored, json!({})),
                Act::ViewOn(side) => self.view_on(&stored.name, side),
                Act::NodeActive => {
                    let mut nodes = self.effects_page.nodes.clone();
                    nodes.retain(|x| *x != stored.name);
                    nodes.push(stored.name.clone());
                    self.send("gui.nodes", json!({ "nodes": nodes }));
                }
                Act::Element(e) => {
                    let nodes = self.effects_page.nodes.clone();
                    self.send("gui.nodes", json!({ "nodes": nodes, "element": e }));
                }
                _ => {}
            }
        }
    }

    fn send_node(&mut self, method: &str, clip: &Clip, node: &Node, mut params: Value) {
        params["clip"] = json!(clip.id);
        params["node"] = json!(node.name);
        if method != "comp.reset" {
            params["frame"] = json!(self.page_at());
        }
        self.send(method, params);
    }

    fn put_node(&mut self, field: Key, value: f64, clip: &Clip, shown: &Node) {
        let params = match field {
            Key::Node(_, v, axis) => {
                let Some((mut point, _)) = shown.read_point(v) else {
                    return;
                };
                point[axis] = value;
                let mut params = json!({});
                params[v.name()] = if v.pair() { json!(point) } else { json!(value) };
                channels_folded(&shown.tool, params)
            }
            Key::Part(_, Part::Element(e), v, axis) => {
                let Tool::TextPlus(t) = &shown.tool else {
                    return;
                };
                let Some((mut point, _)) = t.element(e).read_point(v) else {
                    return;
                };
                point[axis] = value;
                let mut params = json!({ "element": e });
                params[v.name()] = if v.pair() { json!(point) } else { json!(value) };
                params
            }
            Key::Part(_, Part::Pattern(k), v, _) => {
                let i = (k as usize).saturating_sub(1);
                let Some(p) = shown.tool.tracker().and_then(|t| t.patterns.get(i)) else {
                    return;
                };
                let mut params = json!({ "pattern": k });
                match v {
                    EffectValue::XOffset | EffectValue::YOffset => {
                        let mut to = p.shift();
                        to[usize::from(v == EffectValue::YOffset)] = value;
                        params["pattern_offset"] = json!(to);
                    }
                    _ => params[v.name()] = json!(value),
                }
                params
            }
            Key::Effect(_, k) => {
                let Some(e) = node_effect(shown) else {
                    return;
                };
                let (name, v) = k.param(&k.put(&e, value));
                let mut params = json!({});
                params[name] = v;
                params
            }
            _ => return,
        };
        self.send_node("comp.set", clip, shown, params);
    }

    pub(super) fn node_preview(&self, comp: &mut Composition, source: f64) {
        let Some(h) = &self.inspector.held else {
            return;
        };
        let k = match h.field {
            Key::Node(k, ..) | Key::Part(k, ..) => k,
            Key::Effect(n, _) => match slot_node(n) {
                Some(k) => k,
                None => return,
            },
            _ => return,
        };
        let Some(n) = comp.nodes.get_mut(k) else {
            return;
        };
        let shown = n.sampled(source);
        match h.field {
            Key::Node(_, v, axis) => {
                n.key_list_mut().retain(|x| x.value != v);
                let mut point = shown.read_point(v).map_or([0.0; 2], |(p, _)| p);
                point[axis] = h.value;
                n.write_point(v, point);
            }
            Key::Part(_, Part::Pattern(k), v, _) => {
                let Tool::Tracker(t) = &mut n.tool else {
                    return;
                };
                if let Some(p) = t.patterns.get_mut((k as usize).saturating_sub(1)) {
                    p.key_list_mut().retain(|x| x.value != v);
                    p.write(v, h.value);
                }
            }
            Key::Part(_, Part::Element(e), v, axis) => {
                let (Tool::TextPlus(was), Tool::TextPlus(t)) = (&shown.tool, &mut n.tool) else {
                    return;
                };
                let mut point = was.element(e).read_point(v).map_or([0.0; 2], |(p, _)| p);
                point[axis] = h.value;
                let s = t.element_mut(e);
                s.key_list_mut().retain(|x| x.value != v);
                s.write_point(v, point);
            }
            Key::Effect(_, knob) => {
                let Some(e) = node_effect(&shown) else {
                    return;
                };
                if let Some(v) = node_value_of(h.field, n) {
                    n.key_list_mut().retain(|x| x.value != v);
                }
                let after = knob.put(&e, h.value);
                n.blend = after.blend;
                if let Tool::Effect(kind) = &mut n.tool {
                    *kind = after.kind;
                }
            }
            _ => {}
        }
    }
}

fn typed(text: &str) -> Option<f64> {
    let t = text
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '%' | '°'))
        .map(|c| if c == '−' { '-' } else { c })
        .collect::<String>()
        .to_ascii_lowercase();
    t.strip_suffix("db")
        .or_else(|| t.strip_suffix("fps"))
        .unwrap_or(&t)
        .parse()
        .ok()
}

fn frames(p: &Project, text: &str, shown: &str, dropped: i64) -> Option<f64> {
    let spec = TimeSpec::parse(&timecode_input(
        text,
        shown,
        dropped,
        p.fps().frame_digits(),
    )?)
    .ok()?;
    let n = p.time_context(None).duration(&spec).ok()?;
    Some(n as f64)
}

fn rate(p: &Project, c: &Clip) -> f64 {
    p.media(&c.media)
        .and_then(|m| m.info.video.as_ref())
        .filter(|v| !v.still)
        .map_or(p.fps(), |v| v.fps)
        .as_f64()
}

pub(super) fn shape(p: &Project, c: &Clip) -> Shape {
    let (w, h) = (p.width().max(1), p.height().max(1));
    let frame = [f64::from(w), f64::from(h)];
    let (mapped, crop) = p
        .media(&c.media)
        .and_then(|m| m.info.video.as_ref())
        .filter(|v| v.width > 0 && v.height > 0)
        .map_or((frame, frame), |v| {
            let sar = (v.sar[0], v.sar[1]);
            let scaling = c
                .picture
                .as_ref()
                .map_or(ClipScaling::Project, |q| q.scaling);
            let to = scaling.or(p.scaling());
            let [_, _, fw, fh] = mapped(to, (v.width, v.height), sar, v.rotation, (w, h));
            let size = [fw.max(1.0), fh.max(1.0)];
            (size, crop_unit(size, sar, v.rotation))
        });
    Shape {
        frame,
        mapped,
        crop,
    }
}

fn name(p: &Project, c: &Clip) -> String {
    match (&c.name, &c.generator) {
        (Some(n), _) if !n.is_empty() => n.clone(),
        (_, Some(g)) => vidcut_core::generators::name(g).to_string(),
        _ => p.clip_name(c).unwrap_or_else(|| c.id.clone()),
    }
}

fn uses(p: &Picture, tool: PictureTool) -> bool {
    cleared(p, tool) != *p
}

fn merged(params: &[Value]) -> Option<Value> {
    let rest = |v: &Value| {
        let mut v = v.clone();
        v.as_object_mut()?.remove("clips");
        Some(v)
    };
    let first = rest(params.first()?)?;
    params
        .iter()
        .all(|p| rest(p).as_ref() == Some(&first))
        .then(|| {
            let mut one = first.clone();
            one["clips"] = json!(
                params
                    .iter()
                    .map(|p| p["clips"].clone())
                    .collect::<Vec<_>>()
            );
            one
        })
}

#[derive(Debug, Clone)]
struct Chosen {
    id: String,
    stored: Picture,
    shown: Picture,
    shape: Shape,
    frame: i64,
    effect_keys: Vec<KeyMark>,
}

#[derive(Debug, Clone)]
struct Finding {
    asks: Vec<(&'static str, Value)>,
    wanted: Wanted,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Wanted {
    Finder(Subject, FindModel),
    Tracker,
    Salience,
    Mask(vidcut_core::masks::Size),
}

#[derive(Debug, Clone)]
struct Sound {
    id: String,
    stored: f64,
    gain: f64,
    muted: bool,
    keyed: bool,
    pan: f64,
    pan_on: bool,
    pan_keyed: bool,
}

type Lists<'a> = (&'a [Chosen], &'a [Sound], &'a [Paced]);

type Pace = (f64, i64);

#[derive(Debug, Clone)]
struct Paced {
    id: String,
    stored: Pace,
    shown: Pace,
    rate: f64,
    retime: ClipRetime,
    project: Retime,
    at: i64,
    ramped: bool,
}

#[derive(Debug, Clone)]
struct Retimed {
    since: Instant,
    clips: Vec<(String, Pace, Pace)>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Look<'a> {
    speed: Option<f64>,
    units: Option<[f64; 2]>,
    off: bool,
    why: Option<&'static str>,
    timecode: Option<(&'a Project, i64)>,
    dead_reset: bool,
}

#[derive(Debug, Clone)]
struct Held {
    field: Key,
    value: f64,
    from: f64,
    start: Vec<Chosen>,
    dragging: bool,
}

#[derive(Debug, Clone)]
struct Landing {
    since: Instant,
    pictures: Vec<(String, Picture, Picture)>,
}

#[derive(Debug, Clone)]
struct Gained {
    since: Instant,
    from: Vec<(String, f64)>,
    to: f64,
}

#[derive(Debug, Default)]
pub struct Inspector {
    held: Option<Held>,
    landing: Option<Landing>,
    gained: Option<Gained>,
    retimed: Option<Retimed>,
    ripple: Option<bool>,
    seen: Option<(Vec<String>, Vec<String>)>,
    focus: Option<egui::Id>,
    moved: bool,
    commit: bool,
    recolored: Option<Recolored>,
    tinted: Option<Tinted>,
    naming: Option<Naming>,
    find_open: bool,
    finding: Option<Finding>,
    pub(super) reframing: super::reframe::Reframing,
    pub(super) stopping: Option<bool>,
    pub(super) pattern_picked: Option<(String, String, usize)>,
    tab: Tab,
    effect_picked: Option<usize>,
    effect_shut: bool,
    effects_seen: Option<(String, Vec<Effect>)>,
    marks: Vec<(usize, Option<Part>, EffectValue, KeyMark)>,
    watched: Option<(std::sync::Weak<Project>, Vec<String>)>,
    timeline: vidcut_core::model::TimelineSpace,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Tab {
    #[default]
    Video,
    Audio,
    Effects,
}

impl Tab {
    const ALL: [Tab; 3] = [Tab::Video, Tab::Audio, Tab::Effects];

    fn name(self) -> &'static str {
        match self {
            Tab::Video => "Video",
            Tab::Audio => "Audio",
            Tab::Effects => "Effects",
        }
    }
}

#[derive(Debug)]
struct Naming {
    clip: String,
    node: String,
    pattern: usize,
    text: String,
}

#[derive(Debug)]
struct Tinted {
    clip: String,
    effect: usize,
    from: [u8; 3],
    to: [u8; 3],
    since: Option<Instant>,
}

#[derive(Debug)]
struct Recolored {
    clip: String,
    param: &'static str,
    from: [u8; 3],
    to: [u8; 3],
    since: Option<Instant>,
}

struct ColorRow {
    label: &'static str,
    param: &'static str,
    stored: [u8; 3],
    usual: [u8; 3],
}

fn color_rows(c: &Clip) -> Vec<ColorRow> {
    let row = |label, param, stored, usual| ColorRow {
        label,
        param,
        stored,
        usual,
    };
    let u = Gradient::default();
    match &c.generator {
        Some(Generator::SolidColor { color }) => vec![row("Color", "color", *color, [0, 0, 0])],
        Some(Generator::FourColorGradient(g)) => vec![
            row("Upper Left Color", "upper_left", g.upper_left, u.upper_left),
            row(
                "Upper Right Color",
                "upper_right",
                g.upper_right,
                u.upper_right,
            ),
            row("Lower Left Color", "lower_left", g.lower_left, u.lower_left),
            row(
                "Lower Right Color",
                "lower_right",
                g.lower_right,
                u.lower_right,
            ),
        ],
        _ => Vec::new(),
    }
}

enum Act {
    Hold(Key, f64),
    Drag(Key, f64),
    Land(Key),
    Put(Key, f64),
    Edit(Key, f64),
    Release(Key),
    Compress(bool),
    Denoise(bool),
    Reverb(bool),
    Direction(Direction),
    SpeedEase(Ease),
    Ripple(bool),
    FullSpeed,
    Retime(ClipRetime),
    Mute(bool),
    PanOn(bool),
    Link(bool),
    Flips([Option<bool>; 2]),
    Zooming(bool),
    Boxes,
    Ease(Ease),
    Mode(CompositeMode),
    Scaling(ClipScaling),
    Follow(Option<PathFollow>),
    Swap,
    Clear(PictureTool),
    Switch(PictureTool, bool),
    Unkey(Key),
    Step(Key, i64),
    Toggle(Key),
    KeyEase(Key, Ease),
    ResetChannel(Field),
    ResetCenter(Axis),
    EffectSet(usize, Value),
    EffectStep(usize, i64),
    EffectKey(usize, Option<Ease>),
    GroupStep(PictureTool, i64),
    GroupKey(PictureTool, Option<Ease>),
    EffectReset(usize),
    EffectRemove(usize),
    EffectMove(usize, usize),
    EffectOpen(usize),
    Tab(Tab),
    Tint(usize, [u8; 3], [u8; 3]),
    NodeReset,
    NodeActive,
    ViewOn(Option<usize>),
    Element(u8),
}

fn param_name(key: Key) -> Option<&'static str> {
    match key {
        Key::Volume => Some("volume"),
        Key::Pan => Some("pan"),
        Key::Picture(f) => f.channel().map(PictureValue::name),
        Key::Speed => Some("speed"),
        Key::Center(Axis::X) => Some("center_x"),
        Key::Center(Axis::Y) => Some("center_y"),
        _ => None,
    }
}

fn key_clips(key: Key, (chosen, sounds, paced): Lists<'_>) -> Vec<String> {
    match key {
        Key::Volume | Key::Pan => sounds.iter().map(|s| s.id.clone()).collect(),
        Key::Picture(_) => chosen.iter().map(|c| c.id.clone()).collect(),
        Key::Center(_) => chosen.iter().take(1).map(|c| c.id.clone()).collect(),
        Key::Speed => paced.iter().map(|c| c.id.clone()).collect(),
        _ => Vec::new(),
    }
}

fn gradient_of(c: &Clip) -> Option<&Gradient> {
    match &c.generator {
        Some(Generator::FourColorGradient(g)) => Some(g),
        _ => None,
    }
}

fn ebu_level_of(c: &Clip) -> Option<EbuLevel> {
    match &c.generator {
        Some(Generator::EbuColorBar { level }) => Some(*level),
        _ => None,
    }
}

fn ebu_level_label(level: EbuLevel) -> &'static str {
    match level {
        EbuLevel::Percent75 => "75% (SMPTE)",
        EbuLevel::Percent100 => "100%",
    }
}

fn key_times(c: &Clip, key: Key) -> Vec<i64> {
    let keys = match key {
        Key::Volume => c.audio.as_ref().map(|a| a.gain_keys.clone()),
        Key::Pan => c.audio.as_ref().map(|a| a.pan_keys.clone()),
        Key::Picture(f) => f
            .channel()
            .and_then(|v| c.picture.as_ref().map(|pic| pic.keys_of(v).to_vec())),
        Key::Center(axis) => gradient_of(c).map(|g| g.keys(axis).to_vec()),
        Key::Speed => c.speed.as_ref().map(Speed::keyframes),
        _ => None,
    };
    keys.unwrap_or_default()
        .iter()
        .map(|k| c.key_time(k.frame).round() as i64)
        .collect()
}

pub(super) fn label(ui: &mut egui::Ui, text: &str, set: bool) {
    let c = theme::colors();
    ui.label(RichText::new(text).color(if set { c.accent } else { c.text_dim }));
}

fn reset(ui: &mut egui::Ui, shown: bool) -> bool {
    let r = ui.add_visible(
        shown,
        egui::Button::new(ARROW_COUNTER_CLOCKWISE).frame(false),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, shown, "Reset"));
    r.clicked()
}

fn number(
    ui: &mut egui::Ui,
    f: Field,
    i: &Inspector,
    p: &Project,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let first = &chosen[0];
    let several = chosen.len() > 1;
    let keyed = f
        .channel()
        .is_some_and(|v| chosen.iter().any(|c| c.stored.has_keys(v)));
    let off = several && keyed;
    let set = !off && (keyed || chosen.iter().any(|c| !f.is_usual(&c.stored)));
    let shown = f.read(&first.shown, &first.shape, Some(first.frame));
    let range = f.range(&first.shape);
    let keys = key_mark(f, p, at, chosen);
    field(
        ui,
        Key::Picture(f),
        i,
        (set, shown, range),
        keyed_look(off),
        keys,
        acts,
    );
}

fn key_mark(f: Field, p: &Project, at: i64, chosen: &[Chosen]) -> Option<KeyMark> {
    f.channel().filter(|_| chosen.len() == 1).and_then(|v| {
        let c = p.clip(&chosen[0].id)?;
        let picture = c.picture.clone().unwrap_or_default();
        Some(mark(c, &picture.keys_of(v), at))
    })
}

fn pair_row(
    ui: &mut egui::Ui,
    (name, [a, b], link): (&str, [Field; 2], Option<bool>),
    i: &Inspector,
    p: &Project,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let first = &chosen[0];
    let keyed = a
        .channel()
        .is_some_and(|v| chosen.iter().any(|c| c.stored.has_keys(v)));
    let look = keyed_look(chosen.len() > 1 && keyed);
    let moved = chosen
        .iter()
        .any(|c| !a.is_usual(&c.stored) || !b.is_usual(&c.stored));
    let set = !look.off && (keyed || moved);
    label(ui, name, set);
    ui.horizontal(|ui| {
        if look.off {
            ui.disable();
        }
        let number_box = |ui: &mut egui::Ui, f: Field, acts: &mut Vec<Act>| {
            let shown = f.read(&first.shown, &first.shape, Some(first.frame));
            let range = f.range(&first.shape);
            drag(ui, Key::Picture(f), i, (shown, range), &look, acts);
        };
        number_box(ui, a, acts);
        if let Some(lit) = link {
            link_button(ui, lit, acts);
        }
        number_box(ui, b, acts);
        if let Some(keys) = key_mark(a, p, at, chosen) {
            key_acts(ui, Key::Picture(a), &keys, acts);
        }
    });
    if reset(ui, set || look.dead_reset) && !look.dead_reset {
        acts.push(Act::ResetChannel(a));
    }
    ui.end_row();
}

fn link_button(ui: &mut egui::Ui, lit: bool, acts: &mut Vec<Act>) {
    if link_toggle(ui, lit) {
        acts.push(Act::Link(!lit));
    }
}

pub(super) fn link_toggle(ui: &mut egui::Ui, lit: bool) -> bool {
    let icon = if lit { LINK_SIMPLE } else { LINK_SIMPLE_BREAK };
    let b = ui.add(egui::Button::selectable(lit, icon));
    b.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, lit, "Link Zoom"));
    b.clicked()
}

fn keyed_look(off: bool) -> Look<'static> {
    Look {
        off,
        why: off.then_some("Select one clip to change its keyframes"),
        dead_reset: off,
        ..Look::default()
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct KeyMark {
    on: bool,
    prev: bool,
    next: bool,
}

pub(super) enum KeyClick {
    Step(i64),
    Toggle,
    Ease(Ease),
}

pub(super) fn key_diamond(on: bool) -> egui::Button<'static> {
    tinted_diamond(on, theme::KEY_ON)
}

fn tinted_diamond(on: bool, color: egui::Color32) -> egui::Button<'static> {
    let icon = RichText::new(DIAMOND);
    let icon = if on { icon.color(color) } else { icon };
    egui::Button::selectable(on, icon).frame(false)
}

pub(super) fn key_buttons(
    ui: &mut egui::Ui,
    keys: &KeyMark,
    eases: &[Ease],
    now: Option<Ease>,
) -> Option<KeyClick> {
    let mut click = None;
    let prev = ui.add_enabled(keys.prev, egui::Button::new(CARET_LEFT).frame(false));
    if prev.clicked() {
        click = Some(KeyClick::Step(-1));
    }
    let diamond = ui.add(key_diamond(keys.on));
    if diamond.clicked() {
        click = Some(KeyClick::Toggle);
    }
    if keys.on && !eases.is_empty() {
        diamond.context_menu(|ui| {
            for &e in eases {
                let text = match now {
                    Some(n) if n == e => format!("{CHECK}  {}", ease_label(e)),
                    Some(_) => format!("     {}", ease_label(e)),
                    None => ease_label(e).to_string(),
                };
                if ui.button(text).clicked() {
                    click = Some(KeyClick::Ease(e));
                }
            }
        });
    }
    let next = ui.add_enabled(keys.next, egui::Button::new(CARET_RIGHT).frame(false));
    if next.clicked() {
        click = Some(KeyClick::Step(1));
    }
    click
}

pub(super) fn next_key(times: impl Iterator<Item = i64>, at: i64, dir: i64) -> Option<i64> {
    if dir < 0 {
        times.filter(|t| *t < at).max()
    } else {
        times.filter(|t| *t > at).min()
    }
}

fn frame_mark(keys: &[Keyframe], at: i64) -> KeyMark {
    KeyMark {
        on: keys.iter().any(|k| k.frame == at),
        prev: keys.iter().any(|k| k.frame < at),
        next: keys.iter().any(|k| k.frame > at),
    }
}

pub(super) fn mark(c: &Clip, keys: &[Keyframe], at: i64) -> KeyMark {
    let time = |k: &Keyframe| c.key_time(k.frame).round() as i64;
    KeyMark {
        on: keys.iter().any(|k| time(k) == at),
        prev: keys.iter().any(|k| time(k) < at),
        next: keys.iter().any(|k| time(k) > at),
    }
}

fn effect_marks(c: &Clip, at: i64) -> Vec<KeyMark> {
    let effects = c.picture.as_ref().map_or(&[][..], |p| &p.effects);
    effects
        .iter()
        .map(|e| {
            let keys: Vec<Keyframe> = e.keys.iter().flat_map(|k| k.keys.clone()).collect();
            mark(c, &keys, at)
        })
        .collect()
}

fn speed_mark(c: &Clip, keys: &[Keyframe], at: i64) -> KeyMark {
    let inside: Vec<Keyframe> = keys
        .iter()
        .copied()
        .filter(|k| (c.start..c.end()).contains(&(c.key_time(k.frame).round() as i64)))
        .collect();
    KeyMark {
        on: mark(c, keys, at).on,
        ..mark(c, &inside, at)
    }
}

fn drag(
    ui: &mut egui::Ui,
    f: Key,
    i: &Inspector,
    (shown, range): (f64, RangeInclusive<f64>),
    look: &Look<'_>,
    acts: &mut Vec<Act>,
) {
    let held = i.held.as_ref().filter(|h| h.field == f);
    let mut v = held.map_or(shown, |h| h.value);
    let before = v;
    let (fewest, most) = f.decimals();
    let r = ui
        .push_id(f, |ui| {
            let mut drag = egui::DragValue::new(&mut v)
                .update_while_editing(false)
                .clamp_existing_to_range(false)
                .range(range)
                .speed(look.speed.unwrap_or_else(|| f.speed()))
                .min_decimals(fewest)
                .max_decimals(most)
                .prefix(f.prefix())
                .suffix(f.suffix())
                .custom_parser(typed)
                .min_size(vec2(FIELD_WIDTH, ui.spacing().interact_size.y));
            let axis = match f {
                Key::Node(_, _, a) | Key::Part(_, _, _, a) => a,
                _ => 0,
            };
            if let Some(u) = look.units.map(|u| u[axis]) {
                drag = drag
                    .custom_formatter(move |n, d| {
                        egui::emath::format_with_decimals_in_range(n * u, d)
                    })
                    .custom_parser(move |t| typed(t).map(|x| x / u));
            }
            if let Some((p, dropped)) = look.timecode {
                let now = p.length_timecode(before.round() as i64);
                drag = drag
                    .custom_formatter(|n, _| p.length_timecode(n.round() as i64))
                    .custom_parser(move |t| frames(p, t, &now, dropped));
            }
            ui.add(drag)
        })
        .inner;
    let r = match look.why {
        Some(why) => r.on_disabled_hover_text(why),
        None => r,
    };
    if r.drag_started() {
        acts.push(Act::Hold(f, before));
    }
    if r.dragged() && r.changed() {
        acts.push(Act::Drag(f, v));
    }
    if r.drag_stopped() || (held.is_some_and(|h| h.dragging) && !r.dragged()) {
        acts.push(Act::Land(f));
    } else if r.changed() && !r.dragged() {
        acts.push(Act::Put(f, v));
    } else if r.has_focus() {
        acts.push(Act::Edit(f, v));
    } else if held.is_some() && !r.dragged() {
        acts.push(Act::Release(f));
    }
}

fn key_acts(ui: &mut egui::Ui, f: Key, keys: &KeyMark, acts: &mut Vec<Act>) {
    let linear = matches!(f, Key::Picture(Field::AnchorX | Field::AnchorY));
    let eases: &[Ease] = if linear { &[] } else { &Ease::ALL };
    match key_buttons(ui, keys, eases, None) {
        Some(KeyClick::Step(dir)) => acts.push(Act::Step(f, dir)),
        Some(KeyClick::Toggle) => acts.push(Act::Toggle(f)),
        Some(KeyClick::Ease(e)) => acts.push(Act::KeyEase(f, e)),
        None => {}
    }
}

fn field(
    ui: &mut egui::Ui,
    f: Key,
    i: &Inspector,
    (set, shown, range): (bool, f64, RangeInclusive<f64>),
    look: Look<'_>,
    keys: Option<KeyMark>,
    acts: &mut Vec<Act>,
) {
    label(ui, f.label(), set);
    field_rest(ui, f, i, (set, shown, range), look, keys, acts);
}

fn field_rest(
    ui: &mut egui::Ui,
    f: Key,
    i: &Inspector,
    (set, shown, range): (bool, f64, RangeInclusive<f64>),
    look: Look<'_>,
    keys: Option<KeyMark>,
    acts: &mut Vec<Act>,
) {
    ui.horizontal(|ui| {
        if look.off {
            ui.disable();
        }
        drag(ui, f, i, (shown, range), &look, acts);
        if let Some(keys) = keys {
            key_acts(ui, f, &keys, acts);
        }
    });
    if reset(ui, set || look.dead_reset) && !look.dead_reset {
        acts.push(match f {
            Key::Volume | Key::Pan => Act::Unkey(f),
            Key::Picture(field) if field.channel().is_some() => Act::ResetChannel(field),
            Key::Center(axis) => Act::ResetCenter(axis),
            f => Act::Put(f, f.usual()),
        });
    }
    ui.end_row();
}

fn shut_group(ui: &mut egui::Ui, name: &str) {
    ui.add_enabled_ui(false, |ui| {
        let id = ui.make_persistent_id(("inspector-shut", name));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| ui.label(RichText::new(name).strong()))
            .body(|_| {});
    });
}

fn group<R>(
    ui: &mut egui::Ui,
    name: &str,
    header: impl FnOnce(&mut egui::Ui) -> R,
    rows: impl FnOnce(&mut egui::Ui),
) -> R {
    switched_group(ui, name, None, header, rows).1
}

pub(super) fn switched_group<R>(
    ui: &mut egui::Ui,
    name: &str,
    switch: Option<bool>,
    header: impl FnOnce(&mut egui::Ui) -> R,
    rows: impl FnOnce(&mut egui::Ui),
) -> (Option<bool>, R) {
    switched_fold(ui, name, switch, header, |ui| {
        egui::Grid::new(("inspector-rows", name))
            .num_columns(3)
            .min_col_width(84.0)
            .spacing([8.0, 6.0])
            .show(ui, rows);
    })
}

pub(super) fn switched_fold<R>(
    ui: &mut egui::Ui,
    name: &str,
    switch: Option<bool>,
    header: impl FnOnce(&mut egui::Ui) -> R,
    body: impl FnOnce(&mut egui::Ui),
) -> (Option<bool>, R) {
    let id = ui.make_persistent_id(("inspector", name));
    let (_, header, _) =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
            .show_header(ui, |ui| {
                let flipped = switch.and_then(|now| {
                    let mut on = now;
                    ui.checkbox(&mut on, "").clicked().then_some(on)
                });
                ui.label(RichText::new(name).strong());
                (flipped, header(ui))
            })
            .body(body);
    header.inner
}

fn section(
    ui: &mut egui::Ui,
    (name, tool): (&str, PictureTool),
    (set, switch, keys): (bool, Option<bool>, Option<KeyMark>),
    acts: &mut Vec<Act>,
    rows: impl FnOnce(&mut egui::Ui, &mut Vec<Act>),
) {
    let header = |ui: &mut egui::Ui| {
        let click = keys
            .as_ref()
            .and_then(|k| key_buttons(ui, k, &Ease::ALL, None));
        let reset = ui
            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(set, egui::Button::new("Reset")).clicked()
            })
            .inner;
        (reset, click)
    };
    let (flipped, (cleared, click)) = switched_group(ui, name, switch, header, |ui| rows(ui, acts));
    if let Some(on) = flipped {
        acts.push(Act::Switch(tool, on));
    }
    if cleared {
        acts.push(Act::Clear(tool));
    }
    match click {
        Some(KeyClick::Step(dir)) => acts.push(Act::GroupStep(tool, dir)),
        Some(KeyClick::Toggle) => acts.push(Act::GroupKey(tool, None)),
        Some(KeyClick::Ease(e)) => acts.push(Act::GroupKey(tool, Some(e))),
        None => {}
    }
}

fn group_values(tool: PictureTool) -> &'static [PictureValue] {
    match tool {
        PictureTool::Transform => &[
            PictureValue::Zoom,
            PictureValue::Position,
            PictureValue::Rotation,
            PictureValue::Anchor,
            PictureValue::Pitch,
            PictureValue::Yaw,
        ],
        PictureTool::Crop => &[
            PictureValue::CropLeft,
            PictureValue::CropRight,
            PictureValue::CropTop,
            PictureValue::CropBottom,
            PictureValue::CropSoftness,
        ],
        PictureTool::Composite => &[PictureValue::Opacity],
        PictureTool::DynamicZoom | PictureTool::Composition | PictureTool::Stabilization => &[],
    }
}

fn value_times(c: &Clip, v: PictureValue) -> Vec<i64> {
    let keys = (c.picture.as_ref()).map_or_else(Vec::new, |pic| pic.keys_of(v).into_owned());
    keys.iter()
        .map(|k| c.key_time(k.frame).round() as i64)
        .collect()
}

fn group_mark(tool: PictureTool, p: &Project, at: i64, chosen: &[Chosen]) -> Option<KeyMark> {
    let [one] = chosen else {
        return None;
    };
    let c = p.clip(&one.id)?;
    let keys: Vec<Keyframe> = group_values(tool)
        .iter()
        .flat_map(|v| {
            (c.picture.as_ref()).map_or_else(Vec::new, |pic| pic.keys_of(*v).into_owned())
        })
        .collect();
    Some(mark(c, &keys, at))
}

fn transform(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let first = &chosen[0];
    let set = chosen
        .iter()
        .any(|c| uses(&c.shown, PictureTool::Transform));
    let keys = group_mark(PictureTool::Transform, p, at, chosen);
    section(
        ui,
        ("Transform", PictureTool::Transform),
        (set, Some(!first.shown.transform_off), keys),
        acts,
        |ui, acts| {
            let linked = first.shown.zoom_link != Some(false);
            let zoom = if linked {
                [Field::Zoom, Field::LinkedZoomY]
            } else {
                [Field::ZoomX, Field::ZoomY]
            };
            let rows = [
                ("Zoom", zoom, Some(linked)),
                ("Position", [Field::X, Field::Y], None),
            ];
            for row in rows {
                pair_row(ui, row, i, p, at, chosen, acts);
            }
            number(ui, Field::Rotation, i, p, at, chosen, acts);
            let anchor = ("Anchor Point", [Field::AnchorX, Field::AnchorY], None);
            pair_row(ui, anchor, i, p, at, chosen, acts);
            number(ui, Field::Pitch, i, p, at, chosen, acts);
            number(ui, Field::Yaw, i, p, at, chosen, acts);
            let flipped = chosen
                .iter()
                .any(|c| c.shown.flip_horizontal || c.shown.flip_vertical);
            label(ui, "Flip", flipped);
            ui.horizontal(|ui| {
                let p = &first.shown;
                for (k, icon, text, on) in [
                    (0, FLIP_HORIZONTAL, "Horizontal", p.flip_horizontal),
                    (1, FLIP_VERTICAL, "Vertical", p.flip_vertical),
                ] {
                    let b = egui::Button::selectable(on, format!("{icon} {text}"));
                    if ui.add(b).clicked() {
                        let mut to = [None; 2];
                        to[k] = Some(!on);
                        acts.push(Act::Flips(to));
                    }
                }
            });
            if reset(ui, flipped) {
                acts.push(Act::Flips([Some(false); 2]));
            }
            ui.end_row();
        },
    );
}

fn path_option_label(o: &PathOption) -> String {
    let base = format!("{} - {} - {}", o.clip_name, o.node, o.pattern_name);
    match o.has_path {
        true => base,
        false => format!("{base} (Empty)"),
    }
}

fn mask_value_json(m: &EffectMask) -> Value {
    json!({
        "on": m.on,
        "shape": m.shape,
        "center": m.center,
        "size": m.size,
        "points": m.points,
        "rotation": m.rotation,
        "soft": m.soft,
        "invert": m.invert,
        "follow": m.follow.as_ref().map_or(Value::Null, super::placing::follow_json),
    })
}

fn follow_picker(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    current: Option<&PathFollow>,
    paths: &[PathOption],
) -> Option<Option<PathFollow>> {
    let mut picked = None;
    let shown = match current {
        None => "None".to_string(),
        Some(f) => paths
            .iter()
            .find(|o| o.clip == f.clip && o.node == f.node && o.pattern == f.pattern)
            .map(path_option_label)
            .unwrap_or_else(|| format!("{} - {} #{}", f.clip, f.node, f.pattern)),
    };
    egui::ComboBox::from_id_salt(id)
        .width(170.0)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            if ui.selectable_label(current.is_none(), "None").clicked() && current.is_some() {
                picked = Some(None);
            }
            for opt in paths {
                let active = current.is_some_and(|f| {
                    f.clip == opt.clip && f.node == opt.node && f.pattern == opt.pattern
                });
                if ui
                    .selectable_label(active, path_option_label(opt))
                    .clicked()
                    && !active
                {
                    let next = match current {
                        Some(f) => PathFollow {
                            clip: opt.clip.clone(),
                            node: opt.node.clone(),
                            pattern: opt.pattern,
                            ..f.clone()
                        },
                        None => PathFollow::new(opt.clip.clone(), opt.node.clone(), opt.pattern),
                    };
                    picked = Some(Some(next));
                }
            }
        });
    picked
}

fn follow_rows(ui: &mut egui::Ui, f: &PathFollow) -> Option<PathFollow> {
    let mut next = f.clone();
    let mut dirty = false;
    label(ui, "Track", true);
    ui.horizontal(|ui| {
        dirty |= ui.toggle_value(&mut next.position, "Position").changed();
        dirty |= ui.toggle_value(&mut next.scale, "Scale").changed();
        dirty |= ui.toggle_value(&mut next.rotation, "Rotation").changed();
        dirty |= ui.toggle_value(&mut next.relative, "Relative").changed();
    });
    ui.end_row();
    label(ui, "Offset", next.offset != [0.0, 0.0]);
    ui.horizontal(|ui| {
        for v in &mut next.offset {
            dirty |= ui
                .add(
                    egui::DragValue::new(v)
                        .speed(0.005)
                        .range(-10.0..=10.0)
                        .fixed_decimals(3),
                )
                .changed();
        }
    });
    if reset(ui, next.offset != [0.0, 0.0]) {
        next.offset = [0.0, 0.0];
        dirty = true;
    }
    ui.end_row();
    dirty.then_some(next)
}

fn follow_section(ui: &mut egui::Ui, p: &Project, chosen: &[Chosen], acts: &mut Vec<Act>) {
    let first = &chosen[0];
    let current = first.shown.follow.as_ref();
    let any = chosen.iter().any(|c| c.shown.follow.is_some());
    let paths: Vec<PathOption> = available_paths(p)
        .into_iter()
        .filter(|o| !chosen.iter().any(|c| c.id == o.clip))
        .collect();
    let switch = current.map(|f| f.on);
    let header = |ui: &mut egui::Ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled(any, egui::Button::new("Reset")).clicked()
        })
        .inner
    };
    let mut next: Option<Option<PathFollow>> = None;
    let (toggled, cleared) = switched_group(ui, "Follow Path", switch, header, |ui| {
        label(ui, "Path", current.is_some());
        if let Some(pick) = follow_picker(ui, "inspector-follow-path", current, &paths) {
            next = Some(pick);
        }
        ui.end_row();
        if let Some(f) = current
            && let Some(updated) = follow_rows(ui, f)
        {
            next = Some(Some(updated));
        }
    });
    if cleared {
        acts.push(Act::Follow(None));
    } else if let Some(on) = toggled
        && let Some(f) = current
    {
        acts.push(Act::Follow(Some(PathFollow { on, ..f.clone() })));
    } else if let Some(pick) = next {
        acts.push(Act::Follow(pick));
    }
}

fn crop(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let set = chosen.iter().any(|c| uses(&c.shown, PictureTool::Crop));
    let switch = Some(!chosen[0].shown.crop_off);
    let keys = group_mark(PictureTool::Crop, p, at, chosen);
    section(
        ui,
        ("Crop", PictureTool::Crop),
        (set, switch, keys),
        acts,
        |ui, acts| {
            for f in [
                Field::Left,
                Field::Right,
                Field::Top,
                Field::Bottom,
                Field::Softness,
            ] {
                number(ui, f, i, p, at, chosen, acts);
            }
        },
    );
}

fn composite(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    at: i64,
    chosen: &[Chosen],
    acts: &mut Vec<Act>,
) {
    let set = chosen
        .iter()
        .any(|c| uses(&c.shown, PictureTool::Composite));
    let section_name = ("Composite", PictureTool::Composite);
    let keys = group_mark(PictureTool::Composite, p, at, chosen);
    section(ui, section_name, (set, None, keys), acts, |ui, acts| {
        let now = chosen[0].shown.mode();
        let mixed = chosen
            .iter()
            .any(|c| c.shown.mode() != CompositeMode::Normal);
        label(ui, "Composite Mode", mixed);
        egui::ComboBox::from_id_salt("inspector-mode")
            .selected_text(mode_label(now))
            .show_ui(ui, |ui| {
                for m in CompositeMode::ALL {
                    if ui.selectable_label(m == now, mode_label(m)).clicked() {
                        acts.push(Act::Mode(m));
                    }
                }
            });
        if reset(ui, mixed) {
            acts.push(Act::Mode(CompositeMode::Normal));
        }
        ui.end_row();
        number(ui, Field::Opacity, i, p, at, chosen, acts);
    });
}

fn scaling(ui: &mut egui::Ui, chosen: &[Chosen], acts: &mut Vec<Act>) {
    let now = chosen[0].shown.scaling;
    let set = chosen.iter().any(|c| !c.shown.scaling.is_project());
    let header = |ui: &mut egui::Ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled(set, egui::Button::new("Reset")).clicked()
        })
        .inner
    };
    let cleared = group(ui, "Scaling", header, |ui| {
        label(ui, "Scaling", set);
        egui::ComboBox::from_id_salt("inspector-scaling")
            .selected_text(now.title())
            .show_ui(ui, |ui| {
                for s in ClipScaling::ALL {
                    if ui.selectable_label(s == now, s.title()).clicked() && s != now {
                        acts.push(Act::Scaling(s));
                    }
                }
            });
        if reset(ui, set) {
            acts.push(Act::Scaling(ClipScaling::Project));
        }
        ui.end_row();
    });
    if cleared {
        acts.push(Act::Scaling(ClipScaling::Project));
    }
}

fn dynamic_zoom(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    at: i64,
    chosen: &[Chosen],
    boxes: bool,
    acts: &mut Vec<Act>,
) {
    let zooms: Vec<DynamicZoom> = chosen.iter().filter_map(|c| c.shown.dynamic_zoom).collect();
    let on = !zooms.is_empty();
    let first = chosen[0].shown.dynamic_zoom;
    let section_name = ("Dynamic Zoom", PictureTool::DynamicZoom);
    section(ui, section_name, (on, None, None), acts, |ui, acts| {
        label(ui, "Dynamic Zoom", on);
        dialog::switch(ui, |ui| {
            if ui
                .add(egui::Button::selectable(first.is_none(), "Off"))
                .clicked()
                && on
            {
                acts.push(Act::Zooming(false));
            }
            if ui
                .add(egui::Button::selectable(first.is_some(), "On"))
                .clicked()
                && zooms.len() < chosen.len()
            {
                acts.push(Act::Zooming(true));
            }
        });
        if reset(ui, on) {
            acts.push(Act::Zooming(false));
        }
        ui.end_row();
        for f in [
            Field::StartZoom,
            Field::StartX,
            Field::StartY,
            Field::EndZoom,
            Field::EndX,
            Field::EndY,
        ] {
            number(ui, f, i, p, at, chosen, acts);
        }
        let eased = zooms.iter().any(|z| z.ease != Ease::Linear);
        label(ui, "Ease", eased);
        ui.add_enabled_ui(first.is_some(), |ui| {
            let now = first.map_or(Ease::Linear, |z| z.ease);
            egui::ComboBox::from_id_salt("inspector-ease")
                .selected_text(ease_label(now))
                .show_ui(ui, |ui| {
                    for e in Ease::ALL {
                        if ui.selectable_label(e == now, ease_label(e)).clicked() {
                            acts.push(Act::Ease(e));
                        }
                    }
                });
        });
        if reset(ui, eased) {
            acts.push(Act::Ease(Ease::Linear));
        }
        ui.end_row();
        label(ui, "", false);
        ui.horizontal(|ui| {
            let show = egui::Button::selectable(boxes, "Show Boxes");
            if ui.add(show).clicked() {
                acts.push(Act::Boxes);
            }
            if ui.add_enabled(on, egui::Button::new("Swap")).clicked() {
                acts.push(Act::Swap);
            }
        });
        ui.end_row();
    });
}

fn rows(ui: &mut egui::Ui, salt: (usize, &str), rows: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(("inspector-effect-rows", salt))
        .num_columns(3)
        .min_col_width(84.0)
        .spacing([8.0, 6.0])
        .show(ui, rows);
}

fn fold(ui: &mut egui::Ui, (n, name): (usize, &str), body: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(name)
        .id_salt(("inspector-effect", n, name))
        .default_open(false)
        .show(ui, |ui| rows(ui, (n, name), body));
}

fn icon(ui: &mut egui::Ui, text: &str, name: &str, on: bool) -> bool {
    ui.add_enabled(on, egui::Button::new(text).frame(false))
        .on_hover_text(name)
        .clicked()
}

fn knob(ui: &mut egui::Ui, i: &Inspector, (n, k): (usize, Knob), e: &Effect, acts: &mut Vec<Act>) {
    knob_if(ui, i, (n, k, true), e, acts);
}

fn knob_if(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, k, active): (usize, Knob, bool),
    e: &Effect,
    acts: &mut Vec<Act>,
) {
    let shown = k.read(e);
    let dial = k.dial();
    let values = (shown != dial.usual, shown, dial.range);
    let found = match slot_node(n) {
        Some(_) => k.value_of(e),
        None => k.keyed_value(e),
    };
    let keys = found.and_then(|(v, _)| i.mark_of(n, v));
    field(
        ui,
        Key::Effect(n, k),
        i,
        values,
        Look {
            off: !active,
            ..Look::default()
        },
        keys,
        acts,
    );
}

fn check(ui: &mut egui::Ui, shown: (usize, &str, bool, bool), put: &str, acts: &mut Vec<Act>) {
    check_if(ui, shown, (put, true), acts);
}

fn check_if(
    ui: &mut egui::Ui,
    (n, name, now, usual): (usize, &str, bool, bool),
    (put, active): (&str, bool),
    acts: &mut Vec<Act>,
) {
    let set = |on: bool| {
        let mut params = json!({});
        params[put] = json!(on);
        Act::EffectSet(n, params)
    };
    label(ui, name, now != usual);
    let mut on = now;
    if ui
        .add_enabled(active, egui::Checkbox::new(&mut on, ""))
        .clicked()
    {
        acts.push(set(on));
    }
    if reset(ui, active && now != usual) {
        acts.push(set(usual));
    }
    ui.end_row();
}

fn border_row(ui: &mut egui::Ui, n: usize, now: Border, acts: &mut Vec<Act>) {
    label(ui, "Border Type", now != Border::default());
    egui::ComboBox::from_id_salt(("inspector-border", n))
        .selected_text(border_label(now))
        .show_ui(ui, |ui| {
            for b in Border::ALL {
                if ui.selectable_label(b == now, border_label(b)).clicked() && b != now {
                    acts.push(Act::EffectSet(n, json!({ "border": b })));
                }
            }
        });
    if reset(ui, now != Border::default()) {
        let b = Border::default();
        acts.push(Act::EffectSet(n, json!({ "border": b })));
    }
    ui.end_row();
}

fn gaussian_main(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &GaussianBlur),
    acts: &mut Vec<Act>,
) {
    let gaussian = |ui: &mut egui::Ui, k: GaussianKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Gaussian(k)), e, acts);
    };
    label(ui, "Split Horizontal and Vertical", g.split);
    let mut split = g.split;
    if ui.checkbox(&mut split, "").clicked() {
        acts.push(Act::EffectSet(n, json!({ "split": split })));
    }
    if reset(ui, g.split) {
        acts.push(Act::EffectSet(n, json!({ "split": false })));
    }
    ui.end_row();
    let strengths: &[GaussianKnob] = if g.split {
        &[
            GaussianKnob::HorizontalStrength,
            GaussianKnob::VerticalStrength,
        ]
    } else {
        &[GaussianKnob::Strength]
    };
    for &k in strengths {
        gaussian(ui, k, acts);
    }
}

fn gaussian_folds(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &GaussianBlur),
    acts: &mut Vec<Act>,
) {
    let gaussian = |ui: &mut egui::Ui, k: GaussianKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Gaussian(k)), e, acts);
    };
    fold(ui, (n, "Horizontal Channel Adjustment"), |ui| {
        for c in 0..CHANNELS.len() {
            gaussian(ui, GaussianKnob::Horizontal(c), acts);
        }
    });
    fold(ui, (n, "Vertical Channel Adjustment"), |ui| {
        for c in 0..CHANNELS.len() {
            gaussian(ui, GaussianKnob::Vertical(c), acts);
        }
    });
    fold(ui, (n, "Advanced Controls"), |ui| {
        border_row(ui, n, g.edge(), acts);
    });
}

fn cell_label(s: CellShape) -> &'static str {
    match s {
        CellShape::Square => "Square",
        CellShape::Hexagon => "Hexagon",
        CellShape::Triangle => "Triangle",
    }
}

fn mosaic_main(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, m): (usize, &Effect, &MosaicBlur),
    acts: &mut Vec<Act>,
) {
    let mosaic = |ui: &mut egui::Ui, k: MosaicKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Mosaic(k)), e, acts);
    };
    mosaic(ui, MosaicKnob::Frequency, acts);
    mosaic(ui, MosaicKnob::Smooth, acts);
    let now = m.shape();
    label(ui, "Cell Shape", now != CellShape::default());
    dialog::switch(ui, |ui| {
        for s in CellShape::ALL {
            if ui.selectable_label(s == now, cell_label(s)).clicked() && s != now {
                acts.push(Act::EffectSet(n, json!({ "cell_shape": s })));
            }
        }
    });
    if reset(ui, now != CellShape::default()) {
        let s = CellShape::default();
        acts.push(Act::EffectSet(n, json!({ "cell_shape": s })));
    }
    ui.end_row();
    mosaic(ui, MosaicKnob::Aliasing, acts);
}

fn mosaic_folds(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, m): (usize, &Effect, &MosaicBlur),
    acts: &mut Vec<Act>,
) {
    let mosaic = |ui: &mut egui::Ui, k: MosaicKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Mosaic(k)), e, acts);
    };
    fold(ui, (n, "Advanced Controls"), |ui| {
        for k in [
            MosaicKnob::XOffset,
            MosaicKnob::YOffset,
            MosaicKnob::Aspect,
            MosaicKnob::PositionX,
            MosaicKnob::PositionY,
        ] {
            mosaic(ui, k, acts);
        }
        border_row(ui, n, m.edge(), acts);
        check(
            ui,
            (n, "Antialias Result", m.antialias, false),
            "antialias",
            acts,
        );
        check(
            ui,
            (n, "Blur Alpha", m.blurs_alpha(), true),
            "blur_alpha",
            acts,
        );
        check(
            ui,
            (n, "Whole Cells Only", m.whole_cells, false),
            "whole_cells",
            acts,
        );
    });
}

fn choice_row<T: Copy + PartialEq + serde::Serialize>(
    ui: &mut egui::Ui,
    row: (usize, &str, &str),
    values: (T, T),
    (all, text): (&[T], fn(T) -> &'static str),
    acts: &mut Vec<Act>,
) {
    grouped_choice_row(ui, row, values, (all, text, |_| false), acts);
}

type Grouped<'a, T> = (&'a [T], fn(T) -> &'static str, fn(T) -> bool);

fn grouped_choice_row<T: Copy + PartialEq + serde::Serialize>(
    ui: &mut egui::Ui,
    (n, name, put): (usize, &str, &str),
    (now, usual): (T, T),
    (all, text, opens): Grouped<T>,
    acts: &mut Vec<Act>,
) {
    let set = |v: T| {
        let mut params = json!({});
        params[put] = json!(v);
        Act::EffectSet(n, params)
    };
    label(ui, name, now != usual);
    egui::ComboBox::from_id_salt(("inspector-effect-choice", n, put))
        .selected_text(text(now))
        .show_ui(ui, |ui| {
            for v in all {
                if opens(*v) {
                    ui.separator();
                }
                if ui.selectable_label(*v == now, text(*v)).clicked() && *v != now {
                    acts.push(set(*v));
                }
            }
        });
    if reset(ui, now != usual) {
        acts.push(set(usual));
    }
    ui.end_row();
}

fn glow_output_label(o: GlowOutput) -> &'static str {
    match o {
        GlowOutput::ShinyRegions => "Shiny Regions",
        GlowOutput::GlowAlone => "Glow Alone",
        GlowOutput::GlowingImage => "Glowing Image",
    }
}

fn glow_alpha_label(a: GlowAlpha) -> &'static str {
    match a {
        GlowAlpha::MasksSources => "Alpha Masks Sources",
        GlowAlpha::Usual => "Usual Behavior",
        GlowAlpha::IsSource => "Alpha Is Source",
    }
}

fn glow_framing_label(f: GlowFraming) -> &'static str {
    match f {
        GlowFraming::OnlyAsSeen => "Only As Seen",
        GlowFraming::ReflectInCamera => "Reflect In Camera",
    }
}

fn glow_main(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &Glow),
    acts: &mut Vec<Act>,
) {
    let glow = |ui: &mut egui::Ui, k: GlowKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Glow(k)), e, acts);
    };
    choice_row(
        ui,
        (n, "Select Output", "output"),
        (g.shows(), GlowOutput::default()),
        (&GlowOutput::ALL, glow_output_label),
        acts,
    );
    choice_row(
        ui,
        (n, "Input Alpha", "input_alpha"),
        (g.alpha(), GlowAlpha::default()),
        (&GlowAlpha::ALL, glow_alpha_label),
        acts,
    );
    glow(ui, GlowKnob::Threshold, acts);
    glow(ui, GlowKnob::AlphaThreshold, acts);
}

fn glow_folds(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &Glow),
    acts: &mut Vec<Act>,
) {
    let glow = |ui: &mut egui::Ui, k: GlowKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Glow(k)), e, acts);
    };
    fold(ui, (n, "Shape And Spread"), |ui| {
        glow(ui, GlowKnob::Spread, acts);
        glow(ui, GlowKnob::Ratio, acts);
        label(ui, "Relative Spread", false);
        ui.end_row();
        for c in 0..3 {
            glow(ui, GlowKnob::Relative(c), acts);
        }
    });
    fold(ui, (n, "Color and Composite"), |ui| {
        glow(ui, GlowKnob::Gain, acts);
        glow(ui, GlowKnob::Gamma, acts);
        glow(ui, GlowKnob::Saturation, acts);
        label(ui, "Color Filter", false);
        ui.end_row();
        for c in 0..3 {
            glow(ui, GlowKnob::Filter(c), acts);
        }
    });
    fold(ui, (n, "Secondary Glow"), |ui| {
        check(
            ui,
            (n, "Add Secondary Glow", g.secondary, false),
            "secondary",
            acts,
        );
        glow(ui, GlowKnob::SecondGain, acts);
        glow(ui, GlowKnob::SecondSpread, acts);
        for c in 0..3 {
            glow(ui, GlowKnob::SecondColor(c), acts);
        }
    });
    fold(ui, (n, "Atmosphere"), |ui| {
        check(
            ui,
            (n, "Add Atmosphere", g.atmosphere, false),
            "atmosphere",
            acts,
        );
        for k in [
            GlowKnob::Strength,
            GlowKnob::Detail,
            GlowKnob::Scale,
            GlowKnob::NoiseRatio,
            GlowKnob::Evolution,
            GlowKnob::Seethe,
        ] {
            glow(ui, k, acts);
        }
        check(
            ui,
            (n, "Follow FX Tracker", g.atmosphere_tracked, false),
            "atmosphere_tracked",
            acts,
        );
    });
    fold(ui, (n, "Advanced Controls"), |ui| {
        choice_row(
            ui,
            (n, "Glow Framing", "framing"),
            (g.frames(), GlowFraming::default()),
            (&GlowFraming::ALL, glow_framing_label),
            acts,
        );
        choice_row(
            ui,
            (n, "Composite Type", "composite_type"),
            (g.over(), BlendMode::Add),
            (&BlendMode::ALL, blend_label),
            acts,
        );
        glow(ui, GlowKnob::Opacity, acts);
        check(ui, (n, "Invert Effect", g.invert, false), "invert", acts);
        glow(ui, GlowKnob::Recovery, acts);
    });
}

fn blend_label(m: BlendMode) -> &'static str {
    mode_label(m.into())
}

fn grain_preset_label(p: GrainPreset) -> &'static str {
    match p {
        GrainPreset::S1At8 => "8mm S1",
        GrainPreset::D50At8 => "8mm 50D",
        GrainPreset::D100At8 => "8mm 100D",
        GrainPreset::D250At8 => "8mm 250D",
        GrainPreset::T200At8 => "8mm 200T",
        GrainPreset::T500At8 => "8mm 500T",
        GrainPreset::S1At16 => "16mm",
        GrainPreset::D50At16 => "16mm 50D",
        GrainPreset::D250At16 => "16mm 250D",
        GrainPreset::T500At16 => "16mm 500T",
        GrainPreset::ArchivalAt16 => "16mm Archival",
        GrainPreset::ArchivalPrintAt16 => "16mm Archival Print",
        GrainPreset::ReversalAt16 => "16mm Reversal",
        GrainPreset::S1At35 => "35mm",
        GrainPreset::T200At35 => "35mm 200T",
        GrainPreset::T400At35 => "35mm 400T",
        GrainPreset::ReversalBwAt35 => "35mm Reversal BW",
        GrainPreset::Custom => "Custom",
    }
}

fn grain_composite_label(c: GrainComposite) -> &'static str {
    match c {
        GrainComposite::Custom => "Custom",
        _ => blend_label(c.mode()),
    }
}

fn grain_main(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &FilmGrain),
    acts: &mut Vec<Act>,
) {
    let grain = |ui: &mut egui::Ui, k: GrainKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Grain(k)), e, acts);
    };
    choice_row(
        ui,
        (n, "Film Grain Presets", "preset"),
        (g.preset(), GrainPreset::S1At16),
        (&GrainPreset::ALL, grain_preset_label),
        acts,
    );
    choice_row(
        ui,
        (n, "Composite Type", "grain_composite"),
        (g.over(), GrainComposite::default()),
        (&GrainComposite::ALL, grain_composite_label),
        acts,
    );
    grain(ui, GrainKnob::Opacity, acts);
    check(
        ui,
        (n, "Grain Only", g.grain_only, false),
        "grain_only",
        acts,
    );
    check(ui, (n, "Freeze", g.freeze, false), "freeze", acts);
}

fn grain_folds(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &FilmGrain),
    acts: &mut Vec<Act>,
) {
    let grain = |ui: &mut egui::Ui, k: GrainKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Grain(k)), e, acts);
    };
    fold(ui, (n, "Grain Params"), |ui| {
        for k in [
            GrainKnob::Texture,
            GrainKnob::Size,
            GrainKnob::Aspect,
            GrainKnob::Strength,
            GrainKnob::Offset,
            GrainKnob::Symmetry,
            GrainKnob::Softness,
            GrainKnob::Saturation,
            GrainKnob::Detail,
        ] {
            grain(ui, k, acts);
        }
    });
    fold(ui, (n, "Advanced Controls"), |ui| {
        for c in 0..3 {
            grain(ui, GrainKnob::Gain(c), acts);
        }
        for t in 0..3 {
            grain(ui, GrainKnob::Tone(t), acts);
        }
        check(
            ui,
            (n, "Animate On Every Refresh", g.animate, false),
            "animate",
            acts,
        );
    });
}

fn vignette_mode_label(m: VignetteMode) -> &'static str {
    match m {
        VignetteMode::Basic => "Basic",
        VignetteMode::Advanced => "Advanced",
    }
}

fn vignette_shape_label(s: VignetteShape) -> &'static str {
    match s {
        VignetteShape::Oval => "Oval",
        VignetteShape::Triangle => "Triangle",
        VignetteShape::Diamond => "Diamond",
        VignetteShape::Rectangle => "Rectangle",
        VignetteShape::Hexagon => "Hexagon",
        VignetteShape::Octagon => "Octagon",
    }
}

fn tint_bytes(color: [f64; 3]) -> [u8; 3] {
    color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn vignette_center(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, v): (usize, &Effect, &Vignette),
    acts: &mut Vec<Act>,
) {
    let knobs = [VignetteKnob::CenterX, VignetteKnob::CenterY].map(Knob::Vignette);
    let set = v.middle() != Vignette::MIDDLE;
    label(ui, "Center", set);
    ui.horizontal(|ui| {
        for k in knobs {
            let range = k.dial().range;
            drag(
                ui,
                Key::Effect(n, k),
                i,
                (k.read(e), range),
                &Look::default(),
                acts,
            );
        }
        let keys = knobs[0].value_of(e).and_then(|(v, _)| i.mark_of(n, v));
        if let Some(keys) = keys {
            key_acts(ui, Key::Effect(n, knobs[0]), &keys, acts);
        }
    });
    if reset(ui, set) {
        acts.push(Act::EffectSet(n, json!({ "center": Vignette::MIDDLE })));
    }
    ui.end_row();
}

fn vignette_main(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, v): (usize, &Effect, &Vignette),
    acts: &mut Vec<Act>,
) {
    let vignette = |ui: &mut egui::Ui, k: VignetteKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Vignette(k)), e, acts);
    };
    let advanced = v.mode() == VignetteMode::Advanced;
    let mode = v.mode();
    label(ui, "Operating Mode", mode != VignetteMode::default());
    dialog::switch(ui, |ui| {
        for m in VignetteMode::ALL {
            if ui
                .selectable_label(m == mode, vignette_mode_label(m))
                .clicked()
                && m != mode
            {
                acts.push(Act::EffectSet(n, json!({ "operating_mode": m })));
            }
        }
    });
    if reset(ui, mode != VignetteMode::default()) {
        let m = VignetteMode::default();
        acts.push(Act::EffectSet(n, json!({ "operating_mode": m })));
    }
    ui.end_row();
    if advanced {
        let shape = v.shape();
        label(ui, "Border Shape", shape != VignetteShape::default());
        egui::ComboBox::from_id_salt(("inspector-vignette-shape", n))
            .selected_text(vignette_shape_label(shape))
            .show_ui(ui, |ui| {
                for s in VignetteShape::ALL {
                    let name = vignette_shape_label(s);
                    if ui.selectable_label(s == shape, name).clicked() && s != shape {
                        acts.push(Act::EffectSet(n, json!({ "border_shape": s })));
                    }
                }
            });
        if reset(ui, shape != VignetteShape::default()) {
            let s = VignetteShape::default();
            acts.push(Act::EffectSet(n, json!({ "border_shape": s })));
        }
        ui.end_row();
    }
    vignette(ui, VignetteKnob::Size, acts);
    if advanced {
        vignette(ui, VignetteKnob::Rotation, acts);
    }
    vignette(ui, VignetteKnob::Anamorphism, acts);
    if advanced && slot_node(n).is_some() {
        vignette_center(ui, i, (n, e, v), acts);
    } else if advanced {
        vignette(ui, VignetteKnob::CenterX, acts);
        vignette(ui, VignetteKnob::CenterY, acts);
    }
    vignette(ui, VignetteKnob::Softness, acts);
    if advanced {
        vignette(ui, VignetteKnob::Transparency, acts);
    }
    let stored = tint_bytes(v.tint());
    let held = i.tinted.as_ref().filter(|t| t.effect == n);
    let mut rgb = held.map_or(stored, |t| t.to);
    let tinted = v.tint() != Vignette::BLACK;
    label(ui, "Color", tinted);
    if ui.color_edit_button_srgb(&mut rgb).changed() {
        acts.push(Act::Tint(n, stored, rgb));
    }
    if reset(ui, tinted) {
        let black = Vignette::BLACK;
        acts.push(Act::EffectSet(n, json!({ "color": black })));
    }
    ui.end_row();
    if advanced {
        let now = v.mixing();
        label(ui, "Composite Type", now != Vignette::MIXING);
        egui::ComboBox::from_id_salt(("inspector-vignette-mode", n))
            .selected_text(blend_label(now))
            .show_ui(ui, |ui| {
                for m in BlendMode::ALL {
                    if ui.selectable_label(m == now, blend_label(m)).clicked() && m != now {
                        acts.push(Act::EffectSet(n, json!({ "composite_type": m })));
                    }
                }
            });
        if reset(ui, now != Vignette::MIXING) {
            let m = Vignette::MIXING;
            acts.push(Act::EffectSet(n, json!({ "composite_type": m })));
        }
        ui.end_row();
    }
}

fn effect_main(ui: &mut egui::Ui, i: &Inspector, (n, e): (usize, &Effect), acts: &mut Vec<Act>) {
    match &e.kind {
        EffectKind::GaussianBlur(g) => gaussian_main(ui, i, (n, e, g), acts),
        EffectKind::MosaicBlur(m) => mosaic_main(ui, i, (n, e, m), acts),
        EffectKind::Glow(g) => glow_main(ui, i, (n, e, g), acts),
        EffectKind::FilmGrain(g) => grain_main(ui, i, (n, e, g), acts),
        EffectKind::Vignette(v) => vignette_main(ui, i, (n, e, v), acts),
        EffectKind::Sharpen(_) => sharpen_main(ui, i, (n, e), acts),
        EffectKind::ColorSpaceTransform(t) => transform_main(ui, i, (n, e, t), acts),
    }
}

fn transform_main(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, t): (usize, &Effect, &ColorSpaceTransform),
    acts: &mut Vec<Act>,
) {
    let spaces = (
        &TransformSpace::ALL[..],
        TransformSpace::title as fn(_) -> _,
    );
    let gammas = (
        &TransformGamma::ALL[..],
        TransformGamma::title as fn(_) -> _,
    );
    let shown = (n, "input_color_space", "Input Color Space");
    transform_menu(ui, shown, (t.input_space(), spaces), acts);
    let shown = (n, "input_gamma", "Input Gamma");
    transform_menu(ui, shown, (t.input_curve(), gammas), acts);
    let shown = (n, "output_color_space", "Output Color Space");
    transform_menu(ui, shown, (t.output_space(), spaces), acts);
    let shown = (n, "output_gamma", "Output Gamma");
    transform_menu(ui, shown, (t.output_curve(), gammas), acts);
    label(ui, "", false);
    if ui.button("Swap").clicked() {
        let swapped = json!({
            "input_color_space": t.output_space(),
            "input_gamma": t.output_curve(),
            "output_color_space": t.input_space(),
            "output_gamma": t.input_curve(),
            "forward_ootf": t.inverse(),
            "inverse_ootf": t.forward(),
        });
        acts.push(Act::EffectSet(n, swapped));
    }
    ui.end_row();
    let tones = (
        &TransformToneMapping::ALL[..],
        TransformToneMapping::title as fn(_) -> _,
    );
    let shown = (n, "tone_mapping", "Tone Mapping Method");
    transform_menu(ui, shown, (t.tone(), tones), acts);
    match t.tone() {
        TransformToneMapping::None | TransformToneMapping::Simple => {}
        TransformToneMapping::Clip => {
            let shown = (n, "Use Custom Max. Output", t.custom_max(), false);
            check(ui, shown, "custom_max_output", acts);
            let k = Knob::Transform(TransformKnob::MaxOutput);
            knob_if(ui, i, (n, k, t.custom_max()), e, acts);
        }
        TransformToneMapping::LuminanceMapping
        | TransformToneMapping::DaVinci
        | TransformToneMapping::SaturationPreserving => {
            let shown = (n, "Use Custom Max. Input", t.custom_max_in(), false);
            check(ui, shown, "custom_max_input", acts);
            let k = Knob::Transform(TransformKnob::MaxInput);
            knob_if(ui, i, (n, k, t.custom_max_in()), e, acts);
            let shown = (n, "Use Custom Max. Output", t.custom_max(), false);
            check(ui, shown, "custom_max_output", acts);
            let k = Knob::Transform(TransformKnob::MaxOutput);
            knob_if(ui, i, (n, k, t.custom_max()), e, acts);
            knob(
                ui,
                i,
                (n, Knob::Transform(TransformKnob::Adaptation)),
                e,
                acts,
            );
            if t.tone() == TransformToneMapping::SaturationPreserving {
                let k = Knob::Transform(TransformKnob::SatRolloffStart);
                knob(ui, i, (n, k), e, acts);
                let k = Knob::Transform(TransformKnob::SatRolloffLimit);
                knob(ui, i, (n, k), e, acts);
            }
        }
    }
    let maps = (
        &TransformGamutMapping::ALL[..],
        TransformGamutMapping::title as fn(_) -> _,
    );
    let shown = (n, "gamut_mapping", "Gamut Mapping Method");
    transform_menu(ui, shown, (t.gamut(), maps), acts);
    if t.gamut() == TransformGamutMapping::SaturationCompression {
        let k = Knob::Transform(TransformKnob::SaturationKnee);
        knob(ui, i, (n, k), e, acts);
        let k = Knob::Transform(TransformKnob::SaturationMax);
        knob(ui, i, (n, k), e, acts);
    }
}

fn transform_folds(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, t): (usize, &ColorSpaceTransform),
    acts: &mut Vec<Act>,
) {
    fold(ui, (n, "Advanced"), |ui| {
        let shown = (n, "Apply Forward OOTF", t.forward(), false);
        check(ui, shown, "forward_ootf", acts);
        let shown = (n, "Apply Inverse OOTF", t.inverse(), false);
        check(ui, shown, "inverse_ootf", acts);
        let shown = (n, "Use White Point Adaptation", t.adapts(), true);
        check(ui, shown, "white_point_adaptation", acts);
        let hdr = matches!(t.output_curve().on(i.timeline).light(), Light::Hdr { .. });
        let shown = (
            n,
            "Use HDR Standard Conversion",
            t.standard_conversion(),
            true,
        );
        check_if(ui, shown, ("hdr_standard_conversion", hdr), acts);
        let shown = (n, "Use HDR 203 Nits Diffuse White", t.white_203(), true);
        check_if(ui, shown, ("diffuse_white_203", hdr), acts);
    });
}

type Menu<'a, T> = (T, (&'a [T], fn(T) -> &'static str));

fn transform_menu<T: Copy + PartialEq + Default + serde::Serialize>(
    ui: &mut egui::Ui,
    (n, key, text): (usize, &str, &str),
    (now, (all, title)): Menu<'_, T>,
    acts: &mut Vec<Act>,
) {
    label(ui, text, now != T::default());
    egui::ComboBox::from_id_salt(("inspector-transform", key, n))
        .selected_text(title(now))
        .show_ui(ui, |ui| {
            for &v in all {
                if ui.selectable_label(v == now, title(v)).clicked() && v != now {
                    acts.push(Act::EffectSet(n, json!({ key: v })));
                }
            }
        });
    if reset(ui, now != T::default()) {
        acts.push(Act::EffectSet(n, json!({ key: T::default() })));
    }
    ui.end_row();
}

fn effect_folds(ui: &mut egui::Ui, i: &Inspector, (n, e): (usize, &Effect), acts: &mut Vec<Act>) {
    match &e.kind {
        EffectKind::GaussianBlur(g) => gaussian_folds(ui, i, (n, e, g), acts),
        EffectKind::MosaicBlur(m) => mosaic_folds(ui, i, (n, e, m), acts),
        EffectKind::Glow(g) => glow_folds(ui, i, (n, e, g), acts),
        EffectKind::FilmGrain(g) => grain_folds(ui, i, (n, e, g), acts),
        EffectKind::Vignette(_) => {}
        EffectKind::Sharpen(_) => sharpen_folds(ui, i, (n, e), acts),
        EffectKind::ColorSpaceTransform(t) => transform_folds(ui, i, (n, t), acts),
    }
}

fn sharpen_main(ui: &mut egui::Ui, i: &Inspector, (n, e): (usize, &Effect), acts: &mut Vec<Act>) {
    let sharpen = |ui: &mut egui::Ui, k: SharpenKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Sharpen(k)), e, acts);
    };
    sharpen(ui, SharpenKnob::Amount, acts);
}

fn sharpen_folds(ui: &mut egui::Ui, i: &Inspector, (n, e): (usize, &Effect), acts: &mut Vec<Act>) {
    let sharpen = |ui: &mut egui::Ui, k: SharpenKnob, acts: &mut Vec<Act>| {
        knob(ui, i, (n, Knob::Sharpen(k)), e, acts);
    };
    fold(ui, (n, "Detail Levels"), |ui| {
        sharpen(ui, SharpenKnob::Size, acts);
        sharpen(ui, SharpenKnob::Fine, acts);
        sharpen(ui, SharpenKnob::Medium, acts);
        sharpen(ui, SharpenKnob::Large, acts);
    });
    fold(ui, (n, "Chroma"), |ui| {
        sharpen(ui, SharpenKnob::Chroma, acts);
    });
}

fn find_rows(
    ui: &mut egui::Ui,
    (clip, node): (&str, &str),
    (subject, side): (Subject, u32),
    find: &mut FindValues,
) {
    let usual = vidcut_core::motion::Join::of(subject);
    let sides = vidcut_core::analysis::SIDES;
    let pixels = (f64::from(sides.0), f64::from(sides.1));
    let secs = (0.0, vidcut_core::motion::Join::MOST_SECS);
    let share = (0.0, 1.0);
    let scores = usual.with(find);
    let (start, keep) = (f64::from(scores.start), f64::from(scores.keep));
    let rows = [
        (find.size.map(f64::from), f64::from(side), pixels, 10.0),
        (
            find.start.map(f64::from),
            f64::from(usual.start),
            (keep, 1.0),
            0.01,
        ),
        (
            find.keep.map(f64::from),
            f64::from(usual.keep),
            (0.0, start),
            0.01,
        ),
        (find.overlap, usual.overlap, share, 0.01),
        (find.wait, usual.wait_secs, secs, 0.05),
        (find.shortest, usual.shortest_secs, secs, 0.05),
        (find.steady, usual.steady, share, 0.01),
    ];
    for (i, ((name, what, effect), (now, usual, range, speed))) in
        FIND_VALUES.iter().zip(rows).enumerate()
    {
        let tip = format!("{what}\n{effect}");
        let id = ui.scope_id().with(("find-value", clip, node, i));
        let row = (id, *name, Some(tip.as_str()));
        let Some(v) = numbered(ui, row, (now.unwrap_or(usual), usual), (range, speed)) else {
            continue;
        };
        let to = ((v - usual).abs() > FIND_SAME).then_some(v);
        match i {
            0 => find.size = to.map(|v| v.round() as u32),
            1 => find.start = to.map(|v| v as f32),
            2 => find.keep = to.map(|v| v as f32),
            3 => find.overlap = to,
            4 => find.wait = to,
            5 => find.shortest = to,
            _ => find.steady = to,
        }
    }
}

fn boxed(subject: Subject) -> bool {
    subject != Subject::Face
}

fn with_model(method: &str, params: &mut Value) {
    if matches!(
        method,
        "motion.find"
            | "motion.track"
            | "edit.close_up"
            | "picture.reframe"
            | "grade.mask.click"
            | "grade.mask.set"
            | "grade.mask.clear"
            | "grade.mask.track"
    ) {
        params["download"] = json!(true);
    }
}

fn find_request(clip: &Clip, tracker: &Node, subject: Subject) -> (&'static str, Value) {
    let mut params = json!({ "clip": clip.id, "node": tracker.name });
    let patterns = tracker.tool.tracker().map_or(&[][..], |t| &t.patterns[..]);
    let paths = patterns.iter().filter_map(|p| p.path.as_ref());
    if paths.clone().any(|m| m.subject == Some(subject)) {
        params["replace"] = json!(true);
    }
    ("motion.find", params)
}

fn page_blur(clip: &Clip, comp: &Composition, tracker: &Node) -> Option<(&'static str, Value)> {
    let t = tracker.tool.tracker()?;
    let followed: Vec<_> = (t.patterns.iter().enumerate())
        .filter_map(|(k, p)| Some((k, p.path.as_ref()?)))
        .collect();
    if followed.is_empty() {
        return None;
    }
    let mut taken: Vec<String> = Vec::new();
    let mut free = |tool: ToolType| {
        let base = tool.made().base();
        let name = (1..)
            .map(|n| format!("{base}{n}"))
            .find(|x| comp.node(x).is_none() && !taken.contains(x))
            .unwrap_or_default();
        taken.push(name.clone());
        name
    };
    let after = comp.out().and_then(|o| o.input.clone());
    let mut last = free(ToolType::MosaicBlur);
    let add = json!({ "clip": clip.id, "tool": ToolType::MosaicBlur, "after": after });
    let mut commands = vec![json!({ "method": "comp.add", "params": add })];
    let [width, height] = BLUR_SIZE;
    for (k, path) in followed {
        let shape = match path.subject.is_some_and(boxed) {
            true => ToolType::Rectangle,
            false => ToolType::Ellipse,
        };
        let mask = free(shape);
        let add = json!({ "clip": clip.id, "tool": shape, "after": last });
        let set = json!({
            "clip": clip.id,
            "node": mask,
            "connect": { "tracker": tracker.name, "pattern": k + 1, "size": true },
            "width": width,
            "height": height,
        });
        commands.push(json!({ "method": "comp.add", "params": add }));
        commands.push(json!({ "method": "comp.set", "params": set }));
        last = mask;
    }
    let label = format!("Blur {}", tracker.name);
    Some(("apply", json!({ "commands": commands, "label": label })))
}

fn model_needs(wanted: Wanted) -> Vec<vidcut_av::models::Need> {
    let dir = crate::paths::models_dir();
    match wanted {
        Wanted::Finder(subject, model) => vidcut_av::subjects::needed(&dir, subject, model),
        Wanted::Tracker => vidcut_av::tracking::needed(&dir),
        Wanted::Salience => vidcut_av::salience::needed(&dir),
        Wanted::Mask(size) => vidcut_av::mask::needed(&dir, crate::env::mask_size(size)),
    }
}

fn effect_mask_fold(ui: &mut egui::Ui, p: &Project, (n, e): (usize, &Effect), acts: &mut Vec<Act>) {
    let shape_label = |s: Option<EffectMaskShape>| s.map_or("None", EffectMaskShape::label);
    let paths = available_paths(p);
    fold(ui, (n, "Mask"), |ui| {
        let current = e.mask.as_ref();
        let shape = current.map(|m| m.shape);
        label(ui, "Shape", shape.is_some());
        egui::ComboBox::from_id_salt(("effect-mask-shape", n))
            .width(140.0)
            .selected_text(shape_label(shape))
            .show_ui(ui, |ui| {
                let options =
                    std::iter::once(None).chain(EffectMaskShape::ALL.into_iter().map(Some));
                for opt in options {
                    if ui
                        .selectable_label(shape == opt, shape_label(opt))
                        .clicked()
                        && shape != opt
                    {
                        let val = match opt {
                            None => Value::Null,
                            Some(s) => {
                                let mut m = current.cloned().unwrap_or_else(|| EffectMask::new(s));
                                m.shape = s;
                                if s == EffectMaskShape::Polygon && m.points.len() < 3 {
                                    m.points = EffectMask::POLYGON_DEFAULT.to_vec();
                                }
                                mask_value_json(&m)
                            }
                        };
                        acts.push(Act::EffectSet(n, json!({ "mask": val })));
                    }
                }
            });
        ui.end_row();
        let Some(m) = current else {
            return;
        };
        let mut next = m.clone();
        let mut dirty = false;
        label(ui, "Active", !next.on || next.invert);
        ui.horizontal(|ui| {
            dirty |= ui.checkbox(&mut next.on, "On").changed();
            dirty |= ui.checkbox(&mut next.invert, "Invert").changed();
        });
        ui.end_row();
        label(ui, "Softness", next.soft != EffectMask::SOFT);
        dirty |= ui
            .add(
                egui::DragValue::new(&mut next.soft)
                    .speed(0.002)
                    .range(0.0..=EffectMask::MOST_SOFT)
                    .fixed_decimals(3),
            )
            .changed();
        ui.end_row();
        label(ui, "Center", next.center != [0.5, 0.5]);
        ui.horizontal(|ui| {
            for v in &mut next.center {
                dirty |= ui
                    .add(
                        egui::DragValue::new(v)
                            .speed(0.005)
                            .range(-10.0..=10.0)
                            .fixed_decimals(3),
                    )
                    .changed();
            }
        });
        ui.end_row();
        if next.shape != EffectMaskShape::Polygon {
            label(ui, "Size", next.size != EffectMask::SIZE);
            ui.horizontal(|ui| {
                for v in &mut next.size {
                    dirty |= ui
                        .add(
                            egui::DragValue::new(v)
                                .speed(0.005)
                                .range(0.001..=10.0)
                                .fixed_decimals(3),
                        )
                        .changed();
                }
            });
            ui.end_row();
        }
        label(ui, "Rotation", next.rotation != 0.0);
        dirty |= ui
            .add(
                egui::DragValue::new(&mut next.rotation)
                    .speed(0.5)
                    .range(-3600.0..=3600.0)
                    .fixed_decimals(1),
            )
            .changed();
        ui.end_row();
        label(ui, "Follow Path", next.follow.is_some());
        if let Some(pick) =
            follow_picker(ui, ("effect-mask-follow", n), next.follow.as_ref(), &paths)
        {
            next.follow = pick;
            dirty = true;
        }
        ui.end_row();
        if let Some(mut f) = next.follow.clone() {
            label(ui, "Follow On", !f.on);
            if ui.checkbox(&mut f.on, "").changed() {
                next.follow = Some(f.clone());
                dirty = true;
            }
            ui.end_row();
            if let Some(updated) = follow_rows(ui, &f) {
                next.follow = Some(updated);
                dirty = true;
            }
        }
        if dirty {
            acts.push(Act::EffectSet(n, json!({ "mask": mask_value_json(&next) })));
        }
    });
}

fn effect_block(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    (n, count): (usize, usize),
    (e, marks): (&Effect, &KeyMark),
    acts: &mut Vec<Act>,
) {
    let mut fresh = e.kind().made();
    fresh.on = e.on;
    let changed = *e != fresh;
    let picked = i.effect_picked == Some(n);
    let open = picked && !i.effect_shut;
    let header = |ui: &mut egui::Ui| {
        let mut act = None;
        let mut on = e.on;
        let r = ui.checkbox(&mut on, "");
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, "On"));
        if r.clicked() {
            act = Some(Act::EffectSet(n, json!({ "on": on })));
        }
        let mut name = RichText::new(e.kind().name()).strong();
        if picked {
            name = name.color(theme::colors().accent);
        }
        let title = ui.add(egui::Label::new(name).sense(egui::Sense::click()));
        if title.clicked() && !title.double_clicked() {
            act = Some(Act::EffectOpen(n));
        }
        match key_buttons(ui, marks, &Ease::ALL, None) {
            Some(KeyClick::Step(dir)) => act = Some(Act::EffectStep(n, dir)),
            Some(KeyClick::Toggle) => act = Some(Act::EffectKey(n, None)),
            Some(KeyClick::Ease(ease)) => act = Some(Act::EffectKey(n, Some(ease))),
            None => {}
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon(ui, TRASH, "Delete", true) {
                act = Some(Act::EffectRemove(n));
            }
            if ui
                .add_enabled(changed, egui::Button::new("Reset"))
                .clicked()
            {
                act = Some(Act::EffectReset(n));
            }
            if icon(ui, ARROW_DOWN, "Move Down", n + 1 < count) {
                act = Some(Act::EffectMove(n, n + 1));
            }
            if icon(ui, ARROW_UP, "Move Up", n > 0) {
                act = Some(Act::EffectMove(n, n - 1));
            }
        });
        act
    };
    let id = ui.make_persistent_id(("inspector-effect", n));
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
    state.set_open(open);
    let (toggle, header, _) = state.show_header(ui, header).body(|ui| {
        rows(ui, (n, "main"), |ui| effect_main(ui, i, (n, e), acts));
        effect_folds(ui, i, (n, e), acts);
        effect_mask_fold(ui, p, (n, e), acts);
        fold(ui, (n, "Global Blend"), |ui| {
            knob(ui, i, (n, Knob::Blend), e, acts);
            check(ui, (n, "Use Alpha", e.use_alpha, true), "use_alpha", acts);
        });
    });
    if toggle.clicked() && !toggle.double_clicked() {
        acts.push(Act::EffectOpen(n));
    }
    acts.extend(header.inner);
}

fn tab_has(tab: Tab, chosen: &[Chosen], sounds: &[Sound]) -> bool {
    match tab {
        Tab::Video => !chosen.is_empty(),
        Tab::Audio => !sounds.is_empty(),
        Tab::Effects => matches!(chosen, [c] if !c.stored.effects.is_empty()),
    }
}

fn shuffled(was: &[Effect], now: &[Effect]) -> bool {
    let mut left: Vec<&Effect> = now.iter().collect();
    was.iter().all(|e| {
        let found = left.iter().position(|x| *x == e);
        found.map(|k| left.swap_remove(k)).is_some()
    })
}

fn effects(ui: &mut egui::Ui, i: &Inspector, p: &Project, c: &Chosen, acts: &mut Vec<Act>) {
    let count = c.shown.effects.len();
    for (n, e) in c.shown.effects.iter().enumerate() {
        let shown = e.adopted(c.frame as f64);
        let marks = c.effect_keys.get(n).cloned().unwrap_or_default();
        effect_block(ui, i, p, (n, count), (&shown, &marks), acts);
    }
}

fn section_speed(c: &Paced, to: f64, ripple: bool) -> Option<(&'static str, Value)> {
    let (from, clips, at) = (c.shown.0, [&c.id], c.at);
    if to == 0.0 {
        let params = json!({ "clips": clips, "at": at, "ripple": ripple });
        return Some(("speed.freeze", params));
    }
    if (to < 0.0) != (from < 0.0) && from != 0.0 {
        let params = json!({ "clips": clips, "at": at, "backward": to < 0.0 });
        return Some(("speed.reverse", params));
    }
    let params = json!({ "clips": clips, "at": at, "speed": to, "ripple": ripple });
    (from > 0.0).then_some(("speed.set", params))
}

fn speed_keys(ui: &mut egui::Ui, (keys, inside): (KeyMark, bool)) -> Option<Act> {
    let mut act = None;
    let prev = ui.add_enabled(keys.prev, egui::Button::new(CARET_LEFT).frame(false));
    if prev.clicked() {
        act = Some(Act::Step(Key::Speed, -1));
    }
    let diamond = tinted_diamond(keys.on, theme::SPEED_KEY_ON);
    if ui.add_enabled(inside || keys.on, diamond).clicked() {
        act = Some(Act::Toggle(Key::Speed));
    }
    let next = ui.add_enabled(keys.next, egui::Button::new(CARET_RIGHT).frame(false));
    if next.clicked() {
        act = Some(Act::Step(Key::Speed, 1));
    }
    act
}

fn speed_section(
    ui: &mut egui::Ui,
    (i, p, dropped): (&Inspector, &Project, i64),
    (paced, at): (&[Paced], i64),
    ripple: bool,
    acts: &mut Vec<Act>,
) {
    let (speed, length) = paced[0].shown;
    let rate = paced[0].rate;
    let frozen = speed == 0.0;
    let ids: Vec<String> = paced.iter().map(|c| c.id.clone()).collect();
    let count = vidcut_core::ops::linked::leads(p, &ids).len();
    let turned = paced.iter().any(|c| c.shown.0 <= 0.0);
    let sped = paced
        .iter()
        .any(|c| c.shown.0 != 0.0 && c.shown.0.abs() != 1.0);
    let ramped = paced.iter().any(|c| c.ramped);
    let stuck = paced.iter().any(|c| c.ramped && c.shown.0 == 0.0);
    let back = paced.iter().any(|c| c.ramped && c.shown.0 < 0.0);
    let keys = p.clip(&paced[0].id).filter(|_| count == 1).map(|c| {
        let keys = c.speed.as_ref().map(Speed::keyframes).unwrap_or_default();
        (speed_mark(c, &keys, at), c.start < at && at < c.end())
    });
    let header = |ui: &mut egui::Ui| {
        let mut act = keys.and_then(|k| speed_keys(ui, k));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let on = turned || sped || ramped;
            if ui.add_enabled(on, egui::Button::new("Reset")).clicked() {
                act = Some(Act::FullSpeed);
            }
            if count > 1 {
                ui.label(dim(format!("{count} clips")));
            }
        });
        act
    };
    let picked = group(ui, "Speed", header, |ui| {
        label(ui, "Direction", turned);
        dialog::switch(ui, |ui| {
            for d in Direction::ALL {
                let on = Direction::of(speed) == d;
                let free = !stuck || d == Direction::Freeze;
                let b = ui
                    .add_enabled(free, egui::Button::selectable(on, d.label()))
                    .on_disabled_hover_text("A freeze between speed keyframes has no direction");
                if b.clicked() && !on {
                    acts.push(Act::Direction(d));
                }
            }
        });
        if reset(ui, turned && !stuck) {
            acts.push(Act::Direction(Direction::Forward));
        }
        ui.end_row();
        let eases = p
            .clip(&paced[0].id)
            .and_then(|c| vidcut_core::ops::speed::section_eases(c, paced[0].at));
        if let Some((now, options)) = eases {
            label(ui, "Ease", !now.is_linear());
            ui.add_enabled_ui(options.len() > 1, |ui| {
                egui::ComboBox::from_id_salt("inspector-speed-ease")
                    .selected_text(ease_label(now))
                    .show_ui(ui, |ui| {
                        for &e in &options {
                            if ui.selectable_label(e == now, ease_label(e)).clicked() && e != now {
                                acts.push(Act::SpeedEase(e));
                            }
                        }
                    });
            });
            if reset(ui, !now.is_linear()) {
                acts.push(Act::SpeedEase(Ease::Linear));
            }
            ui.end_row();
        }
        let moving = Look {
            off: frozen || back,
            why: (back && !frozen).then_some("Only a forward section takes a speed"),
            ..Look::default()
        };
        let (least, most) = (
            *SpeedDialog::PERCENT.start() / 100.0,
            *SpeedDialog::PERCENT.end() / 100.0,
        );
        let typed_range = f64::NEG_INFINITY..=*SpeedDialog::PERCENT.end();
        let percent = (sped, speed.abs() * 100.0, typed_range);
        field(ui, Key::Speed, i, percent, moving, None, acts);
        let fps = (false, speed.abs() * rate, least * rate..=most * rate);
        field(ui, Key::Rate, i, fps, moving, None, acts);
        let span = length as f64 * speed.abs();
        let lengths = (span / most).ceil().max(1.0)..=(span / least).floor().max(1.0);
        let timed = Look {
            off: frozen || !ripple || ramped,
            why: if ramped {
                Some("Off on a clip with speed keyframes")
            } else {
                (!frozen && !ripple).then_some("Needs Ripple Timeline")
            },
            timecode: Some((p, dropped)),
            ..Look::default()
        };
        field(
            ui,
            Key::Length,
            i,
            (false, length as f64, lengths),
            timed,
            None,
            acts,
        );
        label(ui, "Ripple Timeline", false);
        let mut on = ripple;
        if ui.checkbox(&mut on, "").clicked() {
            acts.push(Act::Ripple(on));
        }
        ui.end_row();
        let (retime, project) = (paced[0].retime, paced[0].project);
        let text = |r| super::retime_process::clip_text(r, project);
        label(ui, "Retime Process", !retime.is_project());
        egui::ComboBox::from_id_salt("inspector-retime")
            .selected_text(text(retime))
            .show_ui(ui, |ui| {
                for r in super::retime_process::PROCESSES {
                    if ui.selectable_label(retime == r, text(r)).clicked() && r != retime {
                        acts.push(Act::Retime(r));
                    }
                }
            });
        if reset(ui, !retime.is_project()) {
            acts.push(Act::Retime(ClipRetime::Project));
        }
        ui.end_row();
    });
    acts.extend(picked);
}

impl Workspace {
    fn chosen(&self) -> Vec<Chosen> {
        let Some(p) = self.project_shared() else {
            return Vec::new();
        };
        let wanted = self.picture_wanted();
        self.snap
            .selection
            .clips
            .iter()
            .filter_map(|id| {
                let (ti, ci) = p.find_clip(id)?;
                let c = &p.tracks[ti].clips[ci];
                (p.tracks[ti].kind == TrackKind::Video && has_picture(c)).then(|| {
                    let stored = c.picture.as_deref().cloned().unwrap_or_default();
                    let shown = wanted
                        .iter()
                        .find(|(w, _)| *w == c.id)
                        .map_or_else(|| stored.clone(), |(_, x)| x.clone());
                    Chosen {
                        id: c.id.clone(),
                        stored,
                        shown,
                        shape: shape(&p, c),
                        frame: c.content_at(self.snap.timeline.position),
                        effect_keys: effect_marks(c, self.snap.timeline.position),
                    }
                })
            })
            .collect()
    }

    fn inspector_landed(&self) -> Vec<(String, Picture)> {
        let (Some(l), Some(p)) = (&self.inspector.landing, self.project()) else {
            return Vec::new();
        };
        l.pictures
            .iter()
            .filter_map(|(id, from, to)| {
                let stored = p.clip(id)?.picture.clone().unwrap_or_default();
                landing(to, l.since.elapsed(), from, &stored).map(|t| (id.clone(), t.clone()))
            })
            .collect()
    }

    fn sounds(&self) -> Vec<Sound> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        let gained = self.inspector.gained.as_ref();
        let at = self.snap.timeline.position as f64;
        vidcut_core::ops::linked::sounds(p, &self.snap.selection.clips)
            .iter()
            .filter_map(|id| {
                let c = p.clip(id)?;
                let a = c.audio.as_ref()?;
                let stored = c.gain_at(at)?;
                let gain = gained
                    .and_then(|g| {
                        let (_, from) = g.from.iter().find(|(f, _)| f == id)?;
                        landing(g.to, g.since.elapsed(), *from, stored)
                    })
                    .unwrap_or(stored);
                Some(Sound {
                    id: c.id.clone(),
                    stored,
                    gain,
                    muted: a.muted,
                    keyed: a.is_keyed(),
                    pan: c.pan_at(at).unwrap_or(a.pan),
                    pan_on: a.pan_on,
                    pan_keyed: a.is_pan_keyed(),
                })
            })
            .collect()
    }

    fn paced(&self) -> Vec<Paced> {
        self.paced_of(&self.snap.selection.clips)
    }

    fn paced_of(&self, ids: &[String]) -> Vec<Paced> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        let retimed = self.inspector.retimed.as_ref();
        let position = self.snap.timeline.position;
        ids.iter()
            .filter_map(|id| {
                let c = p.clip(id).filter(|c| c.takes_speed())?;
                let at = position.clamp(c.start, c.end() - 1);
                let stored = (c.speed_at(at), c.duration);
                let shown = retimed
                    .and_then(|r| {
                        let (_, from, to) = r.clips.iter().find(|(f, _, _)| f == id)?;
                        landing(*to, r.since.elapsed(), *from, stored)
                    })
                    .unwrap_or(stored);
                Some(Paced {
                    id: c.id.clone(),
                    stored,
                    shown,
                    rate: rate(p, c),
                    retime: c.retime,
                    project: p.media(&c.media).map_or(Retime::Nearest, |m| {
                        vidcut_core::render::retime_at(
                            ClipRetime::Project,
                            c.speed_at(at),
                            m,
                            &p.settings,
                        )
                    }),
                    at,
                    ramped: c.speed.as_ref().is_some_and(|s| s.sections.len() > 1),
                })
            })
            .collect()
    }

    fn ripple(&self) -> bool {
        self.inspector.ripple.unwrap_or_else(|| {
            self.effects_page.page != vidcut_core::request::Page::Edit
                && self.project().is_some_and(|p| p.settings.ripple_on)
        })
    }

    fn send_speeds(
        &mut self,
        (paced, whole): (&[Paced], bool),
        length: Option<i64>,
        change: impl Fn(&mut SpeedDialog, &Paced),
    ) {
        let ripple = self.ripple();
        let mut groups: Vec<(SpeedDialog, Vec<String>)> = Vec::new();
        let mut sections = Vec::new();
        let mut clips = Vec::new();
        for c in paced {
            let mut d = SpeedDialog::of(c.shown.0, ripple);
            change(&mut d, c);
            let to = d.speed();
            let section = c.ramped && !whole;
            if (to - c.shown.0).abs() < SAME && (section || !c.ramped) {
                continue;
            }
            let (from, frames) = c.shown;
            let length = length.unwrap_or(if ripple && to != 0.0 && from != 0.0 && !c.ramped {
                ((frames as f64 * from.abs() / to.abs()) + 1e-6)
                    .floor()
                    .max(1.0) as i64
            } else {
                frames
            });
            if section {
                let Some(command) = section_speed(c, to, ripple) else {
                    continue;
                };
                sections.push(command);
            } else {
                match groups.iter_mut().find(|(g, _)| g.speed() == to) {
                    Some((_, ids)) => ids.push(c.id.clone()),
                    None => groups.push((d, vec![c.id.clone()])),
                }
            }
            clips.push((c.id.clone(), c.stored, (to, length)));
        }
        let mut commands: Vec<(&'static str, Value)> = groups
            .iter()
            .map(|(d, ids)| ("edit.change_speed", d.params(ids)))
            .chain(sections)
            .collect();
        match commands.len() {
            0 => return,
            1 => {
                let (method, params) = commands.remove(0);
                self.send_asking(method, params);
            }
            _ => {
                let commands: Vec<Value> = commands
                    .into_iter()
                    .map(|(m, p)| json!({ "method": m, "params": p }))
                    .collect();
                self.send_asking("apply", json!({ "commands": commands }));
            }
        }
        self.inspector.retimed = Some(Retimed {
            since: Instant::now(),
            clips,
        });
    }

    fn ease_sections(&mut self, paced: &[Paced], ease: Ease) {
        let mut commands: Vec<Value> = paced
            .iter()
            .filter(|c| c.ramped)
            .map(|c| {
                let params = json!({ "clips": [c.id], "at": c.at, "ease": ease });
                json!({ "method": "speed.ease", "params": params })
            })
            .collect();
        match commands.len() {
            0 => {}
            1 => {
                let c = commands.remove(0);
                self.send("speed.ease", c["params"].clone());
            }
            _ => self.send("apply", json!({ "commands": commands })),
        }
    }

    fn send_freeze(&mut self, paced: &[Paced], speed: f64) {
        let clips: Vec<&String> = paced.iter().map(|c| &c.id).collect();
        let at = self.snap.timeline.position;
        self.send(
            "speed.set",
            json!({ "clips": clips, "at": at, "speed": speed }),
        );
    }

    pub(super) fn speed_tools(&mut self, ui: &mut egui::Ui, clip: Option<&str>) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let ids: Vec<String> = clip.map(str::to_string).into_iter().collect();
        let paced = self.paced_of(&ids);
        let at = self.snap.timeline.position;
        let first = paced.first();
        let found = first.is_some();
        let (speed, length) = first.map_or((1.0, 0), |c| c.shown);
        let ramped = first.is_some_and(|c| c.ramped);
        let c = first.and_then(|c| p.clip(&c.id));
        let mut acts = Vec::new();
        let why = c.map_or(Some(""), |c| {
            super::keyframe_editor::add_speed_key_why(&[c], at)
        });
        let add = ui.add_enabled(why.is_none(), egui::Button::new("Add Speed Point"));
        let add = match why.filter(|w| !w.is_empty()) {
            Some(w) => add.on_disabled_hover_text(w),
            None => add,
        };
        if add.clicked()
            && let Some(c) = c
        {
            let params = json!({ "clips": [c.id], "param": "speed", "at": at });
            self.send("keyframes.add", params);
        }
        if let Some(c) = c {
            let keys = c.speed.as_ref().map(Speed::keyframes).unwrap_or_default();
            let inside = c.start < at && at < c.end();
            acts.extend(speed_keys(ui, (speed_mark(c, &keys, at), inside)));
        }
        ui.label("Speed");
        let most = *SpeedDialog::PERCENT.end() / 100.0;
        let least = match ramped {
            true => *SpeedDialog::PERCENT.start() / 100.0,
            false => -most,
        };
        let key = ui.scope_id().with("speed-tool-factor");
        let mut factor = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(speed);
        let moving = found && !(ramped && speed <= 0.0);
        let r = ui.add_enabled(
            moving,
            egui::DragValue::new(&mut factor)
                .update_while_editing(false)
                .range(least..=most)
                .speed(0.01)
                .min_decimals(2)
                .max_decimals(4)
                .suffix("x"),
        );
        let r = match ramped && speed <= 0.0 {
            true => r.on_disabled_hover_text("Only a forward section takes a speed"),
            false => r,
        };
        let dragged = r.dragged();
        ui.data_mut(|d| {
            if dragged {
                d.insert_temp(key, factor);
            } else {
                d.remove::<f64>(key);
            }
        });
        if (r.drag_stopped() || (r.changed() && !r.dragged())) && factor != speed {
            self.send_factor(&paced, factor);
        }
        ui.label("Duration");
        let span = length as f64 * speed.abs();
        let (fast, slow) = (most, *SpeedDialog::PERCENT.start() / 100.0);
        let lengths = (span / fast).ceil().max(1.0)..=(span / slow).floor().max(1.0);
        let ripple = self.ripple();
        let off = !found || speed == 0.0 || !ripple || ramped;
        let why = if ramped {
            Some("Off on a clip with speed keyframes")
        } else {
            (found && speed != 0.0 && !ripple).then_some("Needs Ripple Timeline")
        };
        let key = ui.scope_id().with("speed-tool-length");
        let mut to = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(length as f64);
        let (now, dropped) = (p.length_timecode(length), self.dropped());
        let r = ui.add_enabled(
            !off,
            egui::DragValue::new(&mut to)
                .update_while_editing(false)
                .clamp_existing_to_range(false)
                .range(lengths)
                .speed(Key::Length.speed())
                .custom_formatter(|n, _| p.length_timecode(n.round() as i64))
                .custom_parser(|t| frames(&p, t, &now, dropped))
                .min_size(vec2(FIELD_WIDTH, ui.spacing().interact_size.y)),
        );
        let r = match why {
            Some(why) => r.on_disabled_hover_text(why),
            None => r,
        };
        let dragged = r.dragged();
        ui.data_mut(|d| {
            if dragged {
                d.insert_temp(key, to);
            } else {
                d.remove::<f64>(key);
            }
        });
        let done = r.drag_stopped() || (r.changed() && !r.dragged());
        let length_to = (done && to.round() as i64 != length).then_some(to);
        let set = speed != 1.0 || ramped;
        if ui
            .add_enabled(found && set, egui::Button::new("Reset"))
            .clicked()
        {
            acts.push(Act::FullSpeed);
        }
        if let Some(to) = length_to {
            self.put(Key::Length, to, (&[], &[], &paced));
        }
        for act in acts {
            self.inspect(act, (&[], &[], &paced));
        }
    }

    fn send_factor(&mut self, paced: &[Paced], factor: f64) {
        if Speed::freezes(factor.abs()) {
            if !paced.iter().any(|c| c.ramped) {
                self.send_freeze(paced, 0.0);
            }
            return;
        }
        let to = match factor < 0.0 {
            true => Direction::Reverse,
            false => Direction::Forward,
        };
        self.send_speeds((paced, false), None, |d, c| {
            if !c.ramped {
                to.turn(d);
            }
            d.set_percent(factor.abs() * 100.0);
        });
    }

    fn send_percent(
        &mut self,
        paced: &[Paced],
        length: Option<i64>,
        percent: impl Fn(&Paced) -> f64,
    ) {
        self.send_speeds((paced, false), length, |d, c| {
            if !d.freeze {
                d.set_percent(percent(c));
            }
        });
    }

    pub(super) fn inspector_wanted(&self) -> Vec<(String, Picture)> {
        match self.inspector.held.as_ref().filter(|h| h.dragging) {
            Some(Held {
                field: Key::Picture(f),
                value,
                start,
                ..
            }) => start
                .iter()
                .map(|c| {
                    (
                        c.id.clone(),
                        f.put_at(&c.shown, &c.shape, *value, Some(c.frame)),
                    )
                })
                .collect(),
            Some(Held {
                field: Key::Effect(n, k),
                value,
                start,
                ..
            }) => start
                .first()
                .and_then(|c| Some((c.id.clone(), knob_picture(c, (*n, *k), *value)?)))
                .into_iter()
                .collect(),
            _ => self.inspector_landed(),
        }
    }

    fn send_knob(&mut self, chosen: &[Chosen], (n, k): (usize, Knob), value: f64) {
        let Some(c) = chosen.first() else {
            return;
        };
        let Some(to) = knob_picture(c, (n, k), value).filter(|p| *p != c.shown) else {
            return;
        };
        let at_frame = c.shown.effects[n].adopted(c.frame as f64);
        let (name, v) = k.param(&k.put(&at_frame, value));
        let mut params = json!({ "clip": c.id, "effect": n });
        params[name] = v;
        if c.stored.effects.get(n).is_some_and(Effect::has_keys) {
            params["at"] = json!(self.snap.timeline.position);
        }
        self.send("effects.set", params);
        self.inspector.landing = Some(Landing {
            since: Instant::now(),
            pictures: vec![(c.id.clone(), c.stored.clone(), to)],
        });
    }

    pub(super) fn watch_inspector(&mut self) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let clips = &self.snap.selection.clips;
        let same = self.inspector.watched.as_ref().is_some_and(|(at, seen)| {
            std::ptr::eq(at.as_ptr(), std::sync::Arc::as_ptr(&p)) && seen == clips
        });
        if same {
            return;
        }
        self.inspector.watched = Some((std::sync::Arc::downgrade(&p), clips.clone()));
        let (chosen, sounds) = (self.chosen(), self.sounds());
        self.settle_tabs(&chosen, &sounds);
    }

    fn settle_tabs(&mut self, chosen: &[Chosen], sounds: &[Sound]) {
        self.settle_effects(chosen);
        let i = &mut self.inspector;
        if tab_has(i.tab, chosen, sounds) {
            return;
        }
        let next = [Tab::Video, Tab::Audio]
            .into_iter()
            .find(|t| tab_has(*t, chosen, sounds));
        if let Some(tab) = next {
            i.tab = tab;
        }
    }

    pub(super) fn effect_in_view(&self, clip: &str, count: usize) -> Option<usize> {
        let i = &self.inspector;
        match &i.effects_seen {
            Some((id, _)) if id == clip => i.effect_picked,
            _ => (count > 0).then_some(0),
        }
    }

    fn settle_effects(&mut self, chosen: &[Chosen]) {
        let i = &mut self.inspector;
        let seen = i.effects_seen.take();
        let [c] = chosen else {
            i.effect_picked = None;
            return;
        };
        let now = &c.stored.effects;
        let first = (!now.is_empty()).then_some(0);
        let was = match seen {
            Some((id, was)) if id == c.id => was,
            _ => {
                i.effect_picked = first;
                i.effect_shut = false;
                i.effects_seen = Some((c.id.clone(), now.clone()));
                return;
            }
        };
        let changed = (0..was.len().max(now.len())).find(|&k| was.get(k) != now.get(k));
        let Some(k) = changed else {
            i.effects_seen = Some((c.id.clone(), was));
            return;
        };
        let picked = i.effect_picked.filter(|&p| p < was.len());
        match now.len().cmp(&was.len()) {
            std::cmp::Ordering::Greater => {
                i.tab = Tab::Effects;
                i.effect_picked = Some(k);
                i.effect_shut = false;
            }
            std::cmp::Ordering::Less => match picked {
                Some(p) if p == k => {
                    i.effect_picked = first;
                    i.effect_shut = false;
                }
                Some(p) if p > k => i.effect_picked = Some(p - 1),
                _ => {}
            },
            std::cmp::Ordering::Equal => {
                if let Some(p) = picked
                    && was[p] != now[p]
                    && shuffled(&was, now)
                {
                    i.effect_picked = now.iter().position(|e| *e == was[p]);
                }
            }
        }
        if i.effect_picked.is_some_and(|p| p >= now.len()) {
            i.effect_picked = first;
        }
        i.effects_seen = Some((c.id.clone(), now.clone()));
    }

    fn send_effect(&mut self, method: &str, chosen: &[Chosen], n: usize, mut params: Value) {
        let Some(c) = chosen.first() else {
            return;
        };
        params["clip"] = json!(c.id);
        params["effect"] = json!(n);
        if method == "effects.set" && c.stored.effects.get(n).is_some_and(Effect::has_keys) {
            params["at"] = json!(self.snap.timeline.position);
        }
        self.send(method, params);
    }

    fn step_effect(&mut self, n: usize, dir: i64, chosen: &[Chosen]) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = chosen.first().and_then(|c| p.clip(&c.id)) else {
            return;
        };
        if let Some(t) = next_key(effect_key_times(c, n).into_iter(), at, dir) {
            self.seek(PlayerId::Timeline, t, false);
        }
    }

    fn step_group(&mut self, tool: PictureTool, dir: i64, chosen: &[Chosen]) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = chosen.first().and_then(|c| p.clip(&c.id)) else {
            return;
        };
        let times = group_values(tool).iter().flat_map(|v| value_times(c, *v));
        if let Some(t) = next_key(times, at, dir) {
            self.seek(PlayerId::Timeline, t, false);
        }
    }

    fn key_group(&mut self, tool: PictureTool, ease: Option<Ease>, chosen: &[Chosen]) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = chosen.first().and_then(|c| p.clip(&c.id)) else {
            return;
        };
        let values = group_values(tool);
        let keyed: Vec<PictureValue> = values
            .iter()
            .copied()
            .filter(|v| value_times(c, *v).contains(&at))
            .collect();
        let each = |vs: &[PictureValue]| -> Vec<Value> {
            vs.iter()
                .map(|v| json!({ "clips": [c.id], "param": v.name(), "at": at }))
                .collect()
        };
        match ease {
            Some(ease) => {
                let eased: Vec<PictureValue> = keyed
                    .into_iter()
                    .filter(|v| *v != PictureValue::Anchor)
                    .collect();
                let mut list = each(&eased);
                for params in &mut list {
                    params["ease"] = json!(ease);
                }
                self.send_each("keyframes.set", list);
            }
            None if keyed.is_empty() => self.send_each("keyframes.add", each(values)),
            None => self.send_each("keyframes.remove", each(&keyed)),
        }
    }

    fn key_effect(&mut self, n: usize, ease: Option<Ease>, chosen: &[Chosen]) {
        let at = self.snap.timeline.position;
        let params = match ease {
            Some(ease) => json!({ "at": at, "ease": ease }),
            None => json!({ "at": at }),
        };
        self.send_effect("effects.key", chosen, n, params);
    }

    pub(super) fn settle_inspector(&mut self) {
        if self.inspector.landing.is_some() && self.inspector_landed().is_empty() {
            self.inspector.landing = None;
        }
    }

    pub(super) fn leave_inspector(&mut self) {
        self.inspector.held = None;
        self.inspector.seen = None;
        self.close_forms();
    }

    pub(super) fn close_forms(&mut self) {
        self.close_title_form();
        self.close_cue_form();
        self.close_track_form();
    }

    fn send_pictures(&mut self, chosen: &[Chosen], to: impl Fn(&Chosen) -> Option<Picture>) {
        let list: Vec<(String, Picture, Picture)> = chosen
            .iter()
            .filter_map(|c| {
                let frame = c.frame as f64;
                let now = Chosen {
                    stored: c.stored.sampled(frame),
                    shown: c.shown.sampled(frame),
                    ..c.clone()
                };
                let p = to(&now).filter(|p| *p != now.shown)?;
                Some((now.id, now.stored, p))
            })
            .collect();
        let at = self.snap.timeline.position;
        let params: Vec<Value> = list
            .iter()
            .filter_map(|(id, from, to)| {
                changed(id, from, to).map(|mut p| {
                    p["at"] = json!(at);
                    p
                })
            })
            .collect();
        if params.is_empty() {
            return;
        }
        self.end_picture_wheel();
        match merged(&params) {
            Some(one) => self.send("picture.set", one),
            None => {
                let commands: Vec<Value> = params
                    .into_iter()
                    .map(|p| json!({ "method": "picture.set", "params": p }))
                    .collect();
                self.send("apply", json!({ "commands": commands }));
            }
        }
        self.inspector.landing = Some(Landing {
            since: Instant::now(),
            pictures: list,
        });
    }

    fn clear_pictures(&mut self, chosen: &[Chosen], tool: PictureTool) {
        let used: Vec<&Chosen> = chosen.iter().filter(|c| uses(&c.shown, tool)).collect();
        if used.is_empty() {
            return;
        }
        let ids: Vec<&str> = used.iter().map(|c| c.id.as_str()).collect();
        self.end_picture_wheel();
        self.timeline.picture_grab.cancel_landing();
        self.send("picture.clear", json!({ "clips": ids, "tool": tool }));
        self.inspector.landing = Some(Landing {
            since: Instant::now(),
            pictures: used
                .iter()
                .map(|c| (c.id.clone(), c.stored.clone(), cleared(&c.shown, tool)))
                .collect(),
        });
    }

    fn send_volume(&mut self, sounds: &[Sound], to: f64) {
        let to = to.clamp(*GAIN.start(), *GAIN.end());
        let from: Vec<(String, f64)> = sounds
            .iter()
            .filter(|s| s.gain != to)
            .map(|s| (s.id.clone(), s.stored))
            .collect();
        if from.is_empty() {
            return;
        }
        let ids: Vec<&str> = from.iter().map(|(id, _)| id.as_str()).collect();
        let at = self.snap.timeline.position;
        self.send("clip.set", json!({ "clips": ids, "gain_db": to, "at": at }));
        self.inspector.gained = Some(Gained {
            since: Instant::now(),
            from,
            to,
        });
    }

    fn send_pan(&mut self, sounds: &[Sound], to: f64) {
        let to = to.clamp(*PAN.start(), *PAN.end());
        let ids: Vec<&str> = sounds
            .iter()
            .filter(|s| s.pan != to)
            .map(|s| s.id.as_str())
            .collect();
        if !ids.is_empty() {
            let at = self.snap.timeline.position;
            self.send("clip.set", json!({ "clips": ids, "pan": to, "at": at }));
        }
    }

    fn step_key(&mut self, key: Key, dir: i64, lists: Lists<'_>) {
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = key_clips(key, lists).first().and_then(|id| p.clip(id)) else {
            return;
        };
        let times = key_times(c, key)
            .into_iter()
            .filter(|t| key != Key::Speed || (c.start..c.end()).contains(t));
        if let Some(t) = next_key(times, at, dir) {
            self.seek(PlayerId::Timeline, t, false);
        }
    }

    fn toggle_key(&mut self, key: Key, lists: Lists<'_>) {
        let Some(param) = param_name(key) else {
            return;
        };
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let ids = key_clips(key, lists);
        let times: Vec<(&str, Vec<i64>)> = ids
            .iter()
            .filter_map(|id| Some((id.as_str(), key_times(p.clip(id)?, key))))
            .collect();
        if times.iter().any(|(_, t)| t.contains(&at)) {
            let keyed: Vec<&str> = times
                .iter()
                .filter(|(_, t)| !t.is_empty())
                .map(|(id, _)| *id)
                .collect();
            self.send(
                "keyframes.remove",
                json!({ "clips": keyed, "param": param, "at": at }),
            );
        } else if !ids.is_empty() {
            self.send(
                "keyframes.add",
                json!({ "clips": ids, "param": param, "at": at }),
            );
        }
    }

    fn ease_key(&mut self, key: Key, ease: Ease, chosen: &[Chosen], sounds: &[Sound]) {
        let Some(param) = param_name(key) else {
            return;
        };
        let at = self.snap.timeline.position;
        let Some(p) = self.project_shared() else {
            return;
        };
        let ids: Vec<&str> = match key {
            Key::Volume | Key::Pan => sounds.iter().map(|s| s.id.as_str()).collect(),
            Key::Picture(_) => chosen.iter().map(|c| c.id.as_str()).collect(),
            Key::Center(_) => chosen.iter().take(1).map(|c| c.id.as_str()).collect(),
            _ => return,
        };
        let ids: Vec<&str> = ids
            .into_iter()
            .filter(|id| p.clip(id).is_some_and(|c| key_times(c, key).contains(&at)))
            .collect();
        if !ids.is_empty() {
            self.send(
                "keyframes.set",
                json!({ "clips": ids, "param": param, "at": at, "ease": ease }),
            );
        }
    }

    fn reset_channel(&mut self, field: Field, chosen: &[Chosen]) {
        let Some(v) = field.channel() else {
            return;
        };
        let keyed: Vec<&str> = chosen
            .iter()
            .filter(|c| c.stored.has_keys(v))
            .map(|c| c.id.as_str())
            .collect();
        let at = self.snap.timeline.position;
        let sets: Vec<Value> = chosen
            .iter()
            .filter_map(|c| {
                let mut plain = c.stored.clone();
                plain.clear_channel(v);
                let mut base = plain.clone();
                let now = c.stored.channel_at(v, c.frame as f64);
                vidcut_core::keyframes::write_channel(&mut base, v, now);
                let mut to = field.axes().iter().fold(base, |b, f| {
                    f.put_at(&b, &c.shape, f.usual(), Some(c.frame))
                });
                if v == PictureValue::Zoom {
                    to.zoom_link = None;
                }
                changed(&c.id, &plain, &to).map(|mut p| {
                    p["at"] = json!(at);
                    p
                })
            })
            .collect();
        let mut commands = Vec::new();
        if !keyed.is_empty() {
            commands.push(json!({
                "method": "keyframes.remove",
                "params": { "clips": keyed, "param": v.name() }
            }));
        }
        for params in sets {
            commands.push(json!({ "method": "picture.set", "params": params }));
        }
        match commands.len() {
            0 => {}
            1 => {
                let one = commands.remove(0);
                self.send(
                    one["method"].as_str().unwrap_or("picture.set"),
                    one["params"].clone(),
                );
            }
            _ => self.send("apply", json!({ "commands": commands })),
        }
    }

    fn put(&mut self, key: Key, value: f64, (chosen, sounds, paced): Lists<'_>) {
        match key {
            Key::Picture(f) => {
                self.send_pictures(chosen, |c| {
                    Some(f.put_at(&c.shown, &c.shape, value, Some(c.frame)))
                });
            }
            Key::Effect(n, k) => self.send_knob(chosen, (n, k), value),
            Key::Node(..) | Key::Part(..) => {}
            Key::Center(axis) => self.send_center(axis, value, chosen),
            Key::Volume => self.send_volume(sounds, value),
            Key::Pan => self.send_pan(sounds, value),
            Key::Speed if Speed::freezes(value / 100.0) && !paced.iter().any(|c| c.ramped) => {
                self.send_freeze(paced, value / 100.0);
            }
            Key::Speed => self.send_percent(paced, None, |_| value),
            Key::Rate => self.send_percent(paced, None, |c| value / c.rate * 100.0),
            Key::Length => {
                let frames = value.round().max(1.0);
                self.send_percent(paced, Some(frames as i64), |c| {
                    c.shown.1 as f64 * c.shown.0.abs() / frames * 100.0
                });
            }
        }
    }

    fn send_center(&mut self, axis: Axis, value: f64, chosen: &[Chosen]) {
        let (Some(c), Some(param)) = (chosen.first(), param_name(Key::Center(axis))) else {
            return;
        };
        let at = self.snap.timeline.position;
        let mut params = json!({ "clip": c.id, "at": at });
        params[param] = json!(value);
        self.send("generators.set", params);
    }

    fn reset_center(&mut self, axis: Axis, chosen: &[Chosen]) {
        let key = Key::Center(axis);
        let (Some(c), Some(param)) = (chosen.first(), param_name(key)) else {
            return;
        };
        let mut plain = json!({ "clip": c.id });
        plain[param] = json!(key.usual());
        let keyed = self
            .project_shared()
            .and_then(|p| p.clip(&c.id).map(|clip| !key_times(clip, key).is_empty()));
        if keyed == Some(true) {
            let commands = json!([
                { "method": "keyframes.remove", "params": { "clips": [c.id], "param": param } },
                { "method": "generators.set", "params": plain },
            ]);
            self.send("apply", json!({ "commands": commands }));
        } else {
            self.send("generators.set", plain);
        }
    }

    fn generator_section(&mut self, ui: &mut egui::Ui, c: &Clip, acts: &mut Vec<Act>) {
        let rows = color_rows(c);
        let gradient = gradient_of(c);
        let level = ebu_level_of(c);
        if rows.is_empty() && gradient.is_none() && level.is_none() {
            return;
        }
        let mut new_level = None;
        let stored_of = |param: &str| rows.iter().find(|r| r.param == param).map(|r| r.stored);
        let mut held = self.inspector.recolored.take().filter(|r| {
            r.clip == c.id
                && stored_of(r.param).is_some_and(|stored| {
                    r.since
                        .is_none_or(|s| landing(r.to, s.elapsed(), r.from, stored).is_some())
                })
        });
        let at = self.snap.timeline.position;
        let inspector = &self.inspector;
        group(
            ui,
            "Generator",
            |_| (),
            |ui| {
                if let Some(now) = level {
                    label(ui, "Level", now != EbuLevel::default());
                    egui::ComboBox::from_id_salt("inspector-ebu-level")
                        .selected_text(ebu_level_label(now))
                        .show_ui(ui, |ui| {
                            for l in EbuLevel::ALL {
                                if ui.selectable_label(l == now, ebu_level_label(l)).clicked()
                                    && l != now
                                {
                                    new_level = Some(l);
                                }
                            }
                        });
                    ui.end_row();
                }
                for axis in [Axis::X, Axis::Y] {
                    let Some(g) = gradient else {
                        break;
                    };
                    let key = Key::Center(axis);
                    let shown = g.center_at(axis, c.content_at(at) as f64);
                    let keys = g.keys(axis);
                    let set = !keys.is_empty() || shown != key.usual();
                    let value = (set, shown, *CENTER.start()..=*CENTER.end());
                    let marks = Some(mark(c, keys, at));
                    field(ui, key, inspector, value, keyed_look(false), marks, acts);
                }
                for row in &rows {
                    let mine = held.as_ref().filter(|r| r.param == row.param);
                    let mut rgb = mine.map_or(row.stored, |r| r.to);
                    label(ui, row.label, rgb != row.usual);
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        held = Some(Recolored {
                            clip: c.id.clone(),
                            param: row.param,
                            from: row.stored,
                            to: rgb,
                            since: None,
                        });
                    }
                    ui.end_row();
                }
            },
        );
        if let Some(r) = held.as_mut().filter(|r| r.since.is_none())
            && !ui.input(|i| i.pointer.any_down())
        {
            let mut params = json!({ "clip": c.id });
            params[r.param] = json!(vidcut_core::model::hex(r.to));
            self.send("generators.set", params);
            r.since = Some(Instant::now());
        }
        self.inspector.recolored = held;
        if let Some(l) = new_level {
            self.send("generators.set", json!({ "clip": c.id, "level": l }));
        }
    }

    fn input_lut_section(&mut self, ui: &mut egui::Ui, p: &Project, chosen: &[Chosen]) {
        let mut media: Vec<String> = chosen
            .iter()
            .filter_map(|c| p.clip(&c.id))
            .filter(|c| c.video && !c.media.is_empty())
            .map(|c| c.media.clone())
            .collect();
        media.sort_unstable();
        media.dedup();
        let Some(first) = media.first().and_then(|id| p.media(id)) else {
            return;
        };
        let now = first.input_lut.as_deref();
        let any = media
            .iter()
            .any(|id| p.media(id).is_some_and(|m| m.input_lut.is_some()));
        let mut pick = None;
        let header = |ui: &mut egui::Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(any, egui::Button::new("Reset")).clicked()
            })
            .inner
        };
        let list = &*self.snap.luts;
        let cleared = group(ui, "LUT", header, |ui| {
            label(ui, "Input LUT", any);
            pick = super::luts::combo(ui, "inspector-input-lut", list, now, 170.0).1;
            ui.end_row();
        });
        if cleared {
            pick = Some(None);
        }
        if let Some(path) = pick {
            let path = path.unwrap_or_default();
            self.send("media.set", json!({ "media": media, "input_lut": path }));
        }
    }

    pub(super) fn tracks_running(&self) -> Vec<String> {
        let jobs = self.snap.jobs.iter();
        let tracks = jobs.filter(|j| j.unfinished() && j.kind == "track");
        tracks.map(|j| j.id.clone()).collect()
    }

    pub(super) fn stop_tracks(&mut self) {
        for id in self.tracks_running() {
            self.send("jobs.cancel", json!({ "job": id }));
        }
    }

    pub(super) fn stop_tracks_window(&mut self, ctx: &egui::Context) {
        let Some(fresh) = self.inspector.stopping.as_mut() else {
            return;
        };
        let fresh = std::mem::replace(fresh, false);
        if self.tracks_running().is_empty() {
            self.inspector.stopping = None;
            return;
        }
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("stop-tracking")).show(ctx, |ui| {
            ui.set_max_width(super::dialog::WIDTH);
            ui.label(RichText::new("Stop Tracking?").strong());
            super::dialog::footer(ui, |ui| {
                if super::dialog::main_button(ui, "Stop", true) {
                    done = Some(true);
                }
                let keep = ui.button("Keep Tracking");
                if fresh {
                    keep.request_focus();
                }
                if keep.clicked() {
                    done = Some(false);
                }
            });
        });
        if done.is_none() && super::workspace::escape_cancels(ctx, &modal) {
            done = Some(false);
        }
        let Some(stop) = done else {
            return;
        };
        self.inspector.stopping = None;
        if stop {
            self.stop_tracks();
        }
    }

    pub(super) fn ask(&mut self, asks: Vec<(&'static str, Value)>, wanted: Wanted) {
        if model_needs(wanted).is_empty() {
            for (method, params) in asks {
                self.send(method, params);
            }
        } else {
            self.inspector.finding = Some(Finding { asks, wanted });
        }
    }

    pub(super) fn motion_prompt(&mut self, ctx: &egui::Context) {
        let Some(finding) = self.inspector.finding.clone() else {
            return;
        };
        let needs = model_needs(finding.wanted);
        let download = match needs.is_empty() {
            true => Some(false),
            false => {
                match super::speech::ask_download(ctx, "motion-download", &needs, "Download") {
                    Some(true) => Some(true),
                    Some(false) => {
                        self.inspector.finding = None;
                        return;
                    }
                    None => None,
                }
            }
        };
        let Some(download) = download else {
            return;
        };
        self.inspector.finding = None;
        for (method, mut params) in finding.asks {
            if download {
                with_model(method, &mut params);
            }
            self.send(method, params);
        }
    }

    fn upscale_section(&mut self, ui: &mut egui::Ui, p: &Project, chosen: &[Chosen]) {
        use super::upscale::{SHARPNESS, UPSCALERS, label_of, unfit, upscaler_text};
        let mut media: Vec<String> = chosen
            .iter()
            .filter_map(|c| p.clip(&c.id))
            .map(|c| c.media.clone())
            .collect();
        media.sort_unstable();
        media.dedup();
        let Some(now) = media.first().and_then(|id| p.media(id)).map(|m| m.upscale) else {
            return;
        };
        let mut put = None;
        let header = |ui: &mut egui::Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(!now.is_off(), egui::Button::new("Reset"))
                    .clicked()
            })
            .inner
        };
        let shown = vidcut_core::render::upscale_of(now, &p.settings);
        let cleared = group(ui, "Upscale", header, |ui| {
            let on = !now.is_off();
            label(ui, "Upscale", on);
            dialog::switch(ui, |ui| {
                for (value, text) in [(false, "Off"), (true, "On")] {
                    if ui.selectable_label(on == value, text).clicked() && on != value {
                        put = Some(json!({ "upscale": value }));
                    }
                }
            });
            ui.end_row();
            label(ui, "Upscaler", on);
            ui.add_enabled_ui(on, |ui| {
                let project = p.settings.upscaler;
                let text = |u, l| upscaler_text(u, l, project);
                egui::ComboBox::from_id_salt("inspector-upscaler")
                    .selected_text(text(now.upscaler, label_of(UPSCALERS, now.upscaler)))
                    .show_ui(ui, |ui| {
                        for &(upscaler, l) in UPSCALERS {
                            if ui
                                .selectable_label(now.upscaler == upscaler, text(upscaler, l))
                                .clicked()
                            {
                                put = Some(json!({ "upscaler": upscaler }));
                            }
                        }
                    });
            });
            ui.end_row();
            let classic = on && shown.upscaler == Upscaler::Classic;
            let row = |ui: &mut egui::Ui,
                       name: &str,
                       enabled: bool,
                       pick: &mut dyn FnMut(&mut egui::Ui)| {
                label(ui, name, enabled);
                ui.add_enabled_ui(enabled, |ui| dialog::switch(ui, |ui| pick(ui)));
                ui.end_row();
            };
            let files = media.iter().filter_map(|id| p.media(id));
            if let Some(text) = unfit(shown, files, self.timeline_colors()) {
                ui.label("");
                dialog::warn(ui, text);
                ui.end_row();
            }
            row(ui, "Sharpness", classic, &mut |ui| {
                for (sharpness, text) in SHARPNESS {
                    if ui
                        .selectable_label(now.sharpness == sharpness, text)
                        .clicked()
                    {
                        put = Some(json!({ "sharpness": sharpness }));
                    }
                }
            });
        });
        if cleared {
            put = Some(json!({ "upscale": false }));
        }
        if let Some(params) = put {
            self.set_upscale(&media, params);
        }
    }

    fn audio_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sounds: &[Sound],
        acts: &mut Vec<Act>,
    ) {
        let count = sounds.len();
        let header = |ui: &mut egui::Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let normalize = ui.button("Normalize…").clicked();
                if count > 1 {
                    ui.label(dim(format!("{count} clips")));
                }
                normalize
            })
            .inner
        };
        let mut edit_compressor = false;
        let mut edit_noise = false;
        let mut edit_reverb = false;
        let normalize = group(ui, "Audio", header, |ui| {
            let first = &sounds[0];
            let off = count > 1 && sounds.iter().any(|s| s.keyed);
            let set = !off
                && sounds
                    .iter()
                    .any(|s| s.keyed || s.gain != Key::Volume.usual());
            let volume = (set, first.gain, *GAIN.start()..=*GAIN.end());
            let keys = p.clip(&first.id).filter(|_| count == 1).and_then(|c| {
                c.audio
                    .as_ref()
                    .map(|a| mark(c, &a.gain_keys, self.snap.timeline.position))
            });
            field(
                ui,
                Key::Volume,
                &self.inspector,
                volume,
                keyed_look(off),
                keys,
                acts,
            );
            let pan_off = count > 1 && sounds.iter().any(|s| s.pan_keyed);
            let panned = !pan_off
                && sounds
                    .iter()
                    .any(|s| s.pan_keyed || s.pan != Key::Pan.usual());
            let pan = (panned, first.pan, *PAN.start()..=*PAN.end());
            ui.horizontal(|ui| {
                let mut on = first.pan_on;
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::PanOn(on));
                }
                label(ui, Key::Pan.label(), panned);
            });
            let pan_keys = p.clip(&first.id).filter(|_| count == 1).and_then(|c| {
                c.audio
                    .as_ref()
                    .map(|a| mark(c, &a.pan_keys, self.snap.timeline.position))
            });
            field_rest(
                ui,
                Key::Pan,
                &self.inspector,
                pan,
                keyed_look(pan_off),
                pan_keys,
                acts,
            );
            label(ui, "Mute", sounds.iter().any(|s| s.muted));
            let mut on = first.muted;
            if ui.checkbox(&mut on, "").clicked() {
                acts.push(Act::Mute(on));
            }
            ui.end_row();
            let compressor = |id: &str| {
                p.clip(id)
                    .and_then(|c| c.audio.as_ref())
                    .and_then(|a| a.compressor)
            };
            let compressed = sounds
                .iter()
                .any(|s| compressor(&s.id).is_some_and(|c| c.heard()));
            label(ui, "Compressor", compressed);
            ui.horizontal(|ui| {
                let mut on = compressor(&first.id).is_some_and(|c| c.compressor.on);
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::Compress(on));
                }
                edit_compressor = ui.button("Edit…").clicked();
            });
            ui.end_row();
            let denoise = |id: &str| {
                p.clip(id)
                    .and_then(|c| c.audio.as_ref())
                    .and_then(|a| a.noise_reduction)
            };
            let denoised = sounds
                .iter()
                .any(|s| denoise(&s.id).is_some_and(|n| n.heard()));
            label(ui, "Noise Reduction", denoised);
            ui.horizontal(|ui| {
                let mut on = denoise(&first.id).is_some_and(|n| n.on);
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::Denoise(on));
                }
                edit_noise = ui.button("Edit…").clicked();
            });
            ui.end_row();
            let reverb = |id: &str| {
                p.clip(id)
                    .and_then(|c| c.audio.as_ref())
                    .and_then(|a| a.reverb)
            };
            let reverbed = sounds
                .iter()
                .any(|s| reverb(&s.id).is_some_and(|r| r.heard()));
            label(ui, "Reverb", reverbed);
            ui.horizontal(|ui| {
                let mut on = reverb(&first.id).is_some_and(|r| r.on);
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::Reverb(on));
                }
                edit_reverb = ui.button("Edit…").clicked();
            });
            ui.end_row();
            let isolated = sounds.iter().any(|s| heard(p, &s.id).flatten().is_some());
            label(ui, "Voice Isolation", isolated);
            ui.horizontal(|ui| {
                let on = Isolate::Clips(sounds.iter().map(|s| s.id.clone()).collect());
                self.isolation_controls(ui, on, heard(p, &first.id).flatten(), "");
            });
            ui.end_row();
        });
        let first_id = sounds[0].id.clone();
        let clip_plugins: Vec<vidcut_core::model::AudioPlugin> = p
            .clip(&first_id)
            .and_then(|c| c.audio.as_ref())
            .map(|a| a.plugins.clone())
            .unwrap_or_default();
        let plugin_groups = self.plugins_ui.enabled_by_category();
        let mut plugin_req: Option<(&'static str, Value)> = None;
        let mut open_plugin_idx: Option<usize> = None;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Audio Plugins").strong());
            ui.menu_button("Add…", |ui| {
                super::plugin_window::plugin_category_menu(ui, &plugin_groups, |info| {
                    let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                    plugin_req = Some((
                        "plugins.add",
                        json!({ "clips": ids, "plugin": info.id, "format": info.format }),
                    ));
                });
            });
        });
        let total_plugins = clip_plugins.len();
        for (idx, plug) in clip_plugins.iter().enumerate() {
            ui.horizontal(|ui| {
                let mut on = plug.on;
                if ui.checkbox(&mut on, "").clicked() {
                    plugin_req = Some((
                        "plugins.set",
                        json!({ "clip": first_id, "plugin": idx, "on": on }),
                    ));
                }
                ui.add(egui::Label::new(plug.display_name()).truncate());
                if ui.small_button("Controls").clicked() {
                    open_plugin_idx = Some(idx);
                }
                if idx > 0 && ui.small_button(ARROW_UP).on_hover_text("Move Up").clicked() {
                    plugin_req = Some((
                        "plugins.move",
                        json!({ "clip": first_id, "plugin": idx, "to": idx - 1 }),
                    ));
                }
                if idx + 1 < total_plugins
                    && ui
                        .small_button(ARROW_DOWN)
                        .on_hover_text("Move Down")
                        .clicked()
                {
                    plugin_req = Some((
                        "plugins.move",
                        json!({ "clip": first_id, "plugin": idx, "to": idx + 1 }),
                    ));
                }
                if ui
                    .small_button(ARROW_COUNTER_CLOCKWISE)
                    .on_hover_text("Reset")
                    .clicked()
                {
                    plugin_req =
                        Some(("plugins.reset", json!({ "clip": first_id, "plugin": idx })));
                }
                if ui.small_button(TRASH).on_hover_text("Delete").clicked() {
                    plugin_req =
                        Some(("plugins.remove", json!({ "clip": first_id, "plugin": idx })));
                }
            });
        }
        if let Some((method, params)) = plugin_req {
            self.send(method, params);
        }
        if let Some(idx) = open_plugin_idx {
            let _ = self.open_clip_plugin(&first_id, idx, None);
        }
        if normalize {
            self.open_normalize(sounds.iter().map(|s| s.id.clone()).collect());
        }
        if edit_compressor {
            self.open_compressor(sounds.iter().map(|s| s.id.clone()).collect());
        }
        if edit_noise {
            self.open_noise(sounds.iter().map(|s| s.id.clone()).collect());
        }
        if edit_reverb {
            self.open_reverb(sounds.iter().map(|s| s.id.clone()).collect());
        }
    }

    fn show_boxes(&mut self, chosen: &[Chosen]) {
        let boxes = Overlay::Tool(PictureTool::DynamicZoom);
        self.timeline.picture_grab.show(boxes);
        let Some(p) = self.project_shared() else {
            return;
        };
        let at = self.snap.player(PlayerId::Timeline).position;
        let ids: Vec<String> = chosen.iter().map(|c| c.id.clone()).collect();
        if target(&p, &ids, at).is_none()
            && let Some(c) = chosen.first().and_then(|c| p.clip(&c.id))
        {
            self.seek(PlayerId::Timeline, c.start, false);
        }
    }

    fn inspect(&mut self, act: Act, (chosen, sounds, paced): Lists<'_>) {
        let held_on = |i: &Inspector, f: Key| i.held.as_ref().is_some_and(|h| h.field == f);
        match act {
            Act::NodeReset | Act::NodeActive | Act::ViewOn(_) | Act::Element(_) => {}
            Act::Denoise(on) => {
                let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                self.send(
                    "clip.set",
                    json!({ "clips": ids, "noise_reduction": { "on": on } }),
                );
            }
            Act::Reverb(on) => {
                let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                self.send("clip.set", json!({ "clips": ids, "reverb": { "on": on } }));
            }
            Act::Compress(on) => {
                let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                self.send(
                    "clip.set",
                    json!({ "clips": ids, "compressor": { "on": on } }),
                );
            }
            Act::Hold(field, value) => {
                self.inspector.held = Some(Held {
                    field,
                    value,
                    from: value,
                    start: chosen.to_vec(),
                    dragging: true,
                });
            }
            Act::Drag(field, value) => {
                if let Some(h) = self.inspector.held.as_mut().filter(|h| h.field == field) {
                    h.value = match field {
                        Key::Speed => value.max(*SpeedDialog::PERCENT.start()),
                        _ => value,
                    };
                }
            }
            Act::Land(field) => {
                let Some(h) = self
                    .inspector
                    .held
                    .take_if(|h| h.field == field && h.dragging)
                else {
                    return;
                };
                if h.value != h.from {
                    self.put(field, h.value, (&h.start, sounds, paced));
                }
            }
            Act::Put(field, value) => {
                if held_on(&self.inspector, field) {
                    self.inspector.held = None;
                }
                self.put(field, value, (chosen, sounds, paced));
            }
            Act::Edit(field, value) => {
                if !held_on(&self.inspector, field) {
                    self.inspector.held = Some(Held {
                        field,
                        value,
                        from: value,
                        start: Vec::new(),
                        dragging: false,
                    });
                }
            }
            Act::Release(field) => {
                if self
                    .inspector
                    .held
                    .as_ref()
                    .is_some_and(|h| h.field == field && !h.dragging)
                {
                    self.inspector.held = None;
                }
            }
            Act::Direction(to) => self.send_speeds((paced, false), None, |d, _| to.turn(d)),
            Act::SpeedEase(ease) => self.ease_sections(paced, ease),
            Act::Ripple(on) => self.inspector.ripple = Some(on),
            Act::Retime(r) => {
                let ids: Vec<String> = paced.iter().map(|c| c.id.clone()).collect();
                self.set_retime(&ids, r);
            }
            Act::FullSpeed => self.send_speeds((paced, true), None, |d, _| {
                Direction::Forward.turn(d);
                d.set_percent(Key::Speed.usual());
            }),
            Act::Link(on) => self.send_pictures(chosen, |c| {
                let [zx, zy] = c.shown.scale();
                Some(Picture {
                    zoom: (on && zx != zy).then_some([zx, zx]).or(c.shown.zoom),
                    zoom_link: (!on).then_some(false),
                    ..c.shown.clone()
                })
            }),
            Act::Flips([across, down]) => self.send_pictures(chosen, |c| {
                Some(Picture {
                    flip_horizontal: across.unwrap_or(c.shown.flip_horizontal),
                    flip_vertical: down.unwrap_or(c.shown.flip_vertical),
                    ..c.shown.clone()
                })
            }),
            Act::Switch(tool, on) => self.send_pictures(chosen, |c| {
                let mut p = c.shown.clone();
                match tool {
                    PictureTool::Transform => p.transform_off = !on,
                    PictureTool::Crop => p.crop_off = !on,
                    PictureTool::DynamicZoom
                    | PictureTool::Composite
                    | PictureTool::Composition
                    | PictureTool::Stabilization => return None,
                }
                Some(p)
            }),
            Act::Zooming(on) => {
                self.send_pictures(chosen, |c| {
                    let z = c.shown.dynamic_zoom;
                    Some(Picture {
                        dynamic_zoom: if on {
                            z.or(Some(DynamicZoom::default()))
                        } else {
                            None
                        },
                        ..c.shown.clone()
                    })
                });
                if on {
                    self.show_boxes(chosen);
                }
            }
            Act::Boxes => {
                if self.timeline.picture_grab.tool == Some(PictureTool::DynamicZoom) {
                    self.timeline.picture_grab.tool = None;
                } else {
                    self.show_boxes(chosen);
                }
            }
            Act::Ease(ease) => self.send_pictures(chosen, |c| {
                let z = c.shown.dynamic_zoom?;
                Some(Picture {
                    dynamic_zoom: Some(DynamicZoom { ease, ..z }),
                    ..c.shown.clone()
                })
            }),
            Act::Mode(mode) => self.send_pictures(chosen, |c| {
                Some(Picture {
                    composite_mode: Some(mode).filter(|m| *m != CompositeMode::Normal),
                    ..c.shown.clone()
                })
            }),
            Act::Scaling(scaling) => self.send_pictures(chosen, |c| {
                Some(Picture {
                    scaling,
                    ..c.shown.clone()
                })
            }),
            Act::Follow(follow) => self.send_pictures(chosen, |c| {
                Some(Picture {
                    follow: follow.clone(),
                    ..c.shown.clone()
                })
            }),
            Act::Swap => self.send_pictures(chosen, |c| {
                let z = c.shown.dynamic_zoom?;
                Some(Picture {
                    dynamic_zoom: Some(z.swapped()),
                    ..c.shown.clone()
                })
            }),
            Act::Clear(tool) => self.clear_pictures(chosen, tool),
            Act::PanOn(on) => {
                let ids: Vec<&str> = sounds
                    .iter()
                    .filter(|s| s.pan_on != on)
                    .map(|s| s.id.as_str())
                    .collect();
                if !ids.is_empty() {
                    self.send("clip.set", json!({ "clips": ids, "pan_on": on }));
                }
            }
            Act::Mute(on) => {
                let ids: Vec<&str> = sounds
                    .iter()
                    .filter(|s| s.muted != on)
                    .map(|s| s.id.as_str())
                    .collect();
                if !ids.is_empty() {
                    self.send("clip.set", json!({ "clips": ids, "muted": on }));
                }
            }
            Act::Step(key, dir) => self.step_key(key, dir, (chosen, sounds, paced)),
            Act::Toggle(key) => self.toggle_key(key, (chosen, sounds, paced)),
            Act::KeyEase(key, ease) => self.ease_key(key, ease, chosen, sounds),
            Act::ResetChannel(field) => self.reset_channel(field, chosen),
            Act::ResetCenter(axis) => self.reset_center(axis, chosen),
            Act::EffectSet(n, params) => self.send_effect("effects.set", chosen, n, params),
            Act::EffectStep(n, dir) => self.step_effect(n, dir, chosen),
            Act::EffectKey(n, ease) => self.key_effect(n, ease, chosen),
            Act::GroupStep(tool, dir) => self.step_group(tool, dir, chosen),
            Act::GroupKey(tool, ease) => self.key_group(tool, ease, chosen),
            Act::EffectReset(n) => self.send_effect("effects.reset", chosen, n, json!({})),
            Act::EffectRemove(n) => self.send_effect("effects.remove", chosen, n, json!({})),
            Act::EffectMove(n, to) => {
                self.send_effect("effects.move", chosen, n, json!({ "to": to }));
            }
            Act::EffectOpen(n) => {
                let i = &mut self.inspector;
                i.effect_shut = i.effect_picked == Some(n) && !i.effect_shut;
                i.effect_picked = Some(n);
            }
            Act::Tab(tab) => self.inspector.tab = tab,
            Act::Tint(effect, from, to) => {
                if let Some(c) = chosen.first() {
                    self.inspector.tinted = Some(Tinted {
                        clip: c.id.clone(),
                        effect,
                        from,
                        to,
                        since: None,
                    });
                }
            }
            Act::Unkey(key) => {
                let is_pan = key == Key::Pan;
                let keyed: Vec<&str> = sounds
                    .iter()
                    .filter(|s| if is_pan { s.pan_keyed } else { s.keyed })
                    .map(|s| s.id.as_str())
                    .collect();
                if keyed.is_empty() {
                    match key {
                        Key::Pan => self.send_pan(sounds, Key::Pan.usual()),
                        _ => self.send_volume(sounds, Key::Volume.usual()),
                    }
                    return;
                }
                let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                let commands = if is_pan {
                    json!([
                        { "method": "keyframes.remove", "params": { "clips": keyed, "param": "pan" } },
                        { "method": "clip.set", "params": { "clips": ids, "pan": 0.0 } },
                    ])
                } else {
                    json!([
                        { "method": "keyframes.remove", "params": { "clips": keyed } },
                        { "method": "clip.set", "params": { "clips": ids, "gain_db": 0.0 } },
                    ])
                };
                self.send("apply", json!({ "commands": commands }));
            }
        }
    }

    fn settle_tint(&mut self, chosen: &[Chosen], held: bool) {
        let Some(t) = self.inspector.tinted.as_mut() else {
            return;
        };
        let stored = chosen
            .first()
            .filter(|c| c.id == t.clip)
            .and_then(|c| c.shown.effects.get(t.effect))
            .and_then(|e| match &e.kind {
                EffectKind::Vignette(v) => Some(tint_bytes(v.tint())),
                _ => None,
            });
        let Some(stored) = stored else {
            self.inspector.tinted = None;
            return;
        };
        match t.since {
            Some(since) if landing(t.to, since.elapsed(), t.from, stored).is_none() => {
                self.inspector.tinted = None;
            }
            None if !held => {
                t.since = Some(Instant::now());
                let (n, to) = (t.effect, t.to);
                let color = to.map(|c| f64::from(c) / 255.0);
                self.send_effect("effects.set", chosen, n, json!({ "color": color }));
            }
            _ => {}
        }
    }

    pub(super) fn inspector_saw_selection(&mut self) {
        let s = &self.snap.selection;
        self.inspector.seen = Some((s.clips.clone(), s.cues.clone()));
    }

    fn follow_selection(&mut self) {
        let s = &self.snap.selection;
        let now = (s.clips.clone(), s.cues.clone());
        if self.inspector.seen.as_ref() == Some(&now) {
            return;
        }
        let title = self.project_shared().and_then(|p| {
            let is_title = |id: &String| p.clip(id).is_some_and(|c| c.title.is_some());
            let several = now.0.len() > 1 && now.1.is_empty() && now.0.iter().all(is_title);
            now.0
                .iter()
                .find(|id| is_title(id))
                .filter(|_| !several)
                .cloned()
        });
        if let Some(id) = title {
            self.inspect_title(&id, false);
        } else if let Some(id) = now.1.first().cloned() {
            self.inspect_cue(&id, false);
        } else {
            self.close_forms();
        }
        self.inspector.seen = Some(now);
    }

    pub(super) fn inspector_commits(&self) -> bool {
        self.inspector.commit
    }

    pub(super) fn inspector_panel(&mut self, ui: &mut egui::Ui) {
        let focus = ui.ctx().memory(|m| m.focused());
        self.inspector.timeline = self.timeline_colors();
        let i = &mut self.inspector;
        i.moved |= focus != i.focus;
        i.focus = focus;
        i.commit = (focus.is_none() || i.moved) && !ui.input(|i| i.pointer.any_down());
        i.moved &= !i.commit;
        self.follow_selection();
        let chosen = self.chosen();
        let sounds = self.sounds();
        if sounds.iter().all(|s| s.gain == s.stored) {
            self.inspector.gained = None;
        }
        let paced = self.paced();
        if paced.iter().all(|c| c.shown == c.stored) {
            self.inspector.retimed = None;
        }
        let ripple = self.ripple();
        let dropped = self.dropped();
        let gone = |k: Key| match k {
            Key::Picture(_) | Key::Center(_) => chosen.is_empty(),
            Key::Effect(n, _) => chosen.first().is_none_or(|c| c.shown.effects.len() <= n),
            Key::Node(..) | Key::Part(..) => true,
            Key::Volume | Key::Pan => sounds.is_empty(),
            Key::Speed | Key::Rate | Key::Length => paced.is_empty(),
        };
        if self.inspector.held.as_ref().is_some_and(|h| gone(h.field)) {
            self.inspector.held = None;
        }
        let mut acts = Vec::new();
        self.settle_tabs(&chosen, &sounds);
        let shared = self.project_shared();
        let first = shared.as_ref().and_then(|p| {
            let top = chosen.first().map(|c| &c.id);
            let id = top
                .or(sounds.first().map(|s| &s.id))
                .or(paced.first().map(|c| &c.id))?;
            p.clip(id)
        });
        let has = |t: Tab| tab_has(t, &chosen, &sounds);
        let tab = Some(self.inspector.tab)
            .filter(|t| has(*t))
            .unwrap_or(Tab::Video);
        if let (Some(p), Some(first)) = (&shared, first) {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if chosen.len() > 1 {
                        ui.label(dim(format!("{} clips selected", chosen.len())));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let text = RichText::new(name(p, first)).strong();
                        ui.add(egui::Label::new(text).truncate());
                    });
                });
            });
            if has(Tab::Video) || has(Tab::Audio) {
                ui.horizontal(|ui| {
                    for t in Tab::ALL {
                        let button = egui::Button::selectable(t == tab, t.name());
                        if ui.add_enabled(has(t), button).clicked() {
                            acts.push(Act::Tab(t));
                        }
                    }
                });
            }
        }
        egui::ScrollArea::vertical()
            .id_salt(tab)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width() - dialog::scroll_room(ui));
                let titled = (first.is_none() || tab == Tab::Video) && self.title_form(ui);
                let forms =
                    titled | self.cue_form(ui) | self.track_form(ui) | self.transition_form(ui);
                let (Some(p), Some(first)) = (&shared, first) else {
                    if shared.is_some() && !forms {
                        ui.label(dim("Select a clip with a picture or sound"));
                    }
                    return;
                };
                if tab == Tab::Video {
                    self.generator_section(ui, first, &mut acts);
                }
                if tab == Tab::Video && !chosen.is_empty() {
                    let boxes = self.timeline.picture_grab.tool == Some(PictureTool::DynamicZoom);
                    let at = self.snap.timeline.position;
                    transform(ui, &self.inspector, p, at, &chosen, &mut acts);
                    follow_section(ui, p, &chosen, &mut acts);
                    let ids: Vec<String> = chosen.iter().map(|c| c.id.clone()).collect();
                    self.reframe_section(ui, p, &ids);
                    let i = &self.inspector;
                    crop(ui, i, p, at, &chosen, &mut acts);
                    dynamic_zoom(ui, i, p, at, &chosen, boxes, &mut acts);
                    composite(ui, i, p, at, &chosen, &mut acts);
                    scaling(ui, &chosen, &mut acts);
                    self.input_lut_section(ui, p, &chosen);
                    self.upscale_section(ui, p, &chosen);
                }
                if tab == Tab::Effects && !chosen.is_empty() {
                    effects(ui, &self.inspector, p, &chosen[0], &mut acts);
                }
                if tab == Tab::Audio && !sounds.is_empty() {
                    self.audio_section(ui, p, &sounds, &mut acts);
                }
                if tab != Tab::Effects && !paced.is_empty() {
                    let state = (&self.inspector, &**p, dropped);
                    let at = self.snap.timeline.position;
                    speed_section(ui, state, (&paced, at), ripple, &mut acts);
                } else if tab == Tab::Video && !first.takes_speed() {
                    shut_group(ui, "Speed");
                }
                if tab == Tab::Video && !chosen.is_empty() {
                    let ids: Vec<String> = chosen.iter().map(|c| c.id.clone()).collect();
                    self.camera_raw_section(ui, p, &ids);
                    self.stabilization_section(ui, p, &ids);
                }
                if tab == Tab::Audio && !sounds.is_empty() {
                    let ids: Vec<String> = sounds.iter().map(|s| s.id.clone()).collect();
                    self.equalizer_section(ui, p, &ids);
                    self.leveler_section(ui, p, &ids);
                }
            });
        for act in acts {
            self.inspect(act, (&chosen, &sounds, &paced));
        }
        self.settle_tint(&chosen, ui.input(|i| i.pointer.any_down()));
        self.sync_picture_preview();
    }

    fn camera_raw_section(&mut self, ui: &mut egui::Ui, p: &Project, ids: &[String]) {
        let Some(id) = ids.first() else {
            return;
        };
        let Some(clip) = p.clip(id) else {
            return;
        };
        let Some(info) = p
            .media(&clip.media)
            .and_then(|m| m.info.video.as_ref())
            .and_then(|v| v.raw.as_ref())
        else {
            return;
        };
        let mut action = super::camera_raw::ClipRawAction::default();
        egui::CollapsingHeader::new("Camera Raw")
            .default_open(true)
            .show(ui, |ui| {
                action = super::camera_raw::clip_controls(
                    ui,
                    "inspector-raw",
                    &p.settings.camera_raw,
                    clip.camera_raw.as_ref(),
                    info,
                    true,
                );
            });
        if action.reset {
            self.send("raw.reset", json!({ "clips": ids }));
        } else if let Some(raw) = action.changed {
            let mut params = serde_json::to_value(&raw).unwrap_or_else(|_| json!({}));
            if let Some(obj) = params.as_object_mut() {
                obj.insert("clips".into(), json!(ids));
            }
            self.send("raw.set", params);
        }
        if action.save_sidecar {
            self.send("raw.sidecar", json!({ "clip": id, "action": "save" }));
        }
        if action.reload_sidecar {
            self.send("raw.sidecar", json!({ "clip": id, "action": "reload" }));
        }
    }
}
