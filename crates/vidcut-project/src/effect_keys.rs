use std::collections::HashSet;

use crate::composition::Corner;
use crate::keyframes::{
    drop_channel, ease_mark, hold_channel, put_pair, split_channel, value_at, value_paired,
};
use crate::model::{
    Background, BitmapMask, Blur, ColorSpaceTransform, DaySky, Ease, Effect, EffectKeys,
    EffectKind, EffectValue, FastNoise, FilmGrain, GaussianBlur, Glow, Keyer, Keyframe, Mandelbrot,
    Mask, Merge, MosaicBlur, Node, Pattern, PatternKind, Picture, Plasma, ShadingElement, Sharpen,
    TextPlus, TextStroke, Title, TitleKind, TitleShadow, Tool, Vignette,
};

type Range = (f64, f64);
type Slot<'a> = Option<(&'a mut f64, Range)>;
type Point<'a> = Option<(&'a mut [f64; 2], Range)>;

const BLEND: Range = (0.0, 1.0);
const SWITCH: Range = (0.0, 1.0);
const FINITE: Range = (f64::MIN, f64::MAX);

fn gaussian_slot(b: &mut GaussianBlur, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    let (channels, i) = match value {
        V::Strength => {
            return Some((
                b.strength.get_or_insert(GaussianBlur::STRENGTH),
                GaussianBlur::STRENGTHS,
            ));
        }
        V::VerticalStrength => {
            return Some((
                b.vertical_strength.get_or_insert(GaussianBlur::STRENGTH),
                GaussianBlur::STRENGTHS,
            ));
        }
        V::HorizontalRed => (&mut b.horizontal_channels, 0),
        V::HorizontalGreen => (&mut b.horizontal_channels, 1),
        V::HorizontalBlue => (&mut b.horizontal_channels, 2),
        V::HorizontalAlpha => (&mut b.horizontal_channels, 3),
        V::VerticalRed => (&mut b.vertical_channels, 0),
        V::VerticalGreen => (&mut b.vertical_channels, 1),
        V::VerticalBlue => (&mut b.vertical_channels, 2),
        V::VerticalAlpha => (&mut b.vertical_channels, 3),
        _ => return None,
    };
    Some((
        &mut channels.get_or_insert(GaussianBlur::SAME)[i],
        GaussianBlur::CHANNELS,
    ))
}

fn mosaic_slot(m: &mut MosaicBlur, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    Some(match value {
        V::PixelFrequency => (
            m.pixel_frequency.get_or_insert(MosaicBlur::FREQUENCY),
            MosaicBlur::FREQUENCIES,
        ),
        V::SmoothStrength => (m.smooth_strength.get_or_insert(0.0), MosaicBlur::SMOOTHS),
        V::Aliasing => (
            m.aliasing.get_or_insert(MosaicBlur::ALIASING),
            MosaicBlur::ALIASINGS,
        ),
        V::XOffset => (m.x_offset.get_or_insert(0.0), MosaicBlur::OFFSETS),
        V::YOffset => (m.y_offset.get_or_insert(0.0), MosaicBlur::OFFSETS),
        V::Aspect => (
            m.aspect.get_or_insert(MosaicBlur::STRETCH),
            MosaicBlur::STRETCHES,
        ),
        _ => return None,
    })
}

fn glow_color(value: EffectValue) -> Option<usize> {
    use EffectValue as V;
    match value {
        V::RelativeSpreadRed | V::ColorFilterRed | V::SecondaryColorRed => Some(0),
        V::RelativeSpreadGreen | V::ColorFilterGreen | V::SecondaryColorGreen => Some(1),
        V::RelativeSpreadBlue | V::ColorFilterBlue | V::SecondaryColorBlue => Some(2),
        _ => None,
    }
}

fn glow_color_slot(g: &mut Glow, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    let i = glow_color(value)?;
    let (color, range) = match value {
        V::RelativeSpreadRed | V::RelativeSpreadGreen | V::RelativeSpreadBlue => {
            (&mut g.relative_spread, Glow::RELATIVES)
        }
        V::ColorFilterRed | V::ColorFilterGreen | V::ColorFilterBlue => {
            (&mut g.color_filter, Glow::COLORS)
        }
        _ => (&mut g.secondary_color, Glow::COLORS),
    };
    Some((&mut color.get_or_insert(Glow::WHITE)[i], range))
}

fn glow_slot(g: &mut Glow, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    if glow_color(value).is_some() {
        return glow_color_slot(g, value);
    }
    Some(match value {
        V::Threshold => (g.threshold.get_or_insert(Glow::THRESHOLD), Glow::UNIT),
        V::AlphaThreshold => (
            g.alpha_threshold.get_or_insert(Glow::ALPHA_THRESHOLD),
            Glow::UNIT,
        ),
        V::Spread => (g.spread.get_or_insert(Glow::SPREAD), Glow::MOST_SPREADS),
        V::HvRatio => (g.hv_ratio.get_or_insert(0.0), Glow::RATIOS),
        V::Gain => (g.gain.get_or_insert(Glow::GAIN), Glow::GAINS),
        V::Gamma => (g.gamma.get_or_insert(1.0), Glow::GAMMAS),
        V::Saturation => (g.saturation.get_or_insert(1.0), Glow::SATURATIONS),
        V::SecondaryGain => (
            g.secondary_gain.get_or_insert(Glow::SECONDARY_GAIN),
            Glow::GAINS,
        ),
        V::SecondarySpread => (
            g.secondary_spread.get_or_insert(Glow::SECONDARY_SPREAD),
            Glow::SPREADS,
        ),
        V::AtmosphereStrength => (
            g.atmosphere_strength.get_or_insert(Glow::STRENGTH),
            Glow::STRENGTHS,
        ),
        V::AtmosphereDetail => (g.atmosphere_detail.get_or_insert(Glow::DETAIL), Glow::UNIT),
        V::AtmosphereScale => (g.atmosphere_scale.get_or_insert(Glow::SCALE), Glow::SCALES),
        V::AtmosphereRatio => (g.atmosphere_ratio.get_or_insert(0.0), Glow::NOISE_RATIOS),
        V::AtmosphereEvolution => (g.atmosphere_evolution.get_or_insert(0.0), Glow::EVOLUTIONS),
        V::AtmosphereSeethe => (
            g.atmosphere_seethe.get_or_insert(Glow::SEETHE),
            Glow::SEETHES,
        ),
        V::Opacity => (g.opacity.get_or_insert(1.0), Glow::UNIT),
        V::Recovery => (g.recovery.get_or_insert(0.0), Glow::RECOVERIES),
        _ => return None,
    })
}

fn grain_slot(g: &mut FilmGrain, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    Some(match value {
        V::Opacity => (g.opacity.get_or_insert(FilmGrain::OPACITY), FilmGrain::UNIT),
        V::Texture => (g.texture.get_or_insert(FilmGrain::TEXTURE), FilmGrain::UNIT),
        V::GrainSize => (g.grain_size.get_or_insert(FilmGrain::SIZE), FilmGrain::UNIT),
        V::GrainAspect => (g.grain_aspect.get_or_insert(1.0), FilmGrain::ASPECTS),
        V::GrainStrength => (
            g.grain_strength.get_or_insert(FilmGrain::STRENGTH),
            FilmGrain::UNIT,
        ),
        V::Offset => (g.offset.get_or_insert(FilmGrain::OFFSET), FilmGrain::UNIT),
        V::Symmetry => (
            g.symmetry.get_or_insert(FilmGrain::SYMMETRY),
            FilmGrain::UNIT,
        ),
        V::Softness => (
            g.softness.get_or_insert(FilmGrain::SOFTNESS),
            FilmGrain::UNIT,
        ),
        V::Saturation => (g.saturation.get_or_insert(0.0), FilmGrain::UNIT),
        V::DetailLoss => (g.detail_loss.get_or_insert(0.0), FilmGrain::DETAILS),
        V::ChannelGainRed => (
            &mut g.channel_gains.get_or_insert(FilmGrain::WHITE)[0],
            FilmGrain::GAINS,
        ),
        V::ChannelGainGreen => (
            &mut g.channel_gains.get_or_insert(FilmGrain::WHITE)[1],
            FilmGrain::GAINS,
        ),
        V::ChannelGainBlue => (
            &mut g.channel_gains.get_or_insert(FilmGrain::WHITE)[2],
            FilmGrain::GAINS,
        ),
        V::Shadows => (g.shadows.get_or_insert(FilmGrain::TONE), FilmGrain::UNIT),
        V::Midtones => (g.midtones.get_or_insert(FilmGrain::TONE), FilmGrain::UNIT),
        V::Highlights => (g.highlights.get_or_insert(FilmGrain::TONE), FilmGrain::UNIT),
        _ => return None,
    })
}

fn vignette_slot(v: &mut Vignette, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    Some(match value {
        V::Size => (v.size.get_or_insert(Vignette::SIZE), Vignette::SIZES),
        V::Rotation => (v.rotation.get_or_insert(0.0), Vignette::TURNS),
        V::Anamorphism => (
            v.anamorphism.get_or_insert(Vignette::STRETCH),
            Vignette::STRETCHES,
        ),
        V::Softness => (
            v.softness.get_or_insert(Vignette::SOFTNESS),
            Vignette::SHARES,
        ),
        V::Transparency => (v.transparency.get_or_insert(0.0), Vignette::SHARES),
        V::ColorRed => (&mut v.color.get_or_insert(Vignette::BLACK)[0], FINITE),
        V::ColorGreen => (&mut v.color.get_or_insert(Vignette::BLACK)[1], FINITE),
        V::ColorBlue => (&mut v.color.get_or_insert(Vignette::BLACK)[2], FINITE),
        _ => return None,
    })
}

fn sharpen_slot(s: &mut Sharpen, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    Some(match value {
        V::SharpenAmount => (
            s.sharpen_amount.get_or_insert(Sharpen::AMOUNT),
            Sharpen::GAINS,
        ),
        V::FineDetailSize => (
            s.fine_detail_size.get_or_insert(Sharpen::SIZE),
            Sharpen::SIZES,
        ),
        V::FineDetails => (s.fine_details.get_or_insert(Sharpen::GAIN), Sharpen::GAINS),
        V::MediumDetails => (
            s.medium_details.get_or_insert(Sharpen::GAIN),
            Sharpen::GAINS,
        ),
        V::LargeDetails => (s.large_details.get_or_insert(Sharpen::GAIN), Sharpen::GAINS),
        V::SharpenChroma => (
            s.sharpen_chroma.get_or_insert(Sharpen::GAIN),
            Sharpen::GAINS,
        ),
        _ => return None,
    })
}

fn switch(kind: &mut EffectKind, value: EffectValue) -> Option<&mut bool> {
    match (kind, value) {
        (EffectKind::FilmGrain(g), EffectValue::Freeze) => Some(&mut g.freeze),
        _ => None,
    }
}

fn switch_read(on: bool) -> ([f64; 2], Range) {
    ([if on { 1.0 } else { 0.0 }, 0.0], SWITCH)
}

fn slot(kind: &mut EffectKind, value: EffectValue) -> Slot<'_> {
    match kind {
        EffectKind::GaussianBlur(b) => gaussian_slot(b, value),
        EffectKind::MosaicBlur(m) => mosaic_slot(m, value),
        EffectKind::Glow(g) => glow_slot(g, value),
        EffectKind::FilmGrain(g) => grain_slot(g, value),
        EffectKind::Vignette(v) => vignette_slot(v, value),
        EffectKind::Sharpen(s) => sharpen_slot(s, value),
        EffectKind::ColorSpaceTransform(t) => transform_slot(t, value),
        EffectKind::Keyer(k) => keyer_slot(k, value),
    }
}

fn keyer_slot(k: &mut Keyer, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    let (held, usual, range) = match value {
        V::KeyWidth => (&mut k.key_width, Keyer::WIDTH, Keyer::SHARES),
        V::Softness => (&mut k.softness, Keyer::SOFTNESS, Keyer::SHARES),
        V::Despill => (&mut k.despill, Keyer::DESPILL, Keyer::SHARES),
        V::BlurRadius => (&mut k.blur_radius, 0.0, Keyer::BLURS),
        V::CleanBlack => (&mut k.clean_black, 0.0, Keyer::PERCENTS),
        V::CleanWhite => (&mut k.clean_white, 0.0, Keyer::PERCENTS),
        V::BlackClip => (&mut k.black_clip, 0.0, Keyer::PERCENTS),
        V::WhiteClip => (&mut k.white_clip, Keyer::WHITE_CLIP, Keyer::PERCENTS),
        V::InOutRatio => (&mut k.in_out_ratio, 0.0, Keyer::RATIOS),
        V::MorphRadius => (&mut k.morph_radius, 0.0, Keyer::PERCENTS),
        _ => return None,
    };
    Some((held.get_or_insert(usual), range))
}

fn transform_slot(t: &mut ColorSpaceTransform, value: EffectValue) -> Slot<'_> {
    match value {
        EffectValue::MaxInput => Some((
            t.max_input.get_or_insert(ColorSpaceTransform::MAX_INPUT),
            ColorSpaceTransform::MAX_INPUTS,
        )),
        EffectValue::MaxOutput => Some((
            t.max_output.get_or_insert(ColorSpaceTransform::MAX_OUTPUT),
            ColorSpaceTransform::MAX_OUTPUTS,
        )),
        EffectValue::Adaptation => Some((
            t.adaptation.get_or_insert(ColorSpaceTransform::ADAPTATION),
            ColorSpaceTransform::ADAPTATIONS,
        )),
        EffectValue::SatRolloffStart => Some((
            t.sat_rolloff_start
                .get_or_insert(ColorSpaceTransform::SAT_ROLLOFF_START),
            ColorSpaceTransform::SAT_ROLLOFF_STARTS,
        )),
        EffectValue::SatRolloffLimit => Some((
            t.sat_rolloff_limit
                .get_or_insert(ColorSpaceTransform::SAT_ROLLOFF_LIMIT),
            ColorSpaceTransform::SAT_ROLLOFF_LIMITS,
        )),
        EffectValue::SaturationKnee => Some((
            t.saturation_knee
                .get_or_insert(ColorSpaceTransform::SATURATION_KNEE),
            ColorSpaceTransform::SATURATION_KNEES,
        )),
        EffectValue::SaturationMax => Some((
            t.saturation_max
                .get_or_insert(ColorSpaceTransform::SATURATION_MAX),
            ColorSpaceTransform::SATURATION_MAXES,
        )),
        _ => None,
    }
}

fn point_slot(kind: &mut EffectKind, value: EffectValue) -> Point<'_> {
    match (kind, value) {
        (EffectKind::MosaicBlur(m), EffectValue::Position) => Some((
            m.position.get_or_insert(MosaicBlur::MIDDLE),
            MosaicBlur::PLACES,
        )),
        (EffectKind::Vignette(v), EffectValue::Center) => {
            Some((v.center.get_or_insert(Vignette::MIDDLE), Vignette::PLACES))
        }
        _ => None,
    }
}

impl EffectValue {
    pub const ALL: [EffectValue; 255] = [
        EffectValue::Blend,
        EffectValue::Strength,
        EffectValue::VerticalStrength,
        EffectValue::HorizontalRed,
        EffectValue::HorizontalGreen,
        EffectValue::HorizontalBlue,
        EffectValue::HorizontalAlpha,
        EffectValue::VerticalRed,
        EffectValue::VerticalGreen,
        EffectValue::VerticalBlue,
        EffectValue::VerticalAlpha,
        EffectValue::PixelFrequency,
        EffectValue::SmoothStrength,
        EffectValue::Aliasing,
        EffectValue::XOffset,
        EffectValue::YOffset,
        EffectValue::Aspect,
        EffectValue::Position,
        EffectValue::Threshold,
        EffectValue::AlphaThreshold,
        EffectValue::Spread,
        EffectValue::HvRatio,
        EffectValue::RelativeSpreadRed,
        EffectValue::RelativeSpreadGreen,
        EffectValue::RelativeSpreadBlue,
        EffectValue::Gain,
        EffectValue::Gamma,
        EffectValue::ColorFilterRed,
        EffectValue::ColorFilterGreen,
        EffectValue::ColorFilterBlue,
        EffectValue::SecondaryGain,
        EffectValue::SecondarySpread,
        EffectValue::SecondaryColorRed,
        EffectValue::SecondaryColorGreen,
        EffectValue::SecondaryColorBlue,
        EffectValue::AtmosphereStrength,
        EffectValue::AtmosphereDetail,
        EffectValue::AtmosphereScale,
        EffectValue::AtmosphereRatio,
        EffectValue::AtmosphereEvolution,
        EffectValue::AtmosphereSeethe,
        EffectValue::Recovery,
        EffectValue::Opacity,
        EffectValue::Freeze,
        EffectValue::Texture,
        EffectValue::GrainSize,
        EffectValue::GrainAspect,
        EffectValue::GrainStrength,
        EffectValue::Offset,
        EffectValue::Symmetry,
        EffectValue::Softness,
        EffectValue::Saturation,
        EffectValue::DetailLoss,
        EffectValue::ChannelGainRed,
        EffectValue::ChannelGainGreen,
        EffectValue::ChannelGainBlue,
        EffectValue::Shadows,
        EffectValue::Midtones,
        EffectValue::Highlights,
        EffectValue::Size,
        EffectValue::Rotation,
        EffectValue::Anamorphism,
        EffectValue::Center,
        EffectValue::Transparency,
        EffectValue::ColorRed,
        EffectValue::ColorGreen,
        EffectValue::ColorBlue,
        EffectValue::SharpenAmount,
        EffectValue::FineDetailSize,
        EffectValue::FineDetails,
        EffectValue::MediumDetails,
        EffectValue::LargeDetails,
        EffectValue::SharpenChroma,
        EffectValue::MaxInput,
        EffectValue::MaxOutput,
        EffectValue::Adaptation,
        EffectValue::SatRolloffStart,
        EffectValue::SatRolloffLimit,
        EffectValue::SaturationKnee,
        EffectValue::SaturationMax,
        EffectValue::KeyWidth,
        EffectValue::Despill,
        EffectValue::BlurRadius,
        EffectValue::CleanBlack,
        EffectValue::CleanWhite,
        EffectValue::BlackClip,
        EffectValue::WhiteClip,
        EffectValue::InOutRatio,
        EffectValue::MorphRadius,
        EffectValue::YSize,
        EffectValue::Level,
        EffectValue::SoftEdge,
        EffectValue::BorderWidth,
        EffectValue::Width,
        EffectValue::Height,
        EffectValue::Angle,
        EffectValue::CornerRadius,
        EffectValue::ZRotation,
        EffectValue::XRotation,
        EffectValue::YRotation,
        EffectValue::SubtractiveAdditive,
        EffectValue::AlphaGain,
        EffectValue::BurnIn,
        EffectValue::ForegroundZOffset,
        EffectValue::BackgroundSubtractiveAdditive,
        EffectValue::ReferenceWidth,
        EffectValue::ReferenceHeight,
        EffectValue::Tracking,
        EffectValue::LineSpacing,
        EffectValue::LayoutSize,
        EffectValue::PositionOnPath,
        EffectValue::CharacterPivot,
        EffectValue::CharacterAngle,
        EffectValue::CharacterShearX,
        EffectValue::CharacterShearY,
        EffectValue::CharacterSizeX,
        EffectValue::CharacterSizeY,
        EffectValue::WordSpacing,
        EffectValue::WordPivot,
        EffectValue::WordAngle,
        EffectValue::WordShearX,
        EffectValue::WordShearY,
        EffectValue::WordSizeX,
        EffectValue::WordSizeY,
        EffectValue::LinePivot,
        EffectValue::LineAngle,
        EffectValue::LineShearX,
        EffectValue::LineShearY,
        EffectValue::LineSizeX,
        EffectValue::LineSizeY,
        EffectValue::CenterZ,
        EffectValue::Perspective,
        EffectValue::CharacterPivotZ,
        EffectValue::CharacterXRotation,
        EffectValue::CharacterYRotation,
        EffectValue::WordPivotZ,
        EffectValue::WordXRotation,
        EffectValue::WordYRotation,
        EffectValue::LinePivotZ,
        EffectValue::LineXRotation,
        EffectValue::LineYRotation,
        EffectValue::VerticalAnchor,
        EffectValue::HorizontalAnchor,
        EffectValue::VerticalJustify,
        EffectValue::HorizontalJustify,
        EffectValue::Thickness,
        EffectValue::ExtendHorizontal,
        EffectValue::ExtendVertical,
        EffectValue::Round,
        EffectValue::SoftnessX,
        EffectValue::SoftnessY,
        EffectValue::SoftnessGlow,
        EffectValue::SoftnessBlend,
        EffectValue::ShadingOffset,
        EffectValue::ShadingOffsetZ,
        EffectValue::ShadingPivot,
        EffectValue::ShadingPivotZ,
        EffectValue::ShadingAngle,
        EffectValue::ShadingXRotation,
        EffectValue::ShadingYRotation,
        EffectValue::ShadingShearX,
        EffectValue::ShadingShearY,
        EffectValue::ShadingSizeX,
        EffectValue::ShadingSizeY,
        EffectValue::MappingAngle,
        EffectValue::MappingSize,
        EffectValue::MappingAspect,
        EffectValue::Priority,
        EffectValue::TopLeftRed,
        EffectValue::TopLeftGreen,
        EffectValue::TopLeftBlue,
        EffectValue::TopLeftAlpha,
        EffectValue::TopRightRed,
        EffectValue::TopRightGreen,
        EffectValue::TopRightBlue,
        EffectValue::TopRightAlpha,
        EffectValue::BottomLeftRed,
        EffectValue::BottomLeftGreen,
        EffectValue::BottomLeftBlue,
        EffectValue::BottomLeftAlpha,
        EffectValue::BottomRightRed,
        EffectValue::BottomRightGreen,
        EffectValue::BottomRightBlue,
        EffectValue::BottomRightAlpha,
        EffectValue::Start,
        EffectValue::End,
        EffectValue::Detail,
        EffectValue::Brightness,
        EffectValue::Contrast,
        EffectValue::Scale,
        EffectValue::YScale,
        EffectValue::Seethe,
        EffectValue::SeetheRate,
        EffectValue::Color1Red,
        EffectValue::Color1Green,
        EffectValue::Color1Blue,
        EffectValue::Color1Alpha,
        EffectValue::Color2Red,
        EffectValue::Color2Green,
        EffectValue::Color2Blue,
        EffectValue::Color2Alpha,
        EffectValue::Phase,
        EffectValue::RedPhase,
        EffectValue::GreenPhase,
        EffectValue::BluePhase,
        EffectValue::AlphaPhase,
        EffectValue::Circle1Center,
        EffectValue::Circle1Scale,
        EffectValue::Circle2Center,
        EffectValue::Circle2Scale,
        EffectValue::Circle3Center,
        EffectValue::Circle3Scale,
        EffectValue::Circle4Center,
        EffectValue::Circle4Scale,
        EffectValue::XPosition,
        EffectValue::YPosition,
        EffectValue::Zoom,
        EffectValue::EscapeLimit,
        EffectValue::Iterations,
        EffectValue::GradientCurve,
        EffectValue::RedRepetitions,
        EffectValue::GreenRepetitions,
        EffectValue::BlueRepetitions,
        EffectValue::AlphaRepetitions,
        EffectValue::Latitude,
        EffectValue::Longitude,
        EffectValue::Time,
        EffectValue::Turbidity,
        EffectValue::Exposure,
        EffectValue::HorizonBrightness,
        EffectValue::HorizonLuminance,
        EffectValue::CircumsolarIntensity,
        EffectValue::CircumsolarWidth,
        EffectValue::BackscatteredLight,
        EffectValue::ShadowOffset,
        EffectValue::ShadowBlur,
        EffectValue::ShadowOpacity,
        EffectValue::BackgroundOutlineWidth,
        EffectValue::BackgroundWidth,
        EffectValue::BackgroundHeight,
        EffectValue::BackgroundCornerRadius,
        EffectValue::BackgroundCenter,
        EffectValue::BackgroundOpacity,
        EffectValue::TextSize,
        EffectValue::TextTracking,
        EffectValue::TextLineSpacing,
        EffectValue::TextOutlineSize,
        EffectValue::SearchWidth,
        EffectValue::SearchHeight,
        EffectValue::Low,
        EffectValue::High,
        EffectValue::Gradient,
        EffectValue::Randomness,
        EffectValue::CharacterOffset,
        EffectValue::CharacterOffsetZ,
    ];

    pub fn name(self) -> String {
        match self {
            Self::Blend => "blend".into(),
            Self::Strength => "strength".into(),
            Self::VerticalStrength => "vertical_strength".into(),
            Self::HorizontalRed => "horizontal_red".into(),
            Self::HorizontalGreen => "horizontal_green".into(),
            Self::HorizontalBlue => "horizontal_blue".into(),
            Self::HorizontalAlpha => "horizontal_alpha".into(),
            Self::VerticalRed => "vertical_red".into(),
            Self::VerticalGreen => "vertical_green".into(),
            Self::VerticalBlue => "vertical_blue".into(),
            Self::VerticalAlpha => "vertical_alpha".into(),
            Self::PixelFrequency => "pixel_frequency".into(),
            Self::SmoothStrength => "smooth_strength".into(),
            Self::Aliasing => "aliasing".into(),
            Self::XOffset => "x_offset".into(),
            Self::YOffset => "y_offset".into(),
            Self::Aspect => "aspect".into(),
            Self::Position => "position".into(),
            Self::Threshold => "threshold".into(),
            Self::AlphaThreshold => "alpha_threshold".into(),
            Self::Spread => "spread".into(),
            Self::HvRatio => "hv_ratio".into(),
            Self::RelativeSpreadRed => "relative_spread_red".into(),
            Self::RelativeSpreadGreen => "relative_spread_green".into(),
            Self::RelativeSpreadBlue => "relative_spread_blue".into(),
            Self::Gain => "gain".into(),
            Self::Gamma => "gamma".into(),
            Self::ColorFilterRed => "color_filter_red".into(),
            Self::ColorFilterGreen => "color_filter_green".into(),
            Self::ColorFilterBlue => "color_filter_blue".into(),
            Self::SecondaryGain => "secondary_gain".into(),
            Self::SecondarySpread => "secondary_spread".into(),
            Self::SecondaryColorRed => "secondary_color_red".into(),
            Self::SecondaryColorGreen => "secondary_color_green".into(),
            Self::SecondaryColorBlue => "secondary_color_blue".into(),
            Self::AtmosphereStrength => "atmosphere_strength".into(),
            Self::AtmosphereDetail => "atmosphere_detail".into(),
            Self::AtmosphereScale => "atmosphere_scale".into(),
            Self::AtmosphereRatio => "atmosphere_ratio".into(),
            Self::AtmosphereEvolution => "atmosphere_evolution".into(),
            Self::AtmosphereSeethe => "atmosphere_seethe".into(),
            Self::Recovery => "recovery".into(),
            Self::Opacity => "opacity".into(),
            Self::Freeze => "freeze".into(),
            Self::Texture => "texture".into(),
            Self::GrainSize => "grain_size".into(),
            Self::GrainAspect => "grain_aspect".into(),
            Self::GrainStrength => "grain_strength".into(),
            Self::Offset => "offset".into(),
            Self::Symmetry => "symmetry".into(),
            Self::Softness => "softness".into(),
            Self::Saturation => "saturation".into(),
            Self::DetailLoss => "detail_loss".into(),
            Self::ChannelGainRed => "channel_gain_red".into(),
            Self::ChannelGainGreen => "channel_gain_green".into(),
            Self::ChannelGainBlue => "channel_gain_blue".into(),
            Self::Shadows => "shadows".into(),
            Self::Midtones => "midtones".into(),
            Self::Highlights => "highlights".into(),
            Self::Size => "size".into(),
            Self::Rotation => "rotation".into(),
            Self::Anamorphism => "anamorphism".into(),
            Self::Center => "center".into(),
            Self::Transparency => "transparency".into(),
            Self::ColorRed => "color_red".into(),
            Self::ColorGreen => "color_green".into(),
            Self::ColorBlue => "color_blue".into(),
            Self::SharpenAmount => "sharpen_amount".into(),
            Self::FineDetailSize => "fine_detail_size".into(),
            Self::FineDetails => "fine_details".into(),
            Self::MediumDetails => "medium_details".into(),
            Self::LargeDetails => "large_details".into(),
            Self::SharpenChroma => "sharpen_chroma".into(),
            Self::MaxInput => "max_input".into(),
            Self::MaxOutput => "max_output".into(),
            Self::Adaptation => "adaptation".into(),
            Self::SatRolloffStart => "sat_rolloff_start".into(),
            Self::SatRolloffLimit => "sat_rolloff_limit".into(),
            Self::SaturationKnee => "saturation_knee".into(),
            Self::SaturationMax => "saturation_max".into(),
            Self::KeyWidth => "key_width".into(),
            Self::Despill => "despill".into(),
            Self::BlurRadius => "blur_radius".into(),
            Self::CleanBlack => "clean_black".into(),
            Self::CleanWhite => "clean_white".into(),
            Self::BlackClip => "black_clip".into(),
            Self::WhiteClip => "white_clip".into(),
            Self::InOutRatio => "in_out_ratio".into(),
            Self::MorphRadius => "morph_radius".into(),
            Self::YSize => "y_size".into(),
            Self::Level => "level".into(),
            Self::SoftEdge => "soft_edge".into(),
            Self::BorderWidth => "border_width".into(),
            Self::Width => "width".into(),
            Self::Height => "height".into(),
            Self::Angle => "angle".into(),
            Self::CornerRadius => "corner_radius".into(),
            Self::ZRotation => "z_rotation".into(),
            Self::XRotation => "x_rotation".into(),
            Self::YRotation => "y_rotation".into(),
            Self::SubtractiveAdditive => "subtractive_additive".into(),
            Self::AlphaGain => "alpha_gain".into(),
            Self::BurnIn => "burn_in".into(),
            Self::ForegroundZOffset => "foreground_z_offset".into(),
            Self::BackgroundSubtractiveAdditive => "background_subtractive_additive".into(),
            Self::ReferenceWidth => "reference_width".into(),
            Self::ReferenceHeight => "reference_height".into(),
            Self::Tracking => "tracking".into(),
            Self::LineSpacing => "line_spacing".into(),
            Self::LayoutSize => "layout_size".into(),
            Self::PositionOnPath => "position_on_path".into(),
            Self::CharacterPivot => "character_pivot".into(),
            Self::CharacterAngle => "character_angle".into(),
            Self::CharacterShearX => "character_shear_x".into(),
            Self::CharacterShearY => "character_shear_y".into(),
            Self::CharacterSizeX => "character_size_x".into(),
            Self::CharacterSizeY => "character_size_y".into(),
            Self::WordSpacing => "word_spacing".into(),
            Self::WordPivot => "word_pivot".into(),
            Self::WordAngle => "word_angle".into(),
            Self::WordShearX => "word_shear_x".into(),
            Self::WordShearY => "word_shear_y".into(),
            Self::WordSizeX => "word_size_x".into(),
            Self::WordSizeY => "word_size_y".into(),
            Self::LinePivot => "line_pivot".into(),
            Self::LineAngle => "line_angle".into(),
            Self::LineShearX => "line_shear_x".into(),
            Self::LineShearY => "line_shear_y".into(),
            Self::LineSizeX => "line_size_x".into(),
            Self::LineSizeY => "line_size_y".into(),
            Self::CenterZ => "center_z".into(),
            Self::Perspective => "perspective".into(),
            Self::CharacterPivotZ => "character_pivot_z".into(),
            Self::CharacterXRotation => "character_x_rotation".into(),
            Self::CharacterYRotation => "character_y_rotation".into(),
            Self::WordPivotZ => "word_pivot_z".into(),
            Self::WordXRotation => "word_x_rotation".into(),
            Self::WordYRotation => "word_y_rotation".into(),
            Self::LinePivotZ => "line_pivot_z".into(),
            Self::LineXRotation => "line_x_rotation".into(),
            Self::LineYRotation => "line_y_rotation".into(),
            Self::VerticalAnchor => "vertical_anchor".into(),
            Self::HorizontalAnchor => "horizontal_anchor".into(),
            Self::VerticalJustify => "vertical_justify".into(),
            Self::HorizontalJustify => "horizontal_justify".into(),
            Self::Thickness => "thickness".into(),
            Self::ExtendHorizontal => "extend_horizontal".into(),
            Self::ExtendVertical => "extend_vertical".into(),
            Self::Round => "round".into(),
            Self::SoftnessX => "softness_x".into(),
            Self::SoftnessY => "softness_y".into(),
            Self::SoftnessGlow => "softness_glow".into(),
            Self::SoftnessBlend => "softness_blend".into(),
            Self::ShadingOffset => "shading_offset".into(),
            Self::ShadingOffsetZ => "shading_offset_z".into(),
            Self::ShadingPivot => "shading_pivot".into(),
            Self::ShadingPivotZ => "shading_pivot_z".into(),
            Self::ShadingAngle => "shading_angle".into(),
            Self::ShadingXRotation => "shading_x_rotation".into(),
            Self::ShadingYRotation => "shading_y_rotation".into(),
            Self::ShadingShearX => "shading_shear_x".into(),
            Self::ShadingShearY => "shading_shear_y".into(),
            Self::ShadingSizeX => "shading_size_x".into(),
            Self::ShadingSizeY => "shading_size_y".into(),
            Self::MappingAngle => "mapping_angle".into(),
            Self::MappingSize => "mapping_size".into(),
            Self::MappingAspect => "mapping_aspect".into(),
            Self::Priority => "priority".into(),
            Self::TopLeftRed => "top_left_red".into(),
            Self::TopLeftGreen => "top_left_green".into(),
            Self::TopLeftBlue => "top_left_blue".into(),
            Self::TopLeftAlpha => "top_left_alpha".into(),
            Self::TopRightRed => "top_right_red".into(),
            Self::TopRightGreen => "top_right_green".into(),
            Self::TopRightBlue => "top_right_blue".into(),
            Self::TopRightAlpha => "top_right_alpha".into(),
            Self::BottomLeftRed => "bottom_left_red".into(),
            Self::BottomLeftGreen => "bottom_left_green".into(),
            Self::BottomLeftBlue => "bottom_left_blue".into(),
            Self::BottomLeftAlpha => "bottom_left_alpha".into(),
            Self::BottomRightRed => "bottom_right_red".into(),
            Self::BottomRightGreen => "bottom_right_green".into(),
            Self::BottomRightBlue => "bottom_right_blue".into(),
            Self::BottomRightAlpha => "bottom_right_alpha".into(),
            Self::Start => "start".into(),
            Self::End => "end".into(),
            Self::Detail => "detail".into(),
            Self::Brightness => "brightness".into(),
            Self::Contrast => "contrast".into(),
            Self::Scale => "scale".into(),
            Self::YScale => "y_scale".into(),
            Self::Seethe => "seethe".into(),
            Self::SeetheRate => "seethe_rate".into(),
            Self::Color1Red => "color1_red".into(),
            Self::Color1Green => "color1_green".into(),
            Self::Color1Blue => "color1_blue".into(),
            Self::Color1Alpha => "color1_alpha".into(),
            Self::Color2Red => "color2_red".into(),
            Self::Color2Green => "color2_green".into(),
            Self::Color2Blue => "color2_blue".into(),
            Self::Color2Alpha => "color2_alpha".into(),
            Self::Phase => "phase".into(),
            Self::RedPhase => "red_phase".into(),
            Self::GreenPhase => "green_phase".into(),
            Self::BluePhase => "blue_phase".into(),
            Self::AlphaPhase => "alpha_phase".into(),
            Self::Circle1Center => "circle1_center".into(),
            Self::Circle1Scale => "circle1_scale".into(),
            Self::Circle2Center => "circle2_center".into(),
            Self::Circle2Scale => "circle2_scale".into(),
            Self::Circle3Center => "circle3_center".into(),
            Self::Circle3Scale => "circle3_scale".into(),
            Self::Circle4Center => "circle4_center".into(),
            Self::Circle4Scale => "circle4_scale".into(),
            Self::XPosition => "x_position".into(),
            Self::YPosition => "y_position".into(),
            Self::Zoom => "zoom".into(),
            Self::EscapeLimit => "escape_limit".into(),
            Self::Iterations => "iterations".into(),
            Self::GradientCurve => "gradient_curve".into(),
            Self::RedRepetitions => "red_repetitions".into(),
            Self::GreenRepetitions => "green_repetitions".into(),
            Self::BlueRepetitions => "blue_repetitions".into(),
            Self::AlphaRepetitions => "alpha_repetitions".into(),
            Self::Latitude => "latitude".into(),
            Self::Longitude => "longitude".into(),
            Self::Time => "time".into(),
            Self::Turbidity => "turbidity".into(),
            Self::Exposure => "exposure".into(),
            Self::HorizonBrightness => "horizon_brightness".into(),
            Self::HorizonLuminance => "horizon_luminance".into(),
            Self::CircumsolarIntensity => "circumsolar_intensity".into(),
            Self::CircumsolarWidth => "circumsolar_width".into(),
            Self::BackscatteredLight => "backscattered_light".into(),
            Self::ShadowOffset => "shadow_offset".into(),
            Self::ShadowBlur => "shadow_blur".into(),
            Self::ShadowOpacity => "shadow_opacity".into(),
            Self::BackgroundOutlineWidth => "background_outline_width".into(),
            Self::BackgroundWidth => "background_width".into(),
            Self::BackgroundHeight => "background_height".into(),
            Self::BackgroundCornerRadius => "background_corner_radius".into(),
            Self::BackgroundCenter => "background_center".into(),
            Self::BackgroundOpacity => "background_opacity".into(),
            Self::TextSize => "text_size".into(),
            Self::TextTracking => "text_tracking".into(),
            Self::TextLineSpacing => "text_line_spacing".into(),
            Self::TextOutlineSize => "text_outline_size".into(),
            Self::SearchWidth => "search_width".into(),
            Self::SearchHeight => "search_height".into(),
            Self::Low => "low".into(),
            Self::High => "high".into(),
            Self::Gradient => "gradient".into(),
            Self::Randomness => "randomness".into(),
            Self::CharacterOffset => "character_offset".into(),
            Self::CharacterOffsetZ => "character_offset_z".into(),
        }
    }

    pub fn switch(self) -> bool {
        self == EffectValue::Freeze
    }

    pub fn pair(self) -> bool {
        matches!(
            self,
            EffectValue::Position
                | EffectValue::Center
                | EffectValue::ShadingOffset
                | EffectValue::ShadingPivot
                | EffectValue::Start
                | EffectValue::End
                | EffectValue::ShadowOffset
                | EffectValue::BackgroundCenter
                | EffectValue::Circle1Center
                | EffectValue::Circle2Center
                | EffectValue::Circle3Center
                | EffectValue::Circle4Center
                | EffectValue::CharacterPivot
                | EffectValue::CharacterOffset
                | EffectValue::WordPivot
                | EffectValue::LinePivot
        )
    }
}

impl EffectKeys {
    pub(crate) fn channel(&mut self) -> (&mut Vec<Keyframe>, Option<&mut Vec<f64>>) {
        let pair = self.value.pair();
        (&mut self.keys, pair.then_some(&mut self.y))
    }
}

fn keys_previewed<K: Keyed>(stored: &K, baseline: &K, edited: &K, frame: i64) -> K {
    let mut out = edited.clone();
    for k in stored.key_list() {
        let to = edited.point(k.value);
        out.write_point(k.value, stored.point(k.value));
        if to != baseline.point(k.value) {
            out.put_point(k.value, frame, to);
        }
    }
    out
}

pub trait Keyed: Clone {
    fn key_list(&self) -> &[EffectKeys];

    fn key_list_mut(&mut self) -> &mut Vec<EffectKeys>;

    fn read_point(&self, value: EffectValue) -> Option<([f64; 2], Range)>;

    fn write(&mut self, value: EffectValue, to: f64);

    fn write_point(&mut self, value: EffectValue, to: [f64; 2]);

    fn values(&self) -> Vec<EffectValue> {
        EffectValue::ALL
            .into_iter()
            .filter(|v| self.read_point(*v).is_some())
            .collect()
    }

    fn read(&self, value: EffectValue) -> Option<(f64, Range)> {
        self.read_point(value).map(|([x, _], range)| (x, range))
    }

    fn takes(&self, value: EffectValue) -> bool {
        self.range_of(value).is_some()
    }

    fn range_of(&self, value: EffectValue) -> Option<(f64, f64)> {
        self.read(value).map(|(_, range)| range)
    }

    fn has_keys(&self) -> bool {
        self.key_list().iter().any(|k| !k.keys.is_empty())
    }

    fn keys_of(&self, value: EffectValue) -> &[Keyframe] {
        self.key_list()
            .iter()
            .find(|k| k.value == value)
            .map_or(&[], |k| k.keys.as_slice())
    }

    fn y_of(&self, value: EffectValue) -> &[f64] {
        self.key_list()
            .iter()
            .find(|k| k.value == value)
            .map_or(&[], |k| k.y.as_slice())
    }

    fn channel_mut(
        &mut self,
        value: EffectValue,
    ) -> Option<(&mut Vec<Keyframe>, Option<&mut Vec<f64>>)> {
        if !self.takes(value) {
            return None;
        }
        let keys = self.key_list_mut();
        let i = match keys.binary_search_by_key(&value, |k| k.value) {
            Ok(i) => i,
            Err(i) => {
                keys.insert(
                    i,
                    EffectKeys {
                        value,
                        keys: Vec::new(),
                        y: Vec::new(),
                    },
                );
                i
            }
        };
        Some(keys[i].channel())
    }

    fn keys_mut(&mut self, value: EffectValue) -> Option<&mut Vec<Keyframe>> {
        if value.pair() {
            return None;
        }
        self.channel_mut(value).map(|(keys, _)| keys)
    }

    fn plain(&self, value: EffectValue) -> f64 {
        self.read(value).map_or(0.0, |(n, _)| n)
    }

    fn point(&self, value: EffectValue) -> [f64; 2] {
        self.read_point(value).map_or([0.0; 2], |(p, _)| p)
    }

    fn value_at(&self, value: EffectValue, frame: f64) -> f64 {
        self.point_at(value, frame)[0]
    }

    fn point_at(&self, value: EffectValue, frame: f64) -> [f64; 2] {
        let (low, high) = self.range_of(value).unwrap_or(FINITE);
        let keys = self.keys_of(value);
        let x = value_at(keys, frame);
        let y = match value.pair() {
            true => {
                let ys = self.y_of(value);
                if ys.len() != keys.len() {
                    return self.point(value);
                }
                value_paired(keys, frame, |i| ys[i])
            }
            false => Some(0.0),
        };
        match (x, y) {
            (Some(x), Some(y)) if value.pair() => [x.clamp(low, high), y.clamp(low, high)],
            (Some(x), _) => [x.clamp(low, high), 0.0],
            _ => self.point(value),
        }
    }

    fn put(&mut self, value: EffectValue, frame: i64, to: f64) {
        if let Some(keys) = self.keys_mut(value) {
            crate::keyframes::put_value(keys, frame, to);
        }
    }

    fn put_point(&mut self, value: EffectValue, frame: i64, to: [f64; 2]) {
        match self.channel_mut(value) {
            Some((keys, Some(y))) => put_pair(keys, y, frame, to),
            Some((keys, None)) => crate::keyframes::put_value(keys, frame, to[0]),
            None => {}
        }
    }

    fn adopted(&self, frame: f64) -> Self {
        let mut e = self.clone();
        for k in self.key_list() {
            e.write_point(k.value, self.point_at(k.value, frame));
        }
        e
    }

    fn sampled(&self, frame: f64) -> Self {
        let mut e = self.adopted(frame);
        e.key_list_mut().clear();
        e
    }

    fn previewed(&self, baseline: &Self, edited: &Self, frame: i64) -> Self {
        keys_previewed(self, baseline, edited, frame)
    }

    fn freeze_key(&self, at: i64) -> Option<i64> {
        (self.keys_of(EffectValue::Freeze).iter().rev())
            .find(|k| k.frame <= at)
            .map(|k| k.frame)
    }

    fn has_key_at(&self, frame: i64) -> bool {
        self.key_list()
            .iter()
            .any(|k| k.keys.iter().any(|key| key.frame == frame))
    }

    fn toggle_keys(&mut self, frame: i64) -> bool {
        if self.has_key_at(frame) {
            let at = HashSet::from([frame]);
            for k in self.key_list_mut().iter_mut() {
                let (keys, y) = k.channel();
                drop_channel(keys, y, &at);
            }
            self.key_list_mut().retain(|k| !k.keys.is_empty());
            return false;
        }
        for value in self.values() {
            let to = self.point_at(value, frame as f64);
            self.put_point(value, frame, to);
        }
        true
    }

    fn toggle_value_key(&mut self, value: EffectValue, frame: i64) -> bool {
        if self.keys_of(value).iter().any(|k| k.frame == frame) {
            if let Some((keys, y)) = self.channel_mut(value) {
                drop_channel(keys, y, &HashSet::from([frame]));
            }
            self.key_list_mut().retain(|k| !k.keys.is_empty());
            return false;
        }
        let to = self.point_at(value, frame as f64);
        self.put_point(value, frame, to);
        true
    }

    fn ease_value_key(&mut self, value: EffectValue, frame: i64, ease: Ease) {
        if let Some((keys, _)) = self.channel_mut(value) {
            ease_mark(keys, frame, ease);
        }
        self.key_list_mut().retain(|k| !k.keys.is_empty());
    }

    fn ease_keys(&mut self, frame: i64, ease: Ease) {
        for k in self.key_list_mut().iter_mut() {
            ease_mark(&mut k.keys, frame, ease);
        }
    }

    fn split_keys(&mut self, frame: i64) {
        for k in self.key_list_mut() {
            let (keys, y) = k.channel();
            split_channel(keys, y, frame);
        }
    }

    fn hold_keys(&mut self, at: i64, until: i64) {
        for k in self.key_list_mut() {
            let (keys, y) = k.channel();
            hold_channel(keys, y, at, until);
        }
    }
}

impl Keyed for Effect {
    fn key_list(&self) -> &[EffectKeys] {
        &self.keys
    }

    fn key_list_mut(&mut self) -> &mut Vec<EffectKeys> {
        &mut self.keys
    }

    fn read_point(&self, value: EffectValue) -> Option<([f64; 2], Range)> {
        if value == EffectValue::Blend {
            return Some(([self.mixed(), 0.0], BLEND));
        }
        kind_read(&self.kind, value)
    }

    fn values(&self) -> Vec<EffectValue> {
        let mut kind = self.kind.clone();
        EffectValue::ALL
            .into_iter()
            .filter(|v| match *v {
                EffectValue::Blend => true,
                v => kind_takes(&mut kind, v),
            })
            .collect()
    }

    fn write(&mut self, value: EffectValue, to: f64) {
        if let Some(on) = switch(&mut self.kind, value) {
            *on = to >= 0.5;
            return;
        }
        let place = match value {
            EffectValue::Blend => Some((self.blend.get_or_insert(to), BLEND)),
            v if v.pair() => point_slot(&mut self.kind, v).map(|(p, range)| (&mut p[0], range)),
            v => slot(&mut self.kind, v),
        };
        if let Some((n, _)) = place {
            *n = to;
        }
    }

    fn write_point(&mut self, value: EffectValue, to: [f64; 2]) {
        match point_slot(&mut self.kind, value) {
            Some((p, _)) => *p = to,
            None => self.write(value, to[0]),
        }
    }
}

fn kind_read(kind: &EffectKind, value: EffectValue) -> Option<([f64; 2], Range)> {
    let mut kind = kind.clone();
    if let Some(on) = switch(&mut kind, value) {
        return Some(switch_read(*on));
    }
    if value.pair() {
        return point_slot(&mut kind, value).map(|(p, range)| (*p, range));
    }
    slot(&mut kind, value).map(|(n, range)| ([*n, 0.0], range))
}

fn kind_takes(kind: &mut EffectKind, value: EffectValue) -> bool {
    match value.pair() {
        true => point_slot(kind, value).is_some(),
        false => switch(kind, value).is_some() || slot(kind, value).is_some(),
    }
}

fn blur_slot(b: &mut Blur, value: EffectValue) -> Slot<'_> {
    match value {
        EffectValue::Size => Some((b.size.get_or_insert(Blur::SIZE), Blur::SIZES)),
        EffectValue::YSize if !b.lock_xy => Some((b.y_size.get_or_insert(Blur::SIZE), Blur::SIZES)),
        _ => None,
    }
}

fn mask_slot(tool: &mut Tool, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    let polygon = matches!(tool, Tool::Polygon(_));
    let boxed = matches!(tool, Tool::Rectangle(_));
    let m = tool.mask_mut()?;
    Some(match value {
        V::Level => (m.level.get_or_insert(Mask::LEVEL), Mask::LEVELS),
        V::SoftEdge => (m.soft_edge.get_or_insert(0.0), Mask::SOFT_EDGES),
        V::BorderWidth => (m.border_width.get_or_insert(0.0), Mask::BORDERS),
        V::Width if !polygon => (m.width.get_or_insert(Mask::SIZE), Mask::SIZES),
        V::Height if !polygon => (m.height.get_or_insert(Mask::SIZE), Mask::SIZES),
        V::Angle if !polygon => (m.angle.get_or_insert(0.0), Mask::TURNS),
        V::CornerRadius if boxed => (m.corner_radius.get_or_insert(0.0), Mask::CORNERS),
        V::Size if polygon => (m.size.get_or_insert(Mask::SCALE), Mask::SIZES),
        V::ZRotation if polygon => (m.z_rotation.get_or_insert(0.0), Mask::TURNS),
        V::XRotation if polygon => (m.x_rotation.get_or_insert(0.0), Mask::TURNS),
        V::YRotation if polygon => (m.y_rotation.get_or_insert(0.0), Mask::TURNS),
        _ => return None,
    })
}

fn merge_slot(m: &mut Merge, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    Some(match value {
        V::Size => (m.size.get_or_insert(Merge::SIZE), Mask::SIZES),
        V::Angle => (m.angle.get_or_insert(0.0), Mask::TURNS),
        V::SubtractiveAdditive => (m.subtractive_additive.get_or_insert(1.0), Merge::SLIDES),
        V::AlphaGain => (m.alpha_gain.get_or_insert(1.0), Merge::SLIDES),
        V::BurnIn => (m.burn_in.get_or_insert(0.0), Merge::SLIDES),
        V::ForegroundZOffset => (m.foreground_z_offset.get_or_insert(0.0), Merge::Z_OFFSETS),
        V::BackgroundSubtractiveAdditive => (
            m.background_subtractive_additive.get_or_insert(1.0),
            Merge::SLIDES,
        ),
        V::ReferenceWidth => (m.reference_width.get_or_insert(1.0), Merge::REFERENCES),
        V::ReferenceHeight => (m.reference_height.get_or_insert(1.0), Merge::REFERENCES),
        _ => return None,
    })
}

fn text_slot(t: &mut TextPlus, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    Some(match value {
        V::Size => (t.size.get_or_insert(TextPlus::SIZE), Mask::SIZES),
        V::Tracking => (t.tracking.get_or_insert(1.0), TextPlus::VALUES),
        V::LineSpacing => (t.line_spacing.get_or_insert(1.0), TextPlus::VALUES),
        V::VerticalAnchor => (t.vertical_anchor.get_or_insert(0.0), TextPlus::VALUES),
        V::HorizontalAnchor => (t.horizontal_anchor.get_or_insert(0.0), TextPlus::VALUES),
        V::VerticalJustify => (t.vertical_justify.get_or_insert(0.0), TextPlus::VALUES),
        V::HorizontalJustify => (t.horizontal_justify.get_or_insert(0.0), TextPlus::VALUES),
        V::Width => (t.width.get_or_insert(TextPlus::BOX), Mask::SIZES),
        V::Height => (t.height.get_or_insert(TextPlus::BOX), Mask::SIZES),
        V::LayoutSize => (t.layout_size.get_or_insert(1.0), TextPlus::VALUES),
        V::PositionOnPath => (
            t.position_on_path.get_or_insert(TextPlus::ALONG),
            TextPlus::VALUES,
        ),
        V::WordSpacing => (t.word_spacing.get_or_insert(1.0), TextPlus::VALUES),
        V::CharacterAngle => (t.character.angle.get_or_insert(0.0), Mask::TURNS),
        V::CharacterShearX => (t.character.shear_x.get_or_insert(0.0), TextPlus::VALUES),
        V::CharacterShearY => (t.character.shear_y.get_or_insert(0.0), TextPlus::VALUES),
        V::CharacterSizeX => (t.character.size_x.get_or_insert(1.0), TextPlus::VALUES),
        V::CharacterSizeY => (t.character.size_y.get_or_insert(1.0), TextPlus::VALUES),
        V::WordAngle => (t.word.angle.get_or_insert(0.0), Mask::TURNS),
        V::WordShearX => (t.word.shear_x.get_or_insert(0.0), TextPlus::VALUES),
        V::WordShearY => (t.word.shear_y.get_or_insert(0.0), TextPlus::VALUES),
        V::WordSizeX => (t.word.size_x.get_or_insert(1.0), TextPlus::VALUES),
        V::WordSizeY => (t.word.size_y.get_or_insert(1.0), TextPlus::VALUES),
        V::LineAngle => (t.line.angle.get_or_insert(0.0), Mask::TURNS),
        V::LineShearX => (t.line.shear_x.get_or_insert(0.0), TextPlus::VALUES),
        V::LineShearY => (t.line.shear_y.get_or_insert(0.0), TextPlus::VALUES),
        V::LineSizeX => (t.line.size_x.get_or_insert(1.0), TextPlus::VALUES),
        V::LineSizeY => (t.line.size_y.get_or_insert(1.0), TextPlus::VALUES),
        V::XRotation => (t.x_rotation.get_or_insert(0.0), Mask::TURNS),
        V::YRotation => (t.y_rotation.get_or_insert(0.0), Mask::TURNS),
        V::CenterZ => (t.center_z.get_or_insert(0.0), TextPlus::VALUES),
        V::Perspective => (t.perspective.get_or_insert(1.0), TextPlus::VALUES),
        V::CharacterPivotZ => (t.character.pivot_z.get_or_insert(0.0), TextPlus::VALUES),
        V::CharacterXRotation => (t.character.x_rotation.get_or_insert(0.0), Mask::TURNS),
        V::CharacterYRotation => (t.character.y_rotation.get_or_insert(0.0), Mask::TURNS),
        V::WordPivotZ => (t.word.pivot_z.get_or_insert(0.0), TextPlus::VALUES),
        V::WordXRotation => (t.word.x_rotation.get_or_insert(0.0), Mask::TURNS),
        V::WordYRotation => (t.word.y_rotation.get_or_insert(0.0), Mask::TURNS),
        V::LinePivotZ => (t.line.pivot_z.get_or_insert(0.0), TextPlus::VALUES),
        V::LineXRotation => (t.line.x_rotation.get_or_insert(0.0), Mask::TURNS),
        V::LineYRotation => (t.line.y_rotation.get_or_insert(0.0), Mask::TURNS),
        V::Angle => (t.angle.get_or_insert(0.0), Mask::TURNS),
        _ => return None,
    })
}

fn shading_slot(s: &mut ShadingElement, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    let (ink, soft, rank) = (s.ink(), s.usual_soft(), s.usual_rank());
    let colors = [V::ColorRed, V::ColorGreen, V::ColorBlue];
    if let Some(i) = colors.iter().position(|c| *c == value) {
        return Some((&mut s.color.get_or_insert(ink)[i], ShadingElement::COLORS));
    }
    Some(match value {
        V::Opacity => (s.opacity.get_or_insert(1.0), ShadingElement::OPACITIES),
        V::Thickness => (
            s.thickness.get_or_insert(ShadingElement::THICKNESS),
            ShadingElement::AMOUNTS,
        ),
        V::ExtendHorizontal => (
            s.extend_horizontal.get_or_insert(0.0),
            ShadingElement::SHIFTS,
        ),
        V::ExtendVertical => (s.extend_vertical.get_or_insert(0.0), ShadingElement::SHIFTS),
        V::Round => (s.round.get_or_insert(0.0), ShadingElement::AMOUNTS),
        V::SoftnessX => (s.softness_x.get_or_insert(soft), ShadingElement::AMOUNTS),
        V::SoftnessY => (s.softness_y.get_or_insert(soft), ShadingElement::AMOUNTS),
        V::SoftnessGlow => (s.softness_glow.get_or_insert(0.0), ShadingElement::PARTS),
        V::SoftnessBlend => (s.softness_blend.get_or_insert(1.0), ShadingElement::PARTS),
        V::Priority => (s.priority.get_or_insert(rank), ShadingElement::SHIFTS),
        V::ShadingOffsetZ => (s.offset_z.get_or_insert(0.0), ShadingElement::SHIFTS),
        V::ShadingPivotZ => (
            s.transform.pivot_z.get_or_insert(0.0),
            ShadingElement::SHIFTS,
        ),
        V::ShadingAngle => (s.transform.angle.get_or_insert(0.0), Mask::TURNS),
        V::ShadingXRotation => (s.transform.x_rotation.get_or_insert(0.0), Mask::TURNS),
        V::ShadingYRotation => (s.transform.y_rotation.get_or_insert(0.0), Mask::TURNS),
        V::ShadingShearX => (
            s.transform.shear_x.get_or_insert(0.0),
            ShadingElement::SHIFTS,
        ),
        V::ShadingShearY => (
            s.transform.shear_y.get_or_insert(0.0),
            ShadingElement::SHIFTS,
        ),
        V::ShadingSizeX => (
            s.transform.size_x.get_or_insert(1.0),
            ShadingElement::SHIFTS,
        ),
        V::ShadingSizeY => (
            s.transform.size_y.get_or_insert(1.0),
            ShadingElement::SHIFTS,
        ),
        V::MappingAngle => (s.mapping_angle.get_or_insert(0.0), Mask::TURNS),
        V::MappingSize => (s.mapping_size.get_or_insert(1.0), ShadingElement::SHIFTS),
        V::MappingAspect => (s.mapping_aspect.get_or_insert(1.0), ShadingElement::SHIFTS),
        _ => return None,
    })
}

fn shown(s: &ShadingElement, value: EffectValue) -> bool {
    use EffectValue as V;
    match value {
        V::Thickness => s.outlined(),
        V::ExtendHorizontal | V::ExtendVertical | V::Round => s.boxed(),
        V::MappingAngle | V::MappingSize | V::MappingAspect => s.coloring().mapped(),
        _ => true,
    }
}

fn shading_point(s: &mut ShadingElement, value: EffectValue) -> Point<'_> {
    let shift = s.usual_shift();
    match value {
        EffectValue::ShadingOffset => Some((s.offset.get_or_insert(shift), ShadingElement::SHIFTS)),
        EffectValue::ShadingPivot => Some((
            s.transform.pivot.get_or_insert([0.0, 0.0]),
            ShadingElement::SHIFTS,
        )),
        _ => None,
    }
}

impl Keyed for ShadingElement {
    fn key_list(&self) -> &[EffectKeys] {
        &self.keys
    }

    fn key_list_mut(&mut self) -> &mut Vec<EffectKeys> {
        &mut self.keys
    }

    fn read_point(&self, value: EffectValue) -> Option<([f64; 2], Range)> {
        let mut s = self.clone();
        match value.pair() {
            true => shading_point(&mut s, value).map(|(p, range)| (*p, range)),
            false => shading_slot(&mut s, value).map(|(n, range)| ([*n, 0.0], range)),
        }
    }

    fn values(&self) -> Vec<EffectValue> {
        EffectValue::ALL
            .into_iter()
            .filter(|v| shown(self, *v) && self.read_point(*v).is_some())
            .collect()
    }

    fn write(&mut self, value: EffectValue, to: f64) {
        let place = match value.pair() {
            true => shading_point(self, value).map(|(p, range)| (&mut p[0], range)),
            false => shading_slot(self, value),
        };
        if let Some((n, _)) = place {
            *n = to;
        }
    }

    fn write_point(&mut self, value: EffectValue, to: [f64; 2]) {
        match shading_point(self, value) {
            Some((p, _)) => *p = to,
            None => self.write(value, to[0]),
        }
    }
}

fn pattern_slot(p: &mut Pattern, value: EffectValue) -> Slot<'_> {
    let point = p.kind() == PatternKind::Point;
    Some(match value {
        EffectValue::XOffset => (&mut p.offset.get_or_insert([0.0; 2])[0], Pattern::OFFSETS),
        EffectValue::YOffset => (&mut p.offset.get_or_insert([0.0; 2])[1], Pattern::OFFSETS),
        EffectValue::SearchWidth if point => (
            p.search_width.get_or_insert(Pattern::SEARCH),
            Pattern::SEARCHES,
        ),
        EffectValue::SearchHeight if point => (
            p.search_height.get_or_insert(Pattern::SEARCH),
            Pattern::SEARCHES,
        ),
        _ => return None,
    })
}

impl Keyed for Pattern {
    fn key_list(&self) -> &[EffectKeys] {
        &self.keys
    }

    fn key_list_mut(&mut self) -> &mut Vec<EffectKeys> {
        &mut self.keys
    }

    fn read_point(&self, value: EffectValue) -> Option<([f64; 2], Range)> {
        let point = self.kind() == PatternKind::Point;
        let ([x, y], [w, h]) = (self.shift(), self.search());
        let (now, range) = match value {
            EffectValue::XOffset => (x, Pattern::OFFSETS),
            EffectValue::YOffset => (y, Pattern::OFFSETS),
            EffectValue::SearchWidth if point => (w, Pattern::SEARCHES),
            EffectValue::SearchHeight if point => (h, Pattern::SEARCHES),
            _ => return None,
        };
        Some(([now, 0.0], range))
    }

    fn write(&mut self, value: EffectValue, to: f64) {
        if let Some((n, _)) = pattern_slot(self, value) {
            *n = to;
        }
    }

    fn write_point(&mut self, value: EffectValue, to: [f64; 2]) {
        self.write(value, to[0]);
    }
}

fn background_slot(b: &mut Background, value: EffectValue) -> Slot<'_> {
    if value == EffectValue::Offset {
        return Some((b.offset.get_or_insert(0.0), Background::OFFSETS));
    }
    let (corner, i) = Corner::ALL
        .into_iter()
        .find_map(|c| Some((c, c.values().iter().position(|v| *v == value)?)))?;
    let color = b.corner_mut(corner).get_or_insert(Background::COLOR);
    Some((&mut color[i], Background::COLORS))
}

fn noise_slot(f: &mut FastNoise, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    Some(match value {
        V::Detail => (
            f.detail.get_or_insert(FastNoise::DETAIL),
            FastNoise::DETAILS,
        ),
        V::Brightness => (f.brightness.get_or_insert(0.0), FastNoise::LEVELS),
        V::Contrast => (
            f.contrast.get_or_insert(FastNoise::CONTRAST),
            FastNoise::LEVELS,
        ),
        V::Scale => (f.scale.get_or_insert(FastNoise::SCALE), FastNoise::SCALES),
        V::YScale => (f.y_scale.get_or_insert(FastNoise::SCALE), FastNoise::SCALES),
        V::Angle => (f.angle.get_or_insert(0.0), FastNoise::TURNS),
        V::Seethe => (f.seethe.get_or_insert(0.0), FastNoise::SEETHES),
        V::SeetheRate => (f.seethe_rate.get_or_insert(0.0), FastNoise::SEETHES),
        V::Offset => (f.offset.get_or_insert(0.0), Background::OFFSETS),
        v => {
            let (second, i) = [false, true].into_iter().find_map(|second| {
                let i = FastNoise::color_values(second)
                    .iter()
                    .position(|c| *c == v)?;
                Some((second, i))
            })?;
            let color = match second {
                false => f.color1.get_or_insert(FastNoise::COLOR1),
                true => f.color2.get_or_insert(FastNoise::COLOR2),
            };
            (&mut color[i], Background::COLORS)
        }
    })
}

fn plasma_slot(p: &mut Plasma, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    let [r, g, b, a] = Plasma::CHANNEL_PHASES;
    Some(match value {
        V::Scale => (p.scale.get_or_insert(Plasma::SCALE), Plasma::SCALES),
        V::Phase => (p.phase.get_or_insert(0.0), Plasma::PHASES),
        V::RedPhase => (p.red_phase.get_or_insert(r), Plasma::PHASES),
        V::GreenPhase => (p.green_phase.get_or_insert(g), Plasma::PHASES),
        V::BluePhase => (p.blue_phase.get_or_insert(b), Plasma::PHASES),
        V::AlphaPhase => (p.alpha_phase.get_or_insert(a), Plasma::PHASES),
        v => {
            let (i, false) = Plasma::circle_of(v)? else {
                return None;
            };
            let scale = p.circles[i].scale.get_or_insert(Plasma::SCALE);
            (scale, Plasma::SCALES)
        }
    })
}

fn sky_slot(s: &mut DaySky, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    let (slot, usual, range) = match value {
        V::Latitude => (&mut s.latitude, DaySky::LATITUDE, DaySky::VALUES),
        V::Longitude => (&mut s.longitude, DaySky::LONGITUDE, DaySky::VALUES),
        V::Time => (&mut s.time, DaySky::TIME, DaySky::VALUES),
        V::Turbidity => (&mut s.turbidity, DaySky::TURBIDITY, DaySky::VALUES),
        V::Exposure => (&mut s.exposure, DaySky::EXPOSURE, DaySky::VALUES),
        V::HorizonBrightness => (&mut s.horizon_brightness, DaySky::ONE, DaySky::VALUES),
        V::HorizonLuminance => (&mut s.horizon_luminance, DaySky::ONE, DaySky::VALUES),
        V::CircumsolarIntensity => (&mut s.circumsolar_intensity, DaySky::ONE, DaySky::VALUES),
        V::CircumsolarWidth => (&mut s.circumsolar_width, DaySky::ONE, DaySky::VALUES),
        V::BackscatteredLight => (&mut s.backscattered_light, DaySky::ONE, DaySky::VALUES),
        _ => return None,
    };
    Some((slot.get_or_insert(usual), range))
}

fn mandelbrot_slot(m: &mut Mandelbrot, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    let (slot, usual, range) = match value {
        V::XPosition => (
            &mut m.x_position,
            Mandelbrot::X_POSITION,
            Mandelbrot::X_POSITIONS,
        ),
        V::YPosition => (&mut m.y_position, 0.0, Mandelbrot::Y_POSITIONS),
        V::Zoom => (&mut m.zoom, 1.0, Mandelbrot::ZOOMS),
        V::EscapeLimit => (
            &mut m.escape_limit,
            Mandelbrot::ESCAPE_LIMIT,
            Mandelbrot::ESCAPE_LIMITS,
        ),
        V::Iterations => (
            &mut m.iterations,
            Mandelbrot::ITERATIONS,
            Mandelbrot::ITERATION_RANGE,
        ),
        V::Rotation => (&mut m.rotation, 0.0, Mandelbrot::TURNS),
        V::GradientCurve => (&mut m.gradient_curve, Mandelbrot::CURVE, Mandelbrot::CURVES),
        V::RedRepetitions => (&mut m.red_repetitions, 1.0, Mandelbrot::REPEATS),
        V::GreenRepetitions => (&mut m.green_repetitions, 1.0, Mandelbrot::REPEATS),
        V::BlueRepetitions => (&mut m.blue_repetitions, 1.0, Mandelbrot::REPEATS),
        V::AlphaRepetitions => (&mut m.alpha_repetitions, 1.0, Mandelbrot::REPEATS),
        V::RedPhase => (&mut m.red_phase, 0.0, Mandelbrot::REPEATS),
        V::GreenPhase => (&mut m.green_phase, 0.0, Mandelbrot::REPEATS),
        V::BluePhase => (&mut m.blue_phase, 0.0, Mandelbrot::REPEATS),
        V::AlphaPhase => (&mut m.alpha_phase, 0.0, Mandelbrot::REPEATS),
        _ => return None,
    };
    Some((slot.get_or_insert(usual), range))
}

fn bitmap_slot(b: &mut BitmapMask, value: EffectValue) -> Slot<'_> {
    use EffectValue as V;
    Some(match value {
        V::Level => (b.level.get_or_insert(Mask::LEVEL), Mask::LEVELS),
        V::SoftEdge => (b.soft_edge.get_or_insert(0.0), Mask::SOFT_EDGES),
        V::Low => (
            &mut b.range.get_or_insert(Node::MASK_RANGE)[0],
            Node::MASK_RANGES,
        ),
        V::High => (
            &mut b.range.get_or_insert(Node::MASK_RANGE)[1],
            Node::MASK_RANGES,
        ),
        _ => return None,
    })
}

fn node_slot(tool: &mut Tool, value: EffectValue) -> Slot<'_> {
    match tool {
        Tool::Blur(b) => blur_slot(b, value),
        Tool::Effect(kind) => slot(kind, value),
        Tool::Merge(m) => merge_slot(m, value),
        Tool::TextPlus(t) => text_slot(t, value),
        Tool::Background(b) => background_slot(b, value),
        Tool::FastNoise(f) => noise_slot(f, value),
        Tool::Plasma(p) => plasma_slot(p, value),
        Tool::Mandelbrot(m) => mandelbrot_slot(m, value),
        Tool::DaySky(s) => sky_slot(s, value),
        Tool::Bitmap(b) => bitmap_slot(b, value),
        t if t.is_mask() => mask_slot(t, value),
        _ => None,
    }
}

fn node_point(tool: &mut Tool, value: EffectValue) -> Point<'_> {
    if let Tool::Effect(kind) = tool {
        return point_slot(kind, value);
    }
    if let Tool::Background(b) = tool {
        let (end, usual) = match value {
            EffectValue::Start => (&mut b.start, Background::START),
            EffectValue::End => (&mut b.end, Background::END),
            _ => return None,
        };
        return Some((end.get_or_insert(usual), Mask::PLACES));
    }
    if let Tool::Plasma(p) = tool {
        let (i, true) = Plasma::circle_of(value)? else {
            return None;
        };
        let center = p.circles[i].center.get_or_insert(Plasma::CENTERS[i]);
        return Some((center, Mask::PLACES));
    }
    if let Tool::TextPlus(t) = tool {
        let pivot = match value {
            EffectValue::CharacterPivot => &mut t.character.pivot,
            EffectValue::WordPivot => &mut t.word.pivot,
            EffectValue::LinePivot => &mut t.line.pivot,
            EffectValue::Center => {
                return Some((t.center.get_or_insert(Mask::MIDDLE), TextPlus::VALUES));
            }
            _ => return None,
        };
        return Some((pivot.get_or_insert([0.0, 0.0]), TextPlus::VALUES));
    }
    if value != EffectValue::Center {
        return None;
    }
    let center = match tool {
        Tool::Merge(m) => &mut m.center,
        Tool::FastNoise(f) => &mut f.center,
        t => &mut t.mask_mut()?.center,
    };
    Some((center.get_or_insert(Mask::MIDDLE), Mask::PLACES))
}

impl Keyed for Node {
    fn key_list(&self) -> &[EffectKeys] {
        &self.keys
    }

    fn has_keys(&self) -> bool {
        self.keys.iter().any(|k| !k.keys.is_empty())
            || match &self.tool {
                Tool::TextPlus(t) => {
                    t.shading.iter().any(Keyed::has_keys)
                        || t.modifiers.iter().any(|m| match m {
                            crate::model::TextModifier::TextScramble(ts) => ts.has_keys(),
                            crate::model::TextModifier::Follower(f) => {
                                f.has_keys() || f.shading.iter().any(Keyed::has_keys)
                            }
                            crate::model::TextModifier::CharacterLevelStyling(cls) => {
                                !cls.style_keys.is_empty()
                            }
                            _ => false,
                        })
                }
                Tool::Tracker(t) => t.patterns.iter().any(Keyed::has_keys),
                Tool::Background(b) => !b.stop_keys.is_empty(),
                Tool::FastNoise(f) => !f.stop_keys.is_empty(),
                _ => false,
            }
    }

    fn has_key_at(&self, frame: i64) -> bool {
        self.key_list()
            .iter()
            .any(|k| k.keys.iter().any(|key| key.frame == frame))
            || match &self.tool {
                Tool::TextPlus(t) => {
                    t.shading.iter().any(|s| s.has_key_at(frame))
                        || t.modifiers.iter().any(|m| match m {
                            crate::model::TextModifier::TextScramble(ts) => ts.has_key_at(frame),
                            crate::model::TextModifier::Follower(f) => {
                                f.has_key_at(frame) || f.shading.iter().any(|s| s.has_key_at(frame))
                            }
                            crate::model::TextModifier::CharacterLevelStyling(cls) => {
                                cls.style_keys.iter().any(|k| k.frame == frame)
                            }
                            _ => false,
                        })
                }
                Tool::Tracker(t) => t.patterns.iter().any(|p| p.has_key_at(frame)),
                Tool::Background(b) => b.stop_keys.iter().any(|k| k.frame == frame),
                Tool::FastNoise(f) => f.stop_keys.iter().any(|k| k.frame == frame),
                _ => false,
            }
    }

    fn previewed(&self, baseline: &Self, edited: &Self, frame: i64) -> Self {
        let mut out = keys_previewed(self, baseline, edited, frame);
        let tools = (&self.tool, &baseline.tool, &edited.tool);
        if let (Tool::TextPlus(s), Tool::TextPlus(b), Tool::TextPlus(e)) = tools
            && let Tool::TextPlus(o) = &mut out.tool
        {
            for k in s.shading.iter().filter(|k| k.has_keys()).map(|k| k.element) {
                let shown = s.element(k).previewed(&b.element(k), &e.element(k), frame);
                *o.element_mut(k) = shown;
            }
            if s.modifiers.len() == b.modifiers.len()
                && s.modifiers.len() == e.modifiers.len()
                && s.modifiers.len() == o.modifiers.len()
            {
                for k in 0..s.modifiers.len() {
                    match (
                        &s.modifiers[k],
                        &b.modifiers[k],
                        &e.modifiers[k],
                        &mut o.modifiers[k],
                    ) {
                        (
                            crate::model::TextModifier::TextScramble(sm),
                            crate::model::TextModifier::TextScramble(bm),
                            crate::model::TextModifier::TextScramble(em),
                            crate::model::TextModifier::TextScramble(om),
                        ) if sm.has_keys() => {
                            *om = sm.previewed(bm, em, frame);
                        }
                        (
                            crate::model::TextModifier::Follower(sm),
                            crate::model::TextModifier::Follower(bm),
                            crate::model::TextModifier::Follower(em),
                            crate::model::TextModifier::Follower(om),
                        ) => {
                            if sm.has_keys() {
                                **om = sm.previewed(bm, em, frame);
                            }
                            for idx in sm
                                .shading
                                .iter()
                                .filter(|x| x.has_keys())
                                .map(|x| x.element)
                            {
                                let shown = sm.element(idx).previewed(
                                    &bm.element(idx),
                                    &em.element(idx),
                                    frame,
                                );
                                *om.element_mut(idx) = shown;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if let (Tool::Tracker(s), Tool::Tracker(b), Tool::Tracker(e)) = tools
            && let Tool::Tracker(o) = &mut out.tool
        {
            let same = |t: &crate::model::Tracker| t.patterns.len() == s.patterns.len();
            if same(b) && same(e) && same(o) {
                for (k, p) in s.patterns.iter().enumerate().filter(|(_, p)| p.has_keys()) {
                    o.patterns[k] = p.previewed(&b.patterns[k], &e.patterns[k], frame);
                }
            }
        }
        out
    }

    fn adopted(&self, frame: f64) -> Self {
        let mut n = self.clone();
        for k in self.key_list() {
            n.write_point(k.value, self.point_at(k.value, frame));
        }
        match &mut n.tool {
            Tool::TextPlus(t) => {
                for s in &mut t.shading {
                    *s = s.adopted(frame);
                }
                crate::text_modifiers::evaluate_modifiers(t, frame);
                for m in &mut t.modifiers {
                    match m {
                        crate::model::TextModifier::TextScramble(ts) => {
                            *ts = ts.adopted(frame);
                        }
                        crate::model::TextModifier::Follower(f) => {
                            **f = f.adopted(frame);
                            for s in &mut f.shading {
                                *s = s.adopted(frame);
                            }
                        }
                        crate::model::TextModifier::CharacterLevelStyling(cls)
                            if !cls.style_keys.is_empty() =>
                        {
                            cls.styles = crate::text_modifiers::cls_styles_at(cls, frame).to_vec();
                        }
                        _ => {}
                    }
                }
            }
            Tool::Tracker(t) => {
                for p in &mut t.patterns {
                    *p = p.adopted(frame);
                }
            }
            Tool::Background(b) if !b.stop_keys.is_empty() => {
                b.stops = b.stops_at(frame);
            }
            Tool::FastNoise(f) if !f.stop_keys.is_empty() => {
                f.stops = f.stops_at(frame);
            }
            _ => {}
        }
        n
    }

    fn sampled(&self, frame: f64) -> Self {
        let mut n = self.adopted(frame);
        n.keys.clear();
        match &mut n.tool {
            Tool::TextPlus(t) => {
                for s in &mut t.shading {
                    s.keys.clear();
                }
                for m in &mut t.modifiers {
                    match m {
                        crate::model::TextModifier::TextScramble(ts) => ts.keys.clear(),
                        crate::model::TextModifier::Follower(f) => {
                            f.keys.clear();
                            for s in &mut f.shading {
                                s.keys.clear();
                            }
                        }
                        crate::model::TextModifier::CharacterLevelStyling(cls) => {
                            cls.style_keys.clear();
                        }
                        _ => {}
                    }
                }
            }
            Tool::Tracker(t) => {
                for p in &mut t.patterns {
                    p.keys.clear();
                }
            }
            Tool::Background(b) => b.stop_keys.clear(),
            Tool::FastNoise(f) => f.stop_keys.clear(),
            _ => {}
        }
        n
    }

    fn key_list_mut(&mut self) -> &mut Vec<EffectKeys> {
        &mut self.keys
    }

    fn read_point(&self, value: EffectValue) -> Option<([f64; 2], Range)> {
        if value == EffectValue::Blend {
            return self.tool.works().then_some(([self.mixed(), 0.0], BLEND));
        }
        let mut tool = self.tool.clone();
        if let Tool::Effect(kind) = &mut tool
            && let Some(on) = switch(kind, value)
        {
            return Some(switch_read(*on));
        }
        match value.pair() {
            true => node_point(&mut tool, value).map(|(p, range)| (*p, range)),
            false => node_slot(&mut tool, value).map(|(n, range)| ([*n, 0.0], range)),
        }
    }

    fn values(&self) -> Vec<EffectValue> {
        let locked = |v: EffectValue| matches!(&self.tool, Tool::Merge(m) if m.locks(v));
        EffectValue::ALL
            .into_iter()
            .filter(|v| self.read_point(*v).is_some() && !locked(*v) && !self.linked(*v))
            .collect()
    }

    fn write(&mut self, value: EffectValue, to: f64) {
        if let Tool::Effect(kind) = &mut self.tool
            && let Some(on) = switch(kind, value)
        {
            *on = to >= 0.5;
            return;
        }
        let place = match value {
            EffectValue::Blend if self.tool.works() => Some((self.blend.get_or_insert(to), BLEND)),
            v if v.pair() => node_point(&mut self.tool, v).map(|(p, range)| (&mut p[0], range)),
            v => node_slot(&mut self.tool, v),
        };
        if let Some((n, _)) = place {
            *n = to;
        }
    }

    fn write_point(&mut self, value: EffectValue, to: [f64; 2]) {
        match node_point(&mut self.tool, value) {
            Some((p, _)) => *p = to,
            None => self.write(value, to[0]),
        }
    }
}

impl Title {
    pub const KEYED: [EffectValue; 13] = [
        EffectValue::ShadowOffset,
        EffectValue::ShadowBlur,
        EffectValue::ShadowOpacity,
        EffectValue::BackgroundOutlineWidth,
        EffectValue::BackgroundWidth,
        EffectValue::BackgroundHeight,
        EffectValue::BackgroundCornerRadius,
        EffectValue::BackgroundCenter,
        EffectValue::BackgroundOpacity,
        EffectValue::TextSize,
        EffectValue::TextTracking,
        EffectValue::TextLineSpacing,
        EffectValue::TextOutlineSize,
    ];

    pub fn steps_of(value: EffectValue) -> Option<f64> {
        match value {
            EffectValue::ShadowBlur | EffectValue::BackgroundOutlineWidth => Some(1.0),
            EffectValue::ShadowOpacity | EffectValue::BackgroundOpacity => Some(100.0),
            _ => None,
        }
    }

    pub fn stepped_at(&self, value: EffectValue, frame: f64) -> [f64; 2] {
        let [x, y] = self.point_at(value, frame);
        let x = Title::steps_of(value).map_or(x, |n| (x * n).round() / n);
        [x, y]
    }

    pub fn part_of(value: EffectValue) -> &'static str {
        match value {
            EffectValue::ShadowOffset | EffectValue::ShadowBlur | EffectValue::ShadowOpacity => {
                "shadow"
            }
            EffectValue::BackgroundOpacity => "background",
            EffectValue::TextSize | EffectValue::TextOutlineSize => "text",
            EffectValue::TextTracking | EffectValue::TextLineSpacing => "spaced text",
            _ => "background shape",
        }
    }
}

fn title_read(t: &Title, value: EffectValue) -> Option<([f64; 2], Range)> {
    use EffectValue as V;
    let s = &t.style;
    let reach = (-Picture::REACH, Picture::REACH);
    let shadow = || s.shadow.as_ref();
    let shape = || s.shape.as_ref();
    let spaced = || (t.kind != TitleKind::Scroll).then_some(s);
    Some(match value {
        V::ShadowOffset => (shadow()?.shift(), reach),
        V::ShadowBlur => ([shadow()?.softness(), 0.0], TitleShadow::BLURS),
        V::ShadowOpacity => ([shadow()?.alpha(), 0.0], BLEND),
        V::BackgroundOpacity => {
            let b = s.background.as_ref()?;
            ([b.opacity.unwrap_or(Title::BOX_OPACITY), 0.0], BLEND)
        }
        V::BackgroundOutlineWidth => (
            [f64::from(shape()?.outline_width.unwrap_or(0)), 0.0],
            (0.0, f64::from(Title::BOX_MOST_OUTLINE)),
        ),
        V::BackgroundWidth => ([shape()?.size[0], 0.0], (0.0, Title::BOX_MOST)),
        V::BackgroundHeight => ([shape()?.size[1], 0.0], (0.0, Title::BOX_MOST)),
        V::BackgroundCornerRadius => ([shape()?.corner.unwrap_or(Title::BOX_CORNER), 0.0], BLEND),
        V::BackgroundCenter => (shape()?.center.unwrap_or([0.0, 0.0]), reach),
        V::TextSize => (
            [s.size.unwrap_or(Title::usual_size(t.kind, 1080)), 0.0],
            Title::SIZES,
        ),
        V::TextTracking => (
            [spaced()?.tracking.unwrap_or(0.0), 0.0],
            (-Title::MOST_SPACING, Title::MOST_SPACING),
        ),
        V::TextLineSpacing => (
            [spaced()?.line_spacing.unwrap_or(0.0), 0.0],
            (-Title::MOST_SPACING, Title::MOST_SPACING),
        ),
        V::TextOutlineSize => (
            [s.outline.as_ref().and_then(|o| o.size).unwrap_or(0.0), 0.0],
            (0.0, TextStroke::MOST),
        ),
        _ => return None,
    })
}

impl Keyed for Title {
    fn key_list(&self) -> &[EffectKeys] {
        &self.keys
    }

    fn key_list_mut(&mut self) -> &mut Vec<EffectKeys> {
        &mut self.keys
    }

    fn read_point(&self, value: EffectValue) -> Option<([f64; 2], Range)> {
        title_read(self, value)
    }

    fn values(&self) -> Vec<EffectValue> {
        Title::KEYED
            .into_iter()
            .filter(|v| self.takes(*v))
            .collect()
    }

    fn write(&mut self, value: EffectValue, to: f64) {
        use EffectValue as V;
        if value.pair() {
            let [_, y] = self.point(value);
            self.write_point(value, [to, y]);
            return;
        }
        let s = &mut self.style;
        match value {
            V::ShadowBlur | V::ShadowOpacity => {
                if let Some(h) = s.shadow.as_mut() {
                    match value {
                        V::ShadowBlur => h.blur = Some(to),
                        _ => h.opacity = Some(to),
                    }
                }
            }
            V::BackgroundOpacity => {
                if let Some(b) = s.background.as_mut() {
                    b.opacity = Some(to);
                }
            }
            V::TextSize => s.size = Some(to),
            V::TextTracking => s.tracking = Some(to),
            V::TextLineSpacing => s.line_spacing = Some(to),
            V::TextOutlineSize => s.outline.get_or_insert_with(Default::default).size = Some(to),
            _ => {
                if let Some(b) = s.shape.as_mut() {
                    match value {
                        V::BackgroundOutlineWidth => {
                            b.outline_width = Some(to.round().max(0.0) as u32);
                        }
                        V::BackgroundWidth => b.size[0] = to,
                        V::BackgroundHeight => b.size[1] = to,
                        V::BackgroundCornerRadius => b.corner = Some(to),
                        _ => {}
                    }
                }
            }
        }
    }

    fn write_point(&mut self, value: EffectValue, to: [f64; 2]) {
        let s = &mut self.style;
        match value {
            EffectValue::ShadowOffset => {
                if let Some(h) = s.shadow.as_mut() {
                    h.offset = Some(to);
                }
            }
            EffectValue::BackgroundCenter => {
                if let Some(b) = s.shape.as_mut() {
                    b.center = Some(to);
                }
            }
            _ => self.write(value, to[0]),
        }
    }

    fn adopted(&self, frame: f64) -> Self {
        let mut t = self.clone();
        for k in self.key_list() {
            t.write_point(k.value, self.stepped_at(k.value, frame));
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EffectType;

    fn key(frame: i64, value: f64) -> Keyframe {
        Keyframe {
            frame,
            value,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        }
    }

    fn blur_with_keys() -> Effect {
        let mut e = EffectType::GaussianBlur.made();
        e.keys = vec![EffectKeys {
            value: EffectValue::Strength,
            keys: vec![key(0, 0.2), key(10, 0.6)],
            y: Vec::new(),
        }];
        e
    }

    fn strength(e: &Effect) -> Option<f64> {
        match &e.kind {
            EffectKind::GaussianBlur(b) => b.strength,
            _ => None,
        }
    }

    #[test]
    fn a_keyed_value_is_linear_between_two_keys() {
        assert_eq!(blur_with_keys().value_at(EffectValue::Strength, 5.0), 0.4);
    }

    #[test]
    fn a_curve_past_the_range_stops_at_its_end() {
        let mut e = EffectType::GaussianBlur.made();
        let mut first = key(0, 0.9);
        first.out_handle = Some(crate::model::Handle {
            frames: 10.0,
            value: 50.0,
        });
        e.keys = vec![EffectKeys {
            value: EffectValue::Strength,
            keys: vec![first, key(30, 0.9)],
            y: Vec::new(),
        }];
        assert_eq!(e.value_at(EffectValue::Strength, 15.0), 1.0);
    }

    #[test]
    fn a_value_with_no_keys_stays_plain() {
        assert_eq!(blur_with_keys().value_at(EffectValue::Blend, 5.0), 1.0);
    }

    #[test]
    fn sampled_writes_the_value_and_drops_the_keys() {
        let e = blur_with_keys().sampled(10.0);
        assert_eq!((strength(&e), e.keys.len()), (Some(0.6), 0));
    }

    #[test]
    fn adopted_writes_the_value_and_keeps_the_keys() {
        let e = blur_with_keys().adopted(0.0);
        assert_eq!((strength(&e), e.keys.len()), (Some(0.2), 1));
    }

    #[test]
    fn a_value_of_another_kind_has_no_place() {
        assert!(!blur_with_keys().takes(EffectValue::Gamma));
    }

    #[test]
    fn a_channel_keeps_the_usual_of_the_others() {
        let mut e = EffectType::GaussianBlur.made();
        e.write(EffectValue::HorizontalGreen, 1.5);
        assert_eq!(e.plain(EffectValue::HorizontalRed), 1.0);
    }

    #[test]
    fn toggle_on_a_key_removes_the_keys_of_that_frame() {
        let mut e = blur_with_keys();
        e.toggle_keys(10);
        assert_eq!(e.keys_of(EffectValue::Strength), [key(0, 0.2)]);
    }

    #[test]
    fn toggle_off_a_key_keys_every_value_at_its_value() {
        let mut e = blur_with_keys();
        e.toggle_keys(5);
        assert_eq!(e.keys.iter().filter(|k| !k.keys.is_empty()).count(), 11);
    }

    #[test]
    fn a_change_at_a_keyed_value_lands_on_the_frame() {
        let stored = blur_with_keys();
        let baseline = stored.adopted(5.0);
        let mut edited = baseline.clone();
        edited.write(EffectValue::Strength, 0.9);
        let out = stored.previewed(&baseline, &edited, 5);
        assert_eq!(out.keys_of(EffectValue::Strength)[1], key(5, 0.9));
    }

    #[test]
    fn node_has_keys_and_has_key_at_cover_text_plus_modifiers() {
        use crate::model::{
            CharacterLevelStyling, CharacterStyleKey, FollowerModifier, TextModifier,
            TextScrambleModifier,
        };

        let make = |modifier: TextModifier| {
            Node::new(
                "Text1",
                Tool::TextPlus(Box::new(TextPlus {
                    modifiers: vec![modifier],
                    ..TextPlus::default()
                })),
                [0.0, 0.0],
            )
        };
        let scramble = make(TextModifier::TextScramble(TextScrambleModifier {
            keys: vec![EffectKeys {
                value: EffectValue::Randomness,
                keys: vec![key(4, 0.5)],
                y: Vec::new(),
            }],
            ..TextScrambleModifier::default()
        }));
        assert!(scramble.has_keys());
        assert!(scramble.has_key_at(4));
        assert!(!scramble.has_key_at(5));

        let follower = make(TextModifier::Follower(Box::new(FollowerModifier {
            keys: vec![EffectKeys {
                value: EffectValue::CharacterAngle,
                keys: vec![key(7, 30.0)],
                y: Vec::new(),
            }],
            ..FollowerModifier::default()
        })));
        assert!(follower.has_keys());
        assert!(follower.has_key_at(7));
        assert!(!follower.has_key_at(8));

        let mut el1 = ShadingElement::new(1);
        el1.keys.push(EffectKeys {
            value: EffectValue::Opacity,
            keys: vec![key(9, 0.5)],
            y: Vec::new(),
        });
        let follower_sh = make(TextModifier::Follower(Box::new(FollowerModifier {
            shading: vec![el1],
            ..FollowerModifier::default()
        })));
        assert!(follower_sh.has_keys());
        assert!(follower_sh.has_key_at(9));
        assert!(!follower_sh.has_key_at(10));

        let cls = make(TextModifier::CharacterLevelStyling(Box::new(
            CharacterLevelStyling {
                styles: Vec::new(),
                style_keys: vec![CharacterStyleKey {
                    frame: 12,
                    styles: Vec::new(),
                }],
            },
        )));
        assert!(cls.has_keys());
        assert!(cls.has_key_at(12));
        assert!(!cls.has_key_at(13));
    }
}
