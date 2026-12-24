use crate::bridge::ask;
use crate::controls::speed::SpeedDialog;
use std::ops::RangeInclusive;
use vidcut_commands::EffectChange;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::generators::Axis;
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{
    Border, Clip, DynamicZoom, Effect, EffectKind, EffectValue, Glow, Picture, Timed, ZoomBox,
};

use super::controls::Chosen;
use super::nodes::node_speed;

pub(super) const SAME: f64 = 1e-9;
pub(super) const FIELD_WIDTH: f32 = 76.0;
pub(super) const TOOL_FIELD_WIDTH: f32 = 54.0;
pub(super) const TEXT_SIZE_SPEED: f64 = 0.0005;
pub(super) const NAME_WIDTH: f32 = 140.0;
pub(super) const BLUR_SIZE: [f64; 2] = [1.3, 1.3];
pub(super) const BETTER_SIDE: u32 = 1920;
pub(super) const FIND_SAME: f64 = 1e-6;
pub(super) const FIND_VALUES: [(&str, &str, &str); 7] = [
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
pub(crate) enum Field {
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
    Distortion,
    Opacity,
    StartZoom,
    StartX,
    StartY,
    EndZoom,
    EndX,
    EndY,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Picture(Field),
    Effect(usize, EffectValue, usize),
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
pub(crate) enum Part {
    Element(u8),
    Modifier(u32),
    ModifierElement(u32, u8),
    Pattern(u32),
}

pub(super) fn effect_speed(v: EffectValue) -> f64 {
    use EffectValue as V;
    match v {
        V::PixelFrequency | V::Rotation => 0.5,
        V::MaxInput | V::MaxOutput | V::SatRolloffStart => 1.0,
        V::SatRolloffLimit => 10.0,
        V::BlurRadius | V::InOutRatio => 0.5,
        V::CleanBlack | V::CleanWhite | V::BlackClip | V::WhiteClip | V::MorphRadius => 0.25,
        V::Adaptation => 0.1,
        V::HorizontalRed
        | V::HorizontalGreen
        | V::HorizontalBlue
        | V::HorizontalAlpha
        | V::VerticalRed
        | V::VerticalGreen
        | V::VerticalBlue
        | V::VerticalAlpha
        | V::SharpenAmount
        | V::FineDetails
        | V::MediumDetails
        | V::LargeDetails
        | V::SharpenChroma => 0.01,
        V::Position | V::Center => 0.001,
        V::FineDetailSize => 0.0005,
        _ => 0.005,
    }
}

pub(super) fn effect_read(e: &Effect, v: EffectValue) -> Option<([f64; 2], RangeInclusive<f64>)> {
    let (point, range) = e.read_point(v)?;
    let (lo, hi) = match (&e.kind, v) {
        (EffectKind::Glow(_), EffectValue::Spread) => Glow::SPREADS,
        _ => range,
    };
    Some((point, lo..=hi))
}

pub(super) fn effect_usual(e: &Effect, v: EffectValue, axis: usize) -> f64 {
    e.kind().made().read_point(v).map_or(0.0, |(p, _)| p[axis])
}

pub(super) fn effect_put(e: &Effect, (v, axis): (EffectValue, usize), to: f64) -> Effect {
    let Some((mut point, range)) = effect_read(e, v) else {
        return e.clone();
    };
    point[axis] = to.clamp(*range.start(), *range.end());
    let mut out = e.clone();
    out.write_point(v, point);
    ask().effect_checked(&out).unwrap_or_else(|_| e.clone())
}

pub(super) fn effect_change(e: &Effect, v: EffectValue) -> EffectChange {
    use EffectValue as V;
    let mut out = EffectChange::default();
    match (&e.kind, v) {
        (
            EffectKind::GaussianBlur(g),
            V::HorizontalRed | V::HorizontalGreen | V::HorizontalBlue | V::HorizontalAlpha,
        ) => out.values.horizontal_channels = Some(g.across_channels().to_vec()),
        (
            EffectKind::GaussianBlur(g),
            V::VerticalRed | V::VerticalGreen | V::VerticalBlue | V::VerticalAlpha,
        ) => out.values.vertical_channels = Some(g.down_channels().to_vec()),
        (
            EffectKind::Glow(g),
            V::RelativeSpreadRed | V::RelativeSpreadGreen | V::RelativeSpreadBlue,
        ) => out.values.relative_spread = Some(g.relative().to_vec()),
        (EffectKind::Glow(g), V::ColorFilterRed | V::ColorFilterGreen | V::ColorFilterBlue) => {
            out.values.color_filter = Some(g.filter().to_vec())
        }
        (
            EffectKind::Glow(g),
            V::SecondaryColorRed | V::SecondaryColorGreen | V::SecondaryColorBlue,
        ) => out.values.secondary_color = Some(g.second_color().to_vec()),
        (
            EffectKind::FilmGrain(g),
            V::ChannelGainRed | V::ChannelGainGreen | V::ChannelGainBlue,
        ) => out.values.channel_gains = Some(g.gains().to_vec()),
        _ => {
            let point = e.read_point(v).map_or([0.0; 2], |(p, _)| p);
            let s = point[0];
            let kv = &mut out.values;
            match v {
                V::Blend => out.blend = Some(s),
                V::Strength => kv.strength = Some(s),
                V::VerticalStrength => kv.vertical_strength = Some(s),
                V::PixelFrequency => kv.pixel_frequency = Some(s),
                V::SmoothStrength => kv.smooth_strength = Some(s),
                V::Aliasing => kv.aliasing = Some(s),
                V::XOffset => kv.x_offset = Some(s),
                V::YOffset => kv.y_offset = Some(s),
                V::Aspect => kv.aspect = Some(s),
                V::Position => kv.position = Some(point.to_vec()),
                V::Threshold => kv.threshold = Some(s),
                V::AlphaThreshold => kv.alpha_threshold = Some(s),
                V::Spread => kv.spread = Some(s),
                V::HvRatio => kv.hv_ratio = Some(s),
                V::Gain => kv.gain = Some(s),
                V::Gamma => kv.gamma = Some(s),
                V::SecondaryGain => kv.secondary_gain = Some(s),
                V::SecondarySpread => kv.secondary_spread = Some(s),
                V::AtmosphereStrength => kv.atmosphere_strength = Some(s),
                V::AtmosphereDetail => kv.atmosphere_detail = Some(s),
                V::AtmosphereScale => kv.atmosphere_scale = Some(s),
                V::AtmosphereRatio => kv.atmosphere_ratio = Some(s),
                V::AtmosphereEvolution => kv.atmosphere_evolution = Some(s),
                V::AtmosphereSeethe => kv.atmosphere_seethe = Some(s),
                V::Recovery => kv.recovery = Some(s),
                V::Opacity => kv.opacity = Some(s),
                V::Texture => kv.texture = Some(s),
                V::GrainSize => kv.grain_size = Some(s),
                V::GrainAspect => kv.grain_aspect = Some(s),
                V::GrainStrength => kv.grain_strength = Some(s),
                V::Offset => kv.offset = Some(s),
                V::Symmetry => kv.symmetry = Some(s),
                V::Freeze => kv.freeze = Some(s >= 0.5),
                V::Softness => kv.softness = Some(s),
                V::Saturation => kv.saturation = Some(s),
                V::DetailLoss => kv.detail_loss = Some(s),
                V::Shadows => kv.shadows = Some(s),
                V::Midtones => kv.midtones = Some(s),
                V::Highlights => kv.highlights = Some(s),
                V::Size => kv.size = Some(s),
                V::Rotation => kv.rotation = Some(s),
                V::Anamorphism => kv.anamorphism = Some(s),
                V::Center => kv.center = Some(point.to_vec()),
                V::Transparency => kv.transparency = Some(s),
                V::SharpenAmount => kv.sharpen_amount = Some(s),
                V::FineDetailSize => kv.fine_detail_size = Some(s),
                V::FineDetails => kv.fine_details = Some(s),
                V::MediumDetails => kv.medium_details = Some(s),
                V::LargeDetails => kv.large_details = Some(s),
                V::SharpenChroma => kv.sharpen_chroma = Some(s),
                V::MaxInput => kv.max_input = Some(s),
                V::MaxOutput => kv.max_output = Some(s),
                V::Adaptation => kv.adaptation = Some(s),
                V::SatRolloffStart => kv.sat_rolloff_start = Some(s),
                V::SatRolloffLimit => kv.sat_rolloff_limit = Some(s),
                V::SaturationKnee => kv.saturation_knee = Some(s),
                V::SaturationMax => kv.saturation_max = Some(s),
                V::KeyWidth => kv.key_width = Some(s),
                V::Despill => kv.despill = Some(s),
                V::BlurRadius => kv.blur_radius = Some(s),
                V::CleanBlack => kv.clean_black = Some(s),
                V::CleanWhite => kv.clean_white = Some(s),
                V::BlackClip => kv.black_clip = Some(s),
                V::WhiteClip => kv.white_clip = Some(s),
                V::InOutRatio => kv.in_out_ratio = Some(s),
                V::MorphRadius => kv.morph_radius = Some(s),
                _ => {}
            }
        }
    }
    out
}

pub(super) fn border_label(b: Border) -> &'static str {
    match b {
        Border::Black => "Black",
        Border::Replicate => "Replicate",
        Border::Reflect => "Reflect",
        Border::WrapAround => "Wrap-Around",
    }
}

pub(super) fn preview_effect_value(
    e: &Effect,
    frame: i64,
    (v, axis): (EffectValue, usize),
    to: f64,
) -> Option<Effect> {
    Some(if !e.keys_of(v).is_empty() {
        let (_, range) = effect_read(e, v)?;
        let mut keyed = e.clone();
        let mut point = e.point_at(v, frame as f64);
        point[axis] = to.clamp(*range.start(), *range.end());
        keyed.put_point(v, frame, point);
        keyed
    } else {
        effect_put(e, (v, axis), to)
    })
}

pub(super) fn preview_vignette_color(e: &Effect, rgb: [u8; 3]) -> Option<Effect> {
    let mut next = e.clone();
    let EffectKind::Vignette(v) = &mut next.kind else {
        return None;
    };
    v.color = Some(rgb.map(|c| f64::from(c) / 255.0));
    Some(next)
}

pub(super) fn knob_picture(
    c: &Chosen,
    (n, v, axis): (usize, EffectValue, usize),
    to: f64,
) -> Option<Picture> {
    let e = c.shown.effects.get(n)?;
    let mut p = c.shown.clone();
    p.effects[n] = preview_effect_value(e, c.frame, (v, axis), to)?;
    Some(p)
}

pub(super) fn effect_key_times(c: Timed<&Clip>, n: usize) -> Vec<i64> {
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
pub(crate) enum Direction {
    Forward,
    Reverse,
    Freeze,
}

impl Direction {
    pub(super) const ALL: [Direction; 3] =
        [Direction::Forward, Direction::Reverse, Direction::Freeze];

    pub(super) fn of(speed: f64) -> Self {
        if speed == 0.0 {
            Direction::Freeze
        } else if speed < 0.0 {
            Direction::Reverse
        } else {
            Direction::Forward
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Direction::Forward => "Forward",
            Direction::Reverse => "Reverse",
            Direction::Freeze => "Freeze",
        }
    }

    pub(super) fn turn(self, d: &mut SpeedDialog) {
        d.freeze = self == Direction::Freeze;
        if !d.freeze {
            d.reverse = self == Direction::Reverse;
        }
    }
}

pub(crate) use crate::controls::keyframe::Shape;

impl Field {
    pub(super) fn label(self) -> &'static str {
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
            Field::Distortion => "Distortion",
            Field::Opacity => "Opacity",
            Field::StartZoom => "Start Zoom",
            Field::StartX => "Start X",
            Field::StartY => "Start Y",
            Field::EndZoom => "End Zoom",
            Field::EndX => "End X",
            Field::EndY => "End Y",
        }
    }

    pub(super) fn starts(self) -> Option<bool> {
        match self {
            Field::StartZoom | Field::StartX | Field::StartY => Some(true),
            Field::EndZoom | Field::EndX | Field::EndY => Some(false),
            _ => None,
        }
    }

    pub(super) fn zoom_box(self, z: &DynamicZoom) -> ZoomBox {
        if self.starts() == Some(false) {
            z.end
        } else {
            z.start
        }
    }

    pub(super) fn suffix(self) -> &'static str {
        match self {
            Field::StartZoom | Field::EndZoom | Field::Opacity => "%",
            Field::Rotation => "°",
            _ => "",
        }
    }

    pub(super) fn speed(self) -> f64 {
        match self {
            Field::Zoom | Field::ZoomX | Field::ZoomY | Field::LinkedZoomY | Field::Distortion => {
                0.005
            }
            Field::Rotation
            | Field::StartZoom
            | Field::EndZoom
            | Field::Softness
            | Field::Opacity => 0.5,
            Field::Pitch | Field::Yaw => 0.01,
            _ => 1.0,
        }
    }

    pub(super) fn usual(self) -> f64 {
        match self {
            Field::Zoom | Field::ZoomX | Field::ZoomY | Field::LinkedZoomY => 1.0,
            Field::EndZoom | Field::Opacity => 100.0,
            Field::StartZoom => 100.0 / DynamicZoom::default().start.size,
            _ => 0.0,
        }
    }

    pub(super) fn axes(self) -> Vec<Field> {
        match self {
            Field::Zoom | Field::ZoomX | Field::ZoomY | Field::LinkedZoomY => {
                vec![Field::ZoomX, Field::ZoomY]
            }
            Field::X | Field::Y => vec![Field::X, Field::Y],
            Field::AnchorX | Field::AnchorY => vec![Field::AnchorX, Field::AnchorY],
            f => vec![f],
        }
    }

    pub(super) fn channel(self) -> Option<PictureValue> {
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
            Field::Distortion => Some(PictureValue::Distortion),
            Field::Opacity => Some(PictureValue::Opacity),
            _ => None,
        }
    }

    pub(super) fn read(self, p: &Picture, s: &Shape, frame: Option<i64>) -> f64 {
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
            Field::Distortion => p.distortion(),
            Field::Opacity => p.opaque() * 100.0,
            Field::StartZoom | Field::EndZoom => 100.0 / b.size,
            Field::StartX | Field::EndX => (0.5 - b.center[0]) / b.size * fw,
            Field::StartY | Field::EndY => (b.center[1] - 0.5) / b.size * fh,
        }
    }

    pub(super) fn is_usual(self, p: &Picture) -> bool {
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
            Field::Distortion => p.distortion() == 0.0,
            Field::Opacity => p.opaque() == 1.0,
            Field::StartZoom | Field::EndZoom => b.size == usual.size,
            Field::StartX | Field::EndX => b.center[0] == usual.center[0],
            Field::StartY | Field::EndY => b.center[1] == usual.center[1],
        }
    }

    pub(super) fn range(self, s: &Shape) -> RangeInclusive<f64> {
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
            Field::Distortion => -Picture::DISTORTION..=Picture::DISTORTION,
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

    pub(super) fn put_at(self, p: &Picture, s: &Shape, v: f64, frame: Option<i64>) -> Picture {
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
            Field::Distortion => out.distortion = Some(v),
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
    pub(super) fn label(self) -> &'static str {
        match self {
            Key::Picture(f) => f.label(),
            Key::Effect(..) | Key::Node(..) | Key::Part(..) => "",
            Key::Center(Axis::X) => "Center X",
            Key::Center(Axis::Y) => "Center Y",
            Key::Volume => "Volume",
            Key::Pan => "Pan",
            Key::Speed => "Speed",
            Key::Rate => "Frames per Second",
            Key::Length => "Duration",
        }
    }

    pub(super) fn prefix(self) -> &'static str {
        match self {
            Key::Picture(Field::Zoom | Field::ZoomX | Field::X | Field::AnchorX) => "X ",
            Key::Picture(Field::LinkedZoomY | Field::ZoomY | Field::Y | Field::AnchorY) => "Y ",
            _ => "",
        }
    }

    pub(super) fn suffix(self) -> &'static str {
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

    pub(super) fn speed(self) -> f64 {
        match self {
            Key::Picture(f) => f.speed(),
            Key::Effect(_, v, _) => effect_speed(v),
            Key::Part(_, Part::Pattern(_), ..) => 0.001,
            Key::Node(_, v, _) | Key::Part(_, _, v, _) => node_speed(v),
            Key::Center(_) => 0.005,
            Key::Volume => 0.1,
            Key::Pan => 0.5,
            Key::Speed | Key::Length => 1.0,
            Key::Rate => 0.1,
        }
    }

    pub(super) fn decimals(self) -> (usize, usize) {
        match self {
            Key::Picture(
                Field::Pitch
                | Field::Yaw
                | Field::Zoom
                | Field::ZoomX
                | Field::ZoomY
                | Field::LinkedZoomY
                | Field::Distortion,
            ) => (3, 3),
            Key::Picture(_) => (0, 2),
            Key::Effect(..) | Key::Node(..) | Key::Part(..) | Key::Center(_) => (3, 3),
            Key::Volume | Key::Pan => (1, 1),
            Key::Speed => (0, 2),
            Key::Rate => (0, 3),
            Key::Length => (0, 0),
        }
    }

    pub(super) fn usual(self) -> f64 {
        match self {
            Key::Picture(f) => f.usual(),
            Key::Effect(..) | Key::Node(..) | Key::Part(..) | Key::Center(_) => 0.0,
            Key::Volume | Key::Pan | Key::Rate | Key::Length => 0.0,
            Key::Speed => 100.0,
        }
    }
}
