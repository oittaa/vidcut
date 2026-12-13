use serde_json::{Value, json};

use crate::composition::{Corner, named_well};
use crate::effect_keys::Keyed;
use crate::error::{Error, Result};
use crate::keyframes::PictureValue;
use crate::model::{
    AdaptiveMode, ApplyMode, Background, BackgroundFill, BitmapMask, BlendMode, Blur, BlurClipping,
    BlurFilter, Border, BrushImage, CellShape, CharacterLevelStyling, CharacterShading,
    CharacterStyle, CharacterStyleKey, Clip, ClipExtend, ClipResizeFilter, ClipScaling,
    ColorSpaceTransform, ColorType, CompositeMode, Composition, Connect, Crop, DaySky, DynamicZoom,
    Effect, EffectKeys, EffectKind, EffectValue, FastNoise, FillMethod, FilmGrain, FilterMethod,
    FindValues, FitCharacters, FollowerDelayType, FollowerModifier, FollowerOrder, FollowerRange,
    GaussianBlur, Glow, GlowAlpha, GlowFraming, GlowOutput, GradientKey, GradientRepeat,
    GradientStop, GradientType, GrainComposite, ImageColorSpace, ImageDepth, ImageEdges,
    ImageFormat, ImageSampling, ImageSource, InterpolationSpace, Mandelbrot, MandelbrotGradient,
    MappingLevel, MappingType, Mask, MaskChannel, Merge, MergeEdges, MergeOperator, MosaicBlur,
    Node, NoiseColoring, PaintMode, PathCenter, Pattern, PatternChannel, PatternKind, Picture,
    PictureTool, PivotType, Plasma, PlasmaCircle, PlasmaOperation, PointOutput, ProcessMode,
    Project, ReferenceTime, RotationOrder, ShadingElement, ShadingMapping, Sharpen, SortBy,
    Stabilization, Stabilizing, SubPixel, TabStop, TextLayout, TextModifier, TextPlus,
    TextScrambleModifier, TextTimerMode, TextTimerModifier, TextTransform, TimeCodeModifier, Tool,
    TrackKind, Tracker, TrackerMerge, TrackerOperation, Vignette, VignetteMode, VignetteShape,
    WindowMethod, ZoomBox,
};
use crate::request::{DynamicZoomSet, NodeInput, StabilizationSet};

use crate::shared::Shared;

use super::locate;

pub fn checked(p: &Picture) -> Result<Option<Shared<Picture>>> {
    for v in PictureValue::ALL {
        if let Some(why) = crate::keyframes::value_problem(v, crate::keyframes::plain_channel(p, v))
        {
            return Err(Error::invalid(why));
        }
    }
    if let Some(z) = &p.dynamic_zoom {
        zoom_checked(z)?;
    }
    let stabilization = match &p.stabilization {
        Some(s) => stabilization_checked(s)?,
        None => None,
    };
    let input_sizing = match &p.input_sizing {
        Some(s) => super::input_sizing::checked(s)?,
        None => None,
    };
    if let Some(why) = crate::keyframes::picture_problem(p) {
        return Err(Error::invalid(why));
    }
    if let Some(g) = &p.grade {
        super::grade::checked(g)?;
    }
    if p.pre_clip_grade.is_some() {
        return Err(Error::invalid(
            "a clip has no Pre-Clip grade of its own: it is the grade of its color group",
        ));
    }
    if let Some(f) = &p.follow
        && let Some(why) = crate::motion::follow_problem(f)
    {
        return Err(Error::invalid(why));
    }
    let effects = p
        .effects
        .iter()
        .map(effect_checked)
        .collect::<Result<Vec<_>>>()?;
    let out = Picture {
        position: p.position.filter(|at| *at != Picture::MIDDLE),
        zoom: p.zoom.filter(|z| *z != [1.0, 1.0]),
        rotation: p.rotation.filter(|r| *r != 0.0),
        anchor: p.anchor.filter(|at| *at != Picture::MIDDLE),
        pitch: p.pitch.filter(|v| *v != 0.0),
        yaw: p.yaw.filter(|v| *v != 0.0),
        crop_softness: p.crop_softness.filter(|s| *s != 0.0),
        distortion: p.distortion.filter(|d| *d != 0.0),
        composite_mode: p.composite_mode.filter(|m| *m != CompositeMode::Normal),
        opacity: p.opacity.filter(|o| *o != 1.0),
        effects,
        composition: p
            .composition
            .as_ref()
            .map(composition_checked)
            .transpose()?,
        stabilization,
        input_sizing,
        rate: p.rate.filter(|_| p.counts_frames()),
        ..p.clone()
    };
    Ok((!out.is_usual()).then(|| Shared::new(out)))
}

pub fn ungraded_usual(mut p: Picture, frame: [f64; 2]) -> Option<Picture> {
    p.grade = p.grade.filter(|g| !g.is_usual(frame));
    (!p.is_usual()).then_some(p)
}

fn within(v: Option<f64>, (low, high): (f64, f64), why: &str) -> Result<()> {
    match v.is_none_or(|v| v.is_finite() && (low..=high).contains(&v)) {
        true => Ok(()),
        false => Err(Error::invalid(why)),
    }
}

fn gaussian_checked(b: &GaussianBlur) -> Result<GaussianBlur> {
    for v in [b.strength, b.vertical_strength] {
        within(
            v,
            GaussianBlur::STRENGTHS,
            "a Gaussian Blur's strength is from 0 to 1",
        )?;
    }
    for k in [b.horizontal_channels, b.vertical_channels]
        .iter()
        .flatten()
        .flatten()
    {
        within(
            Some(*k),
            GaussianBlur::CHANNELS,
            "a Gaussian Blur's channel values are from 0 to 2",
        )?;
    }
    let usual = |v: f64| v != GaussianBlur::STRENGTH;
    let same = |k: &[f64; 4]| *k != GaussianBlur::SAME;
    Ok(GaussianBlur {
        strength: b.strength.filter(|v| usual(*v)),
        vertical_strength: b.vertical_strength.filter(|v| usual(*v)),
        horizontal_channels: b.horizontal_channels.filter(same),
        vertical_channels: b.vertical_channels.filter(same),
        border: b.border.filter(|v| *v != Border::default()),
        ..b.clone()
    })
}

fn mosaic_checked(m: &MosaicBlur) -> Result<MosaicBlur> {
    within(
        m.pixel_frequency,
        MosaicBlur::FREQUENCIES,
        "a Mosaic Blur's pixel_frequency is from 0.1 to 4000",
    )?;
    within(
        m.smooth_strength,
        MosaicBlur::SMOOTHS,
        "a Mosaic Blur's smooth_strength is from 0 to 1",
    )?;
    within(
        m.aliasing,
        MosaicBlur::ALIASINGS,
        "a Mosaic Blur's aliasing is from 0 to 2",
    )?;
    for v in [m.x_offset, m.y_offset] {
        within(
            v,
            MosaicBlur::OFFSETS,
            "a Mosaic Blur's offsets are from -1 to 1",
        )?;
    }
    within(
        m.aspect,
        MosaicBlur::STRETCHES,
        "a Mosaic Blur's aspect is from 0.001 to 1000",
    )?;
    for v in m.position.into_iter().flatten() {
        within(
            Some(v),
            MosaicBlur::PLACES,
            "a Mosaic Blur's position is from -1000000 to 1000000",
        )?;
    }
    Ok(MosaicBlur {
        pixel_frequency: m.pixel_frequency.filter(|v| *v != MosaicBlur::FREQUENCY),
        smooth_strength: m.smooth_strength.filter(|v| *v != 0.0),
        cell_shape: m.cell_shape.filter(|v| *v != CellShape::default()),
        aliasing: m.aliasing.filter(|v| *v != MosaicBlur::ALIASING),
        x_offset: m.x_offset.filter(|v| *v != 0.0),
        y_offset: m.y_offset.filter(|v| *v != 0.0),
        aspect: m.aspect.filter(|v| *v != MosaicBlur::STRETCH),
        position: m.position.filter(|v| *v != MosaicBlur::MIDDLE),
        border: m.border.filter(|v| *v != Border::default()),
        blur_alpha: m.blur_alpha.filter(|on| !*on),
        ..m.clone()
    })
}

fn glow_checked(g: &Glow) -> Result<Glow> {
    for (v, range, why) in [
        (g.threshold, Glow::UNIT, "a Glow's threshold is from 0 to 1"),
        (
            g.alpha_threshold,
            Glow::UNIT,
            "a Glow's alpha_threshold is from 0 to 1",
        ),
        (
            g.spread,
            Glow::MOST_SPREADS,
            "a Glow's spread is from 0 to 10",
        ),
        (
            g.hv_ratio,
            Glow::RATIOS,
            "a Glow's hv_ratio is from -1 to 1",
        ),
        (g.gain, Glow::GAINS, "a Glow's gain is from 0 to 10"),
        (g.gamma, Glow::GAMMAS, "a Glow's gamma is from 0.1 to 10"),
        (
            g.saturation,
            Glow::SATURATIONS,
            "a Glow's saturation is from 0 to 10",
        ),
        (
            g.secondary_gain,
            Glow::GAINS,
            "a Glow's secondary_gain is from 0 to 10",
        ),
        (
            g.secondary_spread,
            Glow::SPREADS,
            "a Glow's secondary_spread is from 0 to 3",
        ),
        (
            g.atmosphere_strength,
            Glow::STRENGTHS,
            "a Glow's atmosphere_strength is from -5 to 5",
        ),
        (
            g.atmosphere_detail,
            Glow::UNIT,
            "a Glow's atmosphere_detail is from 0 to 1",
        ),
        (
            g.atmosphere_scale,
            Glow::SCALES,
            "a Glow's atmosphere_scale is from 0.01 to 100",
        ),
        (
            g.atmosphere_ratio,
            Glow::NOISE_RATIOS,
            "a Glow's atmosphere_ratio is from -0.99 to 0.99",
        ),
        (
            g.atmosphere_evolution,
            Glow::EVOLUTIONS,
            "a Glow's atmosphere_evolution is from 0 to 1000",
        ),
        (
            g.atmosphere_seethe,
            Glow::SEETHES,
            "a Glow's atmosphere_seethe is from 0 to 10",
        ),
        (g.opacity, Glow::UNIT, "a Glow's opacity is from 0 to 1"),
        (
            g.recovery,
            Glow::RECOVERIES,
            "a Glow's recovery is from 0 to 5",
        ),
    ] {
        within(v, range, why)?;
    }
    for v in g.relative_spread.iter().flatten() {
        within(
            Some(*v),
            Glow::RELATIVES,
            "a Glow's relative_spread values are from 0 to 2",
        )?;
    }
    for v in [g.color_filter, g.secondary_color]
        .iter()
        .flatten()
        .flatten()
    {
        within(
            Some(*v),
            Glow::COLORS,
            "a Glow's color values are from 0 to 1000000",
        )?;
    }
    let off = |v: Option<f64>, usual: f64| v.filter(|v| *v != usual);
    let white = |k: Option<[f64; 3]>| k.filter(|k| *k != Glow::WHITE);
    Ok(Glow {
        output: g.output.filter(|v| *v != GlowOutput::default()),
        input_alpha: g.input_alpha.filter(|v| *v != GlowAlpha::default()),
        threshold: off(g.threshold, Glow::THRESHOLD),
        alpha_threshold: off(g.alpha_threshold, Glow::ALPHA_THRESHOLD),
        spread: off(g.spread, Glow::SPREAD),
        hv_ratio: off(g.hv_ratio, 0.0),
        relative_spread: white(g.relative_spread),
        gain: off(g.gain, Glow::GAIN),
        gamma: off(g.gamma, 1.0),
        saturation: off(g.saturation, 1.0),
        color_filter: white(g.color_filter),
        secondary_gain: off(g.secondary_gain, Glow::SECONDARY_GAIN),
        secondary_spread: off(g.secondary_spread, Glow::SECONDARY_SPREAD),
        secondary_color: white(g.secondary_color),
        atmosphere_strength: off(g.atmosphere_strength, Glow::STRENGTH),
        atmosphere_detail: off(g.atmosphere_detail, Glow::DETAIL),
        atmosphere_scale: off(g.atmosphere_scale, Glow::SCALE),
        atmosphere_ratio: off(g.atmosphere_ratio, 0.0),
        atmosphere_evolution: off(g.atmosphere_evolution, 0.0),
        atmosphere_seethe: off(g.atmosphere_seethe, Glow::SEETHE),
        framing: g.framing.filter(|v| *v != GlowFraming::default()),
        composite_type: g.composite_type.filter(|v| *v != BlendMode::Add),
        opacity: off(g.opacity, 1.0),
        recovery: off(g.recovery, 0.0),
        ..g.clone()
    })
}

fn grain_checked(g: &FilmGrain) -> Result<FilmGrain> {
    for (v, range, why) in [
        (
            g.opacity,
            FilmGrain::UNIT,
            "a Film Grain's opacity is from 0 to 1",
        ),
        (
            g.texture,
            FilmGrain::UNIT,
            "a Film Grain's texture is from 0 to 1",
        ),
        (
            g.grain_size,
            FilmGrain::UNIT,
            "a Film Grain's grain_size is from 0 to 1",
        ),
        (
            g.grain_aspect,
            FilmGrain::ASPECTS,
            "a Film Grain's grain_aspect is from 0.2 to 5",
        ),
        (
            g.grain_strength,
            FilmGrain::UNIT,
            "a Film Grain's grain_strength is from 0 to 1",
        ),
        (
            g.offset,
            FilmGrain::UNIT,
            "a Film Grain's offset is from 0 to 1",
        ),
        (
            g.symmetry,
            FilmGrain::UNIT,
            "a Film Grain's symmetry is from 0 to 1",
        ),
        (
            g.softness,
            FilmGrain::UNIT,
            "a Film Grain's softness is from 0 to 1",
        ),
        (
            g.saturation,
            FilmGrain::UNIT,
            "a Film Grain's saturation is from 0 to 1",
        ),
        (
            g.detail_loss,
            FilmGrain::DETAILS,
            "a Film Grain's detail_loss is from 0 to 2",
        ),
        (
            g.shadows,
            FilmGrain::UNIT,
            "a Film Grain's shadows is from 0 to 1",
        ),
        (
            g.midtones,
            FilmGrain::UNIT,
            "a Film Grain's midtones is from 0 to 1",
        ),
        (
            g.highlights,
            FilmGrain::UNIT,
            "a Film Grain's highlights is from 0 to 1",
        ),
    ] {
        within(v, range, why)?;
    }
    for v in g.channel_gains.iter().flatten() {
        within(
            Some(*v),
            FilmGrain::GAINS,
            "a Film Grain's channel_gains are from -10 to 10",
        )?;
    }
    let off = |v: Option<f64>, usual: f64| v.filter(|v| *v != usual);
    Ok(FilmGrain {
        grain_composite: g
            .grain_composite
            .filter(|v| *v != GrainComposite::default()),
        opacity: off(g.opacity, FilmGrain::OPACITY),
        texture: off(g.texture, FilmGrain::TEXTURE),
        grain_size: off(g.grain_size, FilmGrain::SIZE),
        grain_aspect: off(g.grain_aspect, 1.0),
        grain_strength: off(g.grain_strength, FilmGrain::STRENGTH),
        offset: off(g.offset, FilmGrain::OFFSET),
        symmetry: off(g.symmetry, FilmGrain::SYMMETRY),
        softness: off(g.softness, FilmGrain::SOFTNESS),
        saturation: off(g.saturation, 0.0),
        detail_loss: off(g.detail_loss, 0.0),
        channel_gains: g.channel_gains.filter(|k| *k != FilmGrain::WHITE),
        shadows: off(g.shadows, FilmGrain::TONE),
        midtones: off(g.midtones, FilmGrain::TONE),
        highlights: off(g.highlights, FilmGrain::TONE),
        ..g.clone()
    })
}

fn vignette_checked(v: &Vignette) -> Result<Vignette> {
    within(
        v.size,
        Vignette::SIZES,
        "a Vignette's size is from 0.01 to 2",
    )?;
    within(
        v.rotation,
        Vignette::TURNS,
        "a Vignette's rotation is from -360 to 360",
    )?;
    within(
        v.anamorphism,
        Vignette::STRETCHES,
        "a Vignette's anamorphism is from 0.2 to 5",
    )?;
    for c in v.center.into_iter().flatten() {
        within(
            Some(c),
            Vignette::PLACES,
            "a Vignette's center is from 0 to 1",
        )?;
    }
    within(
        v.softness,
        Vignette::SHARES,
        "a Vignette's softness is from 0 to 1",
    )?;
    within(
        v.transparency,
        Vignette::SHARES,
        "a Vignette's transparency is from 0 to 1",
    )?;
    if v.color.into_iter().flatten().any(|c| !c.is_finite()) {
        return Err(Error::invalid("a Vignette's color is three numbers"));
    }
    Ok(Vignette {
        operating_mode: v.operating_mode.filter(|m| *m != VignetteMode::default()),
        border_shape: v.border_shape.filter(|s| *s != VignetteShape::default()),
        size: v.size.filter(|s| *s != Vignette::SIZE),
        rotation: v.rotation.filter(|r| *r != 0.0),
        anamorphism: v.anamorphism.filter(|a| *a != Vignette::STRETCH),
        center: v.center.filter(|c| *c != Vignette::MIDDLE),
        softness: v.softness.filter(|s| *s != Vignette::SOFTNESS),
        transparency: v.transparency.filter(|t| *t != 0.0),
        color: v.color.filter(|c| *c != Vignette::BLACK),
        composite_type: v.composite_type.filter(|m| *m != Vignette::MIXING),
    })
}

fn sharpen_checked(s: &Sharpen) -> Result<Sharpen> {
    within(
        s.sharpen_amount,
        Sharpen::GAINS,
        "a Sharpen's amount is from 1 to 5",
    )?;
    within(
        s.fine_detail_size,
        Sharpen::SIZES,
        "a Sharpen's fine detail size is from 0.01 to 0.1",
    )?;
    within(
        s.fine_details,
        Sharpen::GAINS,
        "a Sharpen's fine details are from 1 to 5",
    )?;
    within(
        s.medium_details,
        Sharpen::GAINS,
        "a Sharpen's medium details are from 1 to 5",
    )?;
    within(
        s.large_details,
        Sharpen::GAINS,
        "a Sharpen's large details are from 1 to 5",
    )?;
    within(
        s.sharpen_chroma,
        Sharpen::GAINS,
        "a Sharpen's chroma is from 1 to 5",
    )?;
    let gain = |v: Option<f64>| v.filter(|g| *g != Sharpen::GAIN);
    Ok(Sharpen {
        sharpen_amount: s.sharpen_amount.filter(|a| *a != Sharpen::AMOUNT),
        fine_detail_size: s.fine_detail_size.filter(|z| *z != Sharpen::SIZE),
        fine_details: gain(s.fine_details),
        medium_details: gain(s.medium_details),
        large_details: gain(s.large_details),
        sharpen_chroma: gain(s.sharpen_chroma),
    })
}

pub(super) fn keys_checked<T: Keyed>(
    e: &T,
    label: &str,
    plain_checked: impl Fn(&T) -> Result<T>,
) -> Result<Vec<EffectKeys>> {
    let mut keys = e.key_list().to_vec();
    keys.retain(|k| !k.keys.is_empty());
    keys.sort_by_key(|k| k.value);
    if keys.windows(2).any(|w| w[0].value == w[1].value) {
        return Err(Error::invalid(
            "an effect's value has one list of keyframes",
        ));
    }
    let mut plain = e.clone();
    plain.key_list_mut().clear();
    for entry in &keys {
        let name = entry.value.name().replace('_', " ");
        if !e.takes(entry.value) {
            return Err(Error::invalid(format!("a {label} has no {name}")));
        }
        if entry.keys.windows(2).any(|w| w[0].frame >= w[1].frame) {
            return Err(Error::invalid(format!(
                "{name} keyframes out of order or on one frame"
            )));
        }
        if entry.value.switch() && entry.keys.iter().any(|k| !(0.0..=1.0).contains(&k.value)) {
            return Err(Error::invalid(format!("{name} keyframes are from 0 to 1")));
        }
        let ys = match entry.value.pair() {
            true => entry.keys.len(),
            false => 0,
        };
        if entry.y.len() != ys {
            return Err(Error::invalid(format!(
                "{name} keyframes need one y each on a point, and none on a number"
            )));
        }
        for (i, k) in entry.keys.iter().enumerate() {
            for (h, before) in [(k.in_handle, true), (k.out_handle, false)] {
                if let Some(h) = h {
                    crate::keyframes::checked_handle(h, before)?;
                }
            }
            let mut one = plain.clone();
            let y = entry.y.get(i).copied().unwrap_or(0.0);
            one.write_point(entry.value, [k.value, y]);
            plain_checked(&one).map_err(|err| {
                Error::invalid(format!(
                    "{name} keyframe at source frame {}: {}",
                    k.frame, err.message
                ))
            })?;
        }
    }
    Ok(keys)
}

pub fn effect_checked(e: &Effect) -> Result<Effect> {
    let keys = keys_checked(e, e.kind().name(), plain_effect_checked)?;
    Ok(Effect {
        keys,
        ..plain_effect_checked(e)?
    })
}

fn plain_effect_checked(e: &Effect) -> Result<Effect> {
    within(e.blend, (0.0, 1.0), "an effect's blend is from 0 to 1")?;
    if let Some(m) = &e.mask
        && let Some(why) = crate::motion::mask_problem(m)
    {
        return Err(Error::invalid(why));
    }
    Ok(Effect {
        kind: kind_checked(&e.kind)?,
        blend: e.blend.filter(|v| *v != 1.0),
        ..e.clone()
    })
}

fn kind_checked(kind: &EffectKind) -> Result<EffectKind> {
    Ok(match kind {
        EffectKind::GaussianBlur(b) => EffectKind::GaussianBlur(gaussian_checked(b)?),
        EffectKind::MosaicBlur(m) => EffectKind::MosaicBlur(mosaic_checked(m)?),
        EffectKind::Glow(g) => EffectKind::Glow(Box::new(glow_checked(g)?)),
        EffectKind::FilmGrain(g) => EffectKind::FilmGrain(Box::new(grain_checked(g)?)),
        EffectKind::Vignette(v) => EffectKind::Vignette(vignette_checked(v)?),
        EffectKind::Sharpen(s) => EffectKind::Sharpen(sharpen_checked(s)?),
        EffectKind::ColorSpaceTransform(t) => {
            EffectKind::ColorSpaceTransform(transform_checked(t)?)
        }
    })
}

fn transform_checked(t: &ColorSpaceTransform) -> Result<ColorSpaceTransform> {
    within(
        t.max_input,
        ColorSpaceTransform::MAX_INPUTS,
        "a Color Space Transform's max input is from 48 to 10000 nits",
    )?;
    within(
        t.max_output,
        ColorSpaceTransform::MAX_OUTPUTS,
        "a Color Space Transform's max output is from 48 to 10000 nits",
    )?;
    within(
        t.adaptation,
        ColorSpaceTransform::ADAPTATIONS,
        "a Color Space Transform's adaptation is from 0.01 to 500",
    )?;
    within(
        t.sat_rolloff_start,
        ColorSpaceTransform::SAT_ROLLOFF_STARTS,
        "a Color Space Transform's sat. rolloff start is from 1 to 500 nits",
    )?;
    within(
        t.sat_rolloff_limit,
        ColorSpaceTransform::SAT_ROLLOFF_LIMITS,
        "a Color Space Transform's sat. rolloff limit is from 500 to 20000 nits",
    )?;
    within(
        t.saturation_knee,
        ColorSpaceTransform::SATURATION_KNEES,
        "a Color Space Transform's saturation knee is from 0.5 to 1.2",
    )?;
    within(
        t.saturation_max,
        ColorSpaceTransform::SATURATION_MAXES,
        "a Color Space Transform's saturation max is from 0.5 to 1.2",
    )?;
    Ok(ColorSpaceTransform {
        max_input: t.max_input.filter(|m| *m != ColorSpaceTransform::MAX_INPUT),
        max_output: t
            .max_output
            .filter(|m| *m != ColorSpaceTransform::MAX_OUTPUT),
        adaptation: t
            .adaptation
            .filter(|m| *m != ColorSpaceTransform::ADAPTATION),
        sat_rolloff_start: t
            .sat_rolloff_start
            .filter(|m| *m != ColorSpaceTransform::SAT_ROLLOFF_START),
        sat_rolloff_limit: t
            .sat_rolloff_limit
            .filter(|m| *m != ColorSpaceTransform::SAT_ROLLOFF_LIMIT),
        saturation_knee: t
            .saturation_knee
            .filter(|m| *m != ColorSpaceTransform::SATURATION_KNEE),
        saturation_max: t
            .saturation_max
            .filter(|m| *m != ColorSpaceTransform::SATURATION_MAX),
        ..t.clone()
    })
}

pub fn node_checked(n: &Node) -> Result<Node> {
    let keys = keys_checked(n, n.tool.label(), plain_node_checked)?;
    Ok(Node {
        keys,
        ..plain_node_checked(n)?
    })
}

fn plain_node_checked(n: &Node) -> Result<Node> {
    within(n.blend, (0.0, 1.0), "a node's blend is from 0 to 1")?;
    if n.multiply_by_mask && !n.tool.multiplies() {
        return Err(Error::invalid(format!(
            "{} ({}) has no multiply_by_mask: only a tool takes it",
            n.name,
            n.tool.label()
        )));
    }
    if !n.place.iter().all(|v| v.is_finite()) {
        return Err(Error::invalid("a node's place is two finite numbers"));
    }
    let picture_mask = n.mask_channel.is_some() || n.mask_range.is_some() || n.mask_clip.is_some();
    if picture_mask && !n.tool.takes_picture_mask() {
        return Err(Error::invalid(format!(
            "{} ({}) has no mask_channel, mask_range or mask_clip: only a tool takes them",
            n.name,
            n.tool.label()
        )));
    }
    for v in n.mask_range.into_iter().flatten() {
        within(
            Some(v),
            Node::MASK_RANGES,
            "a mask range is from -1000000 to 1000000",
        )?;
    }
    if n.mask_range.is_some_and(|[low, high]| low > high) {
        return Err(Error::invalid(
            "the low of a mask range is at most its high",
        ));
    }
    let tool = match &n.tool {
        Tool::Blur(b) => Tool::Blur(blur_checked(b)?),
        Tool::Effect(kind) => Tool::Effect(kind_checked(kind)?),
        Tool::Ellipse(m) => Tool::Ellipse(mask_checked(m, "ellipse")?),
        Tool::Rectangle(m) => Tool::Rectangle(mask_checked(m, "rectangle")?),
        Tool::Polygon(m) => Tool::Polygon(mask_checked(m, "polygon")?),
        Tool::Bitmap(b) => Tool::Bitmap(bitmap_checked(b)?),
        Tool::Tracker(t) => Tool::Tracker(tracker_checked(t)?),
        Tool::Merge(m) => Tool::Merge(merge_checked(m)?),
        Tool::TextPlus(t) => Tool::TextPlus(Box::new(text_checked(t)?)),
        Tool::Background(b) => Tool::Background(background_checked(b)?),
        Tool::FastNoise(f) => Tool::FastNoise(noise_checked(f)?),
        Tool::Plasma(p) => Tool::Plasma(plasma_checked(p)?),
        Tool::Mandelbrot(m) => Tool::Mandelbrot(mandelbrot_checked(m)?),
        Tool::DaySky(s) => Tool::DaySky(sky_checked(s)?),
        t => t.clone(),
    };
    Ok(Node {
        tool,
        blend: n.blend.filter(|v| *v != 1.0),
        mask_channel: n.mask_channel.filter(|c| *c != MaskChannel::default()),
        mask_range: n.mask_range.filter(|r| *r != Node::MASK_RANGE),
        mask_clip: n.mask_clip.filter(|c| *c != [true; 2]),
        ..n.clone()
    })
}

fn colors_checked(colors: impl IntoIterator<Item = [f64; 4]>, why: &str) -> Result<()> {
    for v in colors.into_iter().flatten() {
        within(Some(v), Background::COLORS, why)?;
    }
    Ok(())
}

fn stops_checked(stops: &[GradientStop]) -> Result<Vec<GradientStop>> {
    let (fewest, most) = Background::STOPS;
    if !stops.is_empty() && !(fewest..=most).contains(&stops.len()) {
        return Err(Error::invalid("a gradient has from 2 to 64 stops"));
    }
    for s in stops {
        within(
            Some(s.position),
            (0.0, 1.0),
            "a gradient stop's position is from 0 to 1",
        )?;
    }
    let why = "a gradient stop's color is four numbers, each from -1000000 to 1000000";
    colors_checked(stops.iter().map(|s| s.color), why)?;
    let mut sorted = stops.to_vec();
    sorted.sort_by(|a, b| a.position.total_cmp(&b.position));
    Ok(match sorted[..] == Background::STOPS_USUAL {
        true => Vec::new(),
        false => sorted,
    })
}

fn stop_keys_checked(keys: &[GradientKey]) -> Result<Vec<GradientKey>> {
    if keys.windows(2).any(|w| w[0].frame >= w[1].frame) {
        return Err(Error::invalid(
            "gradient keyframes out of order or on one frame",
        ));
    }
    let (fewest, most) = Background::STOPS;
    let why = "a gradient stop's color is four numbers, each from -1000000 to 1000000";
    let mut out = Vec::with_capacity(keys.len());
    for k in keys {
        if !(fewest..=most).contains(&k.stops.len()) {
            return Err(Error::invalid("a gradient has from 2 to 64 stops"));
        }
        for s in &k.stops {
            within(
                Some(s.position),
                (0.0, 1.0),
                "a gradient stop's position is from 0 to 1",
            )?;
        }
        colors_checked(k.stops.iter().map(|s| s.color), why)?;
        let mut sorted = k.stops.clone();
        sorted.sort_by(|a, b| a.position.total_cmp(&b.position));
        out.push(GradientKey {
            frame: k.frame,
            stops: sorted,
            ease: k.ease.filter(|e| !e.is_linear()),
        });
    }
    Ok(out)
}

fn bitmap_checked(b: &BitmapMask) -> Result<BitmapMask> {
    within(b.level, Mask::LEVELS, "a bitmap's level is from 0 to 1")?;
    within(
        b.soft_edge,
        Mask::SOFT_EDGES,
        "a bitmap's soft edge is from 0 to 1",
    )?;
    if b.passes
        .is_some_and(|n| !(1..=Blur::MOST_PASSES).contains(&n))
    {
        return Err(Error::invalid("a bitmap's passes are from 1 to 64"));
    }
    for v in b.range.into_iter().flatten() {
        within(
            Some(v),
            Node::MASK_RANGES,
            "a bitmap's range is from -1000000 to 1000000",
        )?;
    }
    if b.clipping == Some(BlurClipping::Domain) {
        return Err(Error::invalid("a bitmap's clipping is none or frame"));
    }
    Ok(BitmapMask {
        level: b.level.filter(|v| *v != Mask::LEVEL),
        soft_edge: b.soft_edge.filter(|v| *v != 0.0),
        filter: b.filter.filter(|f| *f != BlurFilter::default()),
        passes: b.passes.filter(|v| *v != Blur::PASSES),
        paint_mode: b.paint_mode.filter(|m| *m != PaintMode::default()),
        invert: b.invert,
        channel: b.channel.filter(|c| *c != MaskChannel::default()),
        range: b.range.filter(|r| *r != Node::MASK_RANGE),
        clip: b.clip.filter(|c| *c != [true; 2]),
        clipping: b.clipping.filter(|c| *c != BlurClipping::None),
    })
}

fn image_checked(image: &ImageFormat) -> Result<ImageFormat> {
    let (least, largest) = ImageFormat::PIXELS;
    for v in [image.width, image.height].into_iter().flatten() {
        if !(least..=largest).contains(&v) {
            return Err(Error::invalid(
                "a picture is from 1 to 32768 pixels wide and high",
            ));
        }
    }
    for v in image.pixel_aspect.into_iter().flatten() {
        within(
            Some(v),
            ImageFormat::PIXEL_ASPECTS,
            "a pixel aspect is two numbers from 0.01 to 100",
        )?;
    }
    if let (Some(lo), Some(hi)) = (image.global_in, image.global_out)
        && lo > hi
    {
        return Err(Error::invalid("global_in is at most global_out"));
    }
    Ok(ImageFormat {
        auto_resolution: image.auto_resolution,
        width: image.width,
        height: image.height,
        pixel_aspect: image
            .pixel_aspect
            .filter(|a| *a != ImageFormat::PIXEL_ASPECT),
        process_mode: image.process_mode.filter(|m| *m != ProcessMode::default()),
        depth: image.depth.filter(|d| *d != ImageDepth::default()),
        global_in: image.global_in,
        global_out: image.global_out,
        color_space: image
            .color_space
            .filter(|c| *c != ImageColorSpace::default()),
        remove_curve: image.remove_curve,
    })
}

fn background_checked(b: &Background) -> Result<Background> {
    let why = "a background's color is four numbers, each from -1000000 to 1000000";
    colors_checked(Corner::ALL.into_iter().filter_map(|c| b.corner(c)), why)?;
    for v in [b.start, b.end].into_iter().flatten().flatten() {
        let why = "a gradient's start and end are two fractions, each from -10 to 10";
        within(Some(v), Mask::PLACES, why)?;
    }
    let stops = stops_checked(&b.stops)?;
    let stop_keys = stop_keys_checked(&b.stop_keys)?;
    within(
        b.offset,
        Background::OFFSETS,
        "a gradient's offset is from -1000000 to 1000000",
    )?;
    let image = image_checked(&b.image)?;
    let usual = |c: Corner| b.corner(c).filter(|v| *v != Background::COLOR);
    Ok(Background {
        fill: b.fill.filter(|f| *f != BackgroundFill::default()),
        top_left: usual(Corner::TopLeft),
        top_right: usual(Corner::TopRight),
        bottom_left: usual(Corner::BottomLeft),
        bottom_right: usual(Corner::BottomRight),
        gradient_type: b.gradient_type.filter(|t| *t != GradientType::default()),
        start: b.start.filter(|p| *p != Background::START),
        end: b.end.filter(|p| *p != Background::END),
        stops,
        stop_keys,
        interpolation_space: b
            .interpolation_space
            .filter(|s| *s != InterpolationSpace::default()),
        offset: b.offset.filter(|v| *v != 0.0),
        repeat: b.repeat.filter(|r| *r != GradientRepeat::default()),
        sub_pixel: b.sub_pixel.filter(|s| *s != SubPixel::default()),
        image,
    })
}

fn noise_checked(f: &FastNoise) -> Result<FastNoise> {
    for v in f.center.into_iter().flatten() {
        let why = "a fast noise's center is two fractions, each from -10 to 10";
        within(Some(v), Mask::PLACES, why)?;
    }
    within(
        f.detail,
        FastNoise::DETAILS,
        "a fast noise's detail is from 0 to 10",
    )?;
    for v in [f.brightness, f.contrast] {
        let why = "a fast noise's brightness and contrast are from -1000 to 1000";
        within(v, FastNoise::LEVELS, why)?;
    }
    for v in [f.scale, f.y_scale] {
        within(
            v,
            FastNoise::SCALES,
            "a fast noise's scale is from 0 to 1000000",
        )?;
    }
    within(
        f.angle,
        FastNoise::TURNS,
        "a fast noise's angle is from -1000000 to 1000000",
    )?;
    for v in [f.seethe, f.seethe_rate] {
        let why = "a fast noise's seethe and seethe rate are from -1000000 to 1000000";
        within(v, FastNoise::SEETHES, why)?;
    }
    let why = "a fast noise's color is four numbers, each from -1000000 to 1000000";
    colors_checked([f.color1, f.color2].into_iter().flatten(), why)?;
    let stops = stops_checked(&f.stops)?;
    let stop_keys = stop_keys_checked(&f.stop_keys)?;
    within(
        f.offset,
        Background::OFFSETS,
        "a gradient's offset is from -1000000 to 1000000",
    )?;
    let image = image_checked(&f.image)?;
    Ok(FastNoise {
        center: f.center.filter(|p| *p != Mask::MIDDLE),
        detail: f.detail.filter(|v| *v != FastNoise::DETAIL),
        brightness: f.brightness.filter(|v| *v != 0.0),
        contrast: f.contrast.filter(|v| *v != FastNoise::CONTRAST),
        scale: f.scale.filter(|v| *v != FastNoise::SCALE),
        y_scale: f.y_scale.filter(|v| *v != FastNoise::SCALE),
        angle: f.angle.filter(|v| *v != 0.0),
        seethe: f.seethe.filter(|v| *v != 0.0),
        seethe_rate: f.seethe_rate.filter(|v| *v != 0.0),
        coloring: f.coloring.filter(|c| *c != NoiseColoring::default()),
        color1: f.color1.filter(|c| *c != FastNoise::COLOR1),
        color2: f.color2.filter(|c| *c != FastNoise::COLOR2),
        stops,
        stop_keys,
        interpolation_space: f
            .interpolation_space
            .filter(|s| *s != InterpolationSpace::default()),
        offset: f.offset.filter(|v| *v != 0.0),
        repeat: f.repeat.filter(|r| *r != GradientRepeat::default()),
        sub_pixel: f.sub_pixel.filter(|s| *s != SubPixel::default()),
        image,
        ..f.clone()
    })
}

fn plasma_checked(p: &Plasma) -> Result<Plasma> {
    within(
        p.scale,
        Plasma::SCALES,
        "a plasma's scale is from 0 to 1000000",
    )?;
    for v in p.circles.iter().map(|c| c.scale) {
        within(
            v,
            Plasma::SCALES,
            "a plasma's circle scales are from 0 to 1000000",
        )?;
    }
    for v in p.circles.iter().filter_map(|c| c.center).flatten() {
        let why = "a plasma circle's center is two fractions, each from -10 to 10";
        within(Some(v), Mask::PLACES, why)?;
    }
    let phases = [
        p.phase,
        p.red_phase,
        p.green_phase,
        p.blue_phase,
        p.alpha_phase,
    ];
    for v in phases {
        let why = "a plasma's phases are from -1000000 to 1000000";
        within(v, Plasma::PHASES, why)?;
    }
    let image = image_checked(&p.image)?;
    let circles = std::array::from_fn(|i| {
        let c = p.circles[i];
        PlasmaCircle {
            shape: c.shape.filter(|s| *s != Plasma::usual_shape(i)),
            center: c.center.filter(|v| *v != Plasma::CENTERS[i]),
            scale: c.scale.filter(|v| *v != Plasma::SCALE),
        }
    });
    let [r, g, b, a] = Plasma::CHANNEL_PHASES;
    Ok(Plasma {
        scale: p.scale.filter(|v| *v != Plasma::SCALE),
        circle_operation: p
            .circle_operation
            .filter(|o| *o != PlasmaOperation::default()),
        circles,
        phase: p.phase.filter(|v| *v != 0.0),
        red_phase: p.red_phase.filter(|v| *v != r),
        green_phase: p.green_phase.filter(|v| *v != g),
        blue_phase: p.blue_phase.filter(|v| *v != b),
        alpha_phase: p.alpha_phase.filter(|v| *v != a),
        image,
    })
}

fn sky_checked(s: &DaySky) -> Result<DaySky> {
    let values = [
        (s.latitude, "latitude"),
        (s.longitude, "longitude"),
        (s.time, "time"),
        (s.turbidity, "turbidity"),
        (s.exposure, "exposure"),
        (s.horizon_brightness, "horizon brightness"),
        (s.horizon_luminance, "horizon luminance"),
        (s.circumsolar_intensity, "circumsolar intensity"),
        (s.circumsolar_width, "circumsolar width"),
        (s.backscattered_light, "backscattered light"),
    ];
    for (v, name) in values {
        let why = format!("a day sky's {name} is from 0 to 1000000");
        within(v, DaySky::VALUES, &why)?;
    }
    let (first, last) = DaySky::DAYS;
    if s.day.is_some_and(|d| !(first..=last).contains(&d)) {
        return Err(Error::invalid("a day sky's day is from 1 to 31"));
    }
    let (first, last) = DaySky::MONTHS;
    if s.month.is_some_and(|m| !(first..=last).contains(&m)) {
        return Err(Error::invalid("a day sky's month is from 1 to 12"));
    }
    let image = image_checked(&s.image)?;
    Ok(DaySky {
        latitude: s.latitude.filter(|v| *v != DaySky::LATITUDE),
        longitude: s.longitude.filter(|v| *v != DaySky::LONGITUDE),
        time: s.time.filter(|v| *v != DaySky::TIME),
        turbidity: s.turbidity.filter(|v| *v != DaySky::TURBIDITY),
        exposure: s.exposure.filter(|v| *v != DaySky::EXPOSURE),
        horizon_brightness: s.horizon_brightness.filter(|v| *v != DaySky::ONE),
        horizon_luminance: s.horizon_luminance.filter(|v| *v != DaySky::ONE),
        circumsolar_intensity: s.circumsolar_intensity.filter(|v| *v != DaySky::ONE),
        circumsolar_width: s.circumsolar_width.filter(|v| *v != DaySky::ONE),
        backscattered_light: s.backscattered_light.filter(|v| *v != DaySky::ONE),
        day: s.day.filter(|d| *d != 1),
        month: s.month.filter(|m| *m != 1),
        image,
        ..s.clone()
    })
}

fn mandelbrot_checked(m: &Mandelbrot) -> Result<Mandelbrot> {
    let ranges = [
        (
            m.x_position,
            Mandelbrot::X_POSITIONS,
            "x position is from -3 to 2",
        ),
        (
            m.y_position,
            Mandelbrot::Y_POSITIONS,
            "y position is from -2.1 to 2.1",
        ),
        (m.zoom, Mandelbrot::ZOOMS, "zoom is from 1 to 1000000"),
        (
            m.escape_limit,
            Mandelbrot::ESCAPE_LIMITS,
            "escape limit is from 2 to 1000000",
        ),
        (
            m.iterations,
            Mandelbrot::ITERATION_RANGE,
            "iterations are from 1 to 1000000",
        ),
        (
            m.rotation,
            Mandelbrot::TURNS,
            "rotation is from -1000000 to 1000000",
        ),
        (
            m.gradient_curve,
            Mandelbrot::CURVES,
            "gradient curve is from 0 to 1",
        ),
    ];
    for (v, range, why) in ranges {
        within(v, range, &format!("a mandelbrot's {why}"))?;
    }
    let colors = [
        m.red_repetitions,
        m.green_repetitions,
        m.blue_repetitions,
        m.alpha_repetitions,
        m.red_phase,
        m.green_phase,
        m.blue_phase,
        m.alpha_phase,
    ];
    for v in colors {
        let why = "a mandelbrot's repetitions and phases are from -1000000 to 1000000";
        within(v, Mandelbrot::REPEATS, why)?;
    }
    let image = image_checked(&m.image)?;
    let one = |v: Option<f64>| v.filter(|v| *v != 1.0);
    let zero = |v: Option<f64>| v.filter(|v| *v != 0.0);
    Ok(Mandelbrot {
        x_position: m.x_position.filter(|v| *v != Mandelbrot::X_POSITION),
        y_position: zero(m.y_position),
        zoom: one(m.zoom),
        escape_limit: m.escape_limit.filter(|v| *v != Mandelbrot::ESCAPE_LIMIT),
        iterations: m.iterations.filter(|v| *v != Mandelbrot::ITERATIONS),
        rotation: zero(m.rotation),
        gradient_method: m
            .gradient_method
            .filter(|g| *g != MandelbrotGradient::default()),
        gradient_curve: m.gradient_curve.filter(|v| *v != Mandelbrot::CURVE),
        red_repetitions: one(m.red_repetitions),
        green_repetitions: one(m.green_repetitions),
        blue_repetitions: one(m.blue_repetitions),
        alpha_repetitions: one(m.alpha_repetitions),
        red_phase: zero(m.red_phase),
        green_phase: zero(m.green_phase),
        blue_phase: zero(m.blue_phase),
        alpha_phase: zero(m.alpha_phase),
        image,
    })
}

fn blur_checked(b: &Blur) -> Result<Blur> {
    for v in [b.size, b.y_size] {
        within(v, Blur::SIZES, "a blur's size is from 0 to 1000000")?;
    }
    if b.passes
        .is_some_and(|n| !(1..=Blur::MOST_PASSES).contains(&n))
    {
        return Err(Error::invalid("a blur's passes are from 1 to 64"));
    }
    Ok(Blur {
        filter: b.filter.filter(|f| *f != BlurFilter::default()),
        size: b.size.filter(|v| *v != Blur::SIZE),
        y_size: b.y_size.filter(|v| *v != Blur::SIZE),
        passes: b.passes.filter(|v| *v != Blur::PASSES),
        clipping: b.clipping.filter(|c| *c != BlurClipping::default()),
        channels: b.channels.filter(|c| *c != Blur::ALL),
        ..b.clone()
    })
}

fn merge_checked(m: &Merge) -> Result<Merge> {
    for v in m.center.into_iter().flatten() {
        let why = "a merge's center is two fractions, each from -10 to 10";
        within(Some(v), Mask::PLACES, why)?;
    }
    within(m.size, Mask::SIZES, "a merge's size is from 0 to 1000000")?;
    within(
        m.angle,
        Mask::TURNS,
        "a merge's angle is from -1000000 to 1000000 degrees",
    )?;
    let slides = [
        ("subtractive/additive", m.subtractive_additive),
        ("alpha gain", m.alpha_gain),
        ("burn in", m.burn_in),
        (
            "background subtractive/additive",
            m.background_subtractive_additive,
        ),
    ];
    for (what, v) in slides {
        within(
            v,
            Merge::SLIDES,
            &format!("a merge's {what} is from 0 to 1"),
        )?;
    }
    let (lo, hi) = Merge::REFERENCES;
    for (what, v) in [("width", m.reference_width), ("height", m.reference_height)] {
        within(
            v,
            Merge::REFERENCES,
            &format!("a merge's reference {what} is from {lo} to {hi}"),
        )?;
    }
    let (lo, hi) = Merge::Z_OFFSETS;
    within(
        m.foreground_z_offset,
        Merge::Z_OFFSETS,
        &format!("a merge's foreground z offset is from {lo} to {hi}"),
    )?;
    Ok(Merge {
        center: m.center.filter(|c| *c != Mask::MIDDLE),
        size: m.size.filter(|v| *v != Merge::SIZE),
        angle: m.angle.filter(|v| *v != 0.0),
        edges: m.edges.filter(|e| *e != MergeEdges::default()),
        filter_method: m.filter_method.filter(|f| *f != FilterMethod::default()),
        window_method: m.window_method.filter(|w| *w != WindowMethod::default()),
        apply_mode: m.apply_mode.filter(|a| *a != ApplyMode::default()),
        operator: m.operator.filter(|o| *o != MergeOperator::default()),
        subtractive_additive: m.subtractive_additive.filter(|v| *v != 1.0),
        alpha_gain: m.alpha_gain.filter(|v| *v != 1.0),
        burn_in: m.burn_in.filter(|v| *v != 0.0),
        clamp_coverage: m.clamp_coverage.filter(|on| !*on),
        reference_width: m.reference_width.filter(|v| *v != 1.0),
        reference_height: m.reference_height.filter(|v| *v != 1.0),
        foreground_z_offset: m.foreground_z_offset.filter(|v| *v != 0.0),
        background_subtractive_additive: m.background_subtractive_additive.filter(|v| *v != 1.0),
        ..m.clone()
    })
}

fn text_checked(t: &TextPlus) -> Result<TextPlus> {
    for v in t.center.into_iter().flatten() {
        let why = "a text's center is two fractions, each from -1000000 to 1000000";
        within(Some(v), TextPlus::VALUES, why)?;
    }
    within(t.size, Mask::SIZES, "a text's size is from 0 to 1000000")?;
    let values = [
        ("tracking", t.tracking),
        ("line spacing", t.line_spacing),
        ("vertical anchor", t.vertical_anchor),
        ("horizontal anchor", t.horizontal_anchor),
        ("vertical justify", t.vertical_justify),
        ("horizontal justify", t.horizontal_justify),
        ("layout size", t.layout_size),
        ("position on path", t.position_on_path),
        ("word spacing", t.word_spacing),
        ("center z", t.center_z),
        ("perspective", t.perspective),
    ];
    for (what, v) in values {
        let why = format!("a text's {what} is from -1000000 to 1000000");
        within(v, TextPlus::VALUES, &why)?;
    }
    let most = Mask::POINTS_KEPT;
    if t.path.len() > most {
        return Err(Error::invalid(format!(
            "a text's path has at most {most} points, not {}",
            t.path.len()
        )));
    }
    for v in t.path.iter().flatten().flatten() {
        let why = "a text's path points are from -1000000 to 1000000";
        within(Some(*v), TextPlus::VALUES, why)?;
    }
    if t.tabs.len() > TextPlus::TABS {
        return Err(Error::invalid(format!(
            "a text has at most {} tab stops, not {}",
            TextPlus::TABS,
            t.tabs.len()
        )));
    }
    for tab in &t.tabs {
        let why = "a text's tab stop position is from -1000000 to 1000000";
        within(Some(tab.position), TextPlus::VALUES, why)?;
    }
    for (what, c) in [
        ("character", &t.character),
        ("word", &t.word),
        ("line", &t.line),
    ] {
        let why = format!("a text's {what} angles are from -1000000 to 1000000 degrees");
        for v in [c.angle, c.x_rotation, c.y_rotation] {
            within(v, Mask::TURNS, &why)?;
        }
        let parts = [c.pivot_z, c.shear_x, c.shear_y, c.size_x, c.size_y];
        for v in c.pivot.into_iter().flatten().map(Some).chain(parts) {
            let why =
                format!("a text's {what} pivot, shears and sizes are from -1000000 to 1000000");
            within(v, TextPlus::VALUES, &why)?;
        }
    }
    for (what, v) in [("width", t.width), ("height", t.height)] {
        let why = format!("a text's {what} is from 0 to 1000000");
        within(v, Mask::SIZES, &why)?;
    }
    for v in [t.angle, t.x_rotation, t.y_rotation] {
        within(
            v,
            Mask::TURNS,
            "a text's angles are from -1000000 to 1000000 degrees",
        )?;
    }
    let mut shading = Vec::new();
    for s in &t.shading {
        let s = shading_checked(s)?;
        if !s.plain() {
            shading.push(s);
        }
    }
    shading.sort_by_key(|s| s.element);
    if shading.windows(2).any(|w| w[0].element == w[1].element) {
        return Err(Error::invalid("a text has one of each shading element"));
    }
    let tabs: Vec<TabStop> = t
        .tabs
        .iter()
        .map(|tab| TabStop {
            position: if tab.position == 0.0 {
                0.0
            } else {
                tab.position
            },
            alignment: tab.alignment,
        })
        .collect();
    let named = |n: &Option<String>| n.clone().filter(|n| !n.trim().is_empty());
    let modifiers = modifiers_checked(&t.modifiers)?;
    Ok(TextPlus {
        font: named(&t.font),
        style: named(&t.style).filter(|s| s != TextPlus::STYLE),
        size: t.size.filter(|v| *v != TextPlus::SIZE),
        tabs,
        shading,
        modifiers,
        comp_name: None,
        comp_fps: None,
        resolved_text: None,
        resolved_chars: Vec::new(),
        tracking: t.tracking.filter(|v| *v != 1.0),
        line_spacing: t.line_spacing.filter(|v| *v != 1.0),
        vertical_anchor: t.vertical_anchor.filter(|v| *v != 0.0),
        horizontal_anchor: t.horizontal_anchor.filter(|v| *v != 0.0),
        vertical_justify: t.vertical_justify.filter(|v| *v != 0.0),
        horizontal_justify: t.horizontal_justify.filter(|v| *v != 0.0),
        layout_type: t.layout_type.filter(|l| *l != TextLayout::Point),
        width: t.width.filter(|v| *v != TextPlus::BOX),
        height: t.height.filter(|v| *v != TextPlus::BOX),
        wrap_to_box: t.wrap_to_box.filter(|on| !on),
        fit_characters: t.fit_characters.filter(|f| *f != FitCharacters::Spacing),
        center: t.center.filter(|c| *c != Mask::MIDDLE),
        layout_size: t.layout_size.filter(|v| *v != 1.0),
        position_on_path: t.position_on_path.filter(|v| *v != TextPlus::ALONG),
        word_spacing: t.word_spacing.filter(|v| *v != 1.0),
        x_rotation: t.x_rotation.filter(|v| *v != 0.0),
        y_rotation: t.y_rotation.filter(|v| *v != 0.0),
        rotation_order: t.rotation_order.filter(|o| *o != RotationOrder::Xyz),
        sort_by: t.sort_by.filter(|s| *s != SortBy::Priority),
        center_z: t.center_z.filter(|v| *v != 0.0),
        perspective: t.perspective.filter(|v| *v != 1.0),
        character: t.character.plain(),
        word: t.word.plain(),
        line: t.line.plain(),
        angle: t.angle.filter(|v| *v != 0.0),
        ..t.clone()
    })
}

fn shading_checked(s: &ShadingElement) -> Result<ShadingElement> {
    let keys = keys_checked(s, "shading element", plain_shading_checked)?;
    Ok(ShadingElement {
        keys,
        ..plain_shading_checked(s)?
    })
}

fn plain_shading_checked(s: &ShadingElement) -> Result<ShadingElement> {
    if !(1..=ShadingElement::ELEMENTS).contains(&s.element) {
        return Err(Error::invalid("a text's shading elements are 1 to 8"));
    }
    for v in s.color.into_iter().flatten() {
        let why = "a shading element's color is from -1000000 to 1000000";
        within(Some(v), ShadingElement::COLORS, why)?;
    }
    let why = "a shading element's opacity is from 0 to 1";
    within(s.opacity, ShadingElement::OPACITIES, why)?;
    for (what, v) in [("glow", s.softness_glow), ("blend", s.softness_blend)] {
        let why = format!("a shading element's softness {what} is from 0 to 1");
        within(v, ShadingElement::PARTS, &why)?;
    }
    let amounts = [
        ("thickness", s.thickness),
        ("round", s.round),
        ("softness x", s.softness_x),
        ("softness y", s.softness_y),
    ];
    for (what, v) in amounts {
        let why = format!("a shading element's {what} is from 0 to 1000000");
        within(v, ShadingElement::AMOUNTS, &why)?;
    }
    let [x, y] = s.offset.map_or([None; 2], |o| o.map(Some));
    let shifts = [
        ("extend horizontal", s.extend_horizontal),
        ("extend vertical", s.extend_vertical),
        ("priority", s.priority),
        ("offset", x),
        ("offset", y),
        ("offset z", s.offset_z),
        ("mapping size", s.mapping_size),
        ("mapping aspect", s.mapping_aspect),
    ];
    for (what, v) in shifts {
        let why = format!("a shading element's {what} is from -1000000 to 1000000");
        within(v, ShadingElement::SHIFTS, &why)?;
    }
    let c = &s.transform;
    let why = "a shading element's angles are from -1000000 to 1000000 degrees";
    for v in [c.angle, c.x_rotation, c.y_rotation, s.mapping_angle] {
        within(v, Mask::TURNS, why)?;
    }
    let parts = [c.pivot_z, c.shear_x, c.shear_y, c.size_x, c.size_y];
    for v in c.pivot.into_iter().flatten().map(Some).chain(parts) {
        let why = "a shading element's pivot, shears and sizes are from -1000000 to 1000000";
        within(v, ShadingElement::SHIFTS, why)?;
    }
    let (lo, hi) = ShadingElement::CLIP_OFFSETS;
    if s.clip_offset.is_some_and(|v| !(lo..=hi).contains(&v)) {
        return Err(Error::invalid(
            "a shading element's clip offset is from -1000000 to 1000000",
        ));
    }
    let usual = ShadingElement::new(s.element);
    Ok(ShadingElement {
        enabled: s.enabled.filter(|on| *on != usual.on()),
        name: (s.name.clone()).filter(|n| !n.trim().is_empty() && *n != usual.usual_name()),
        appearance: s.appearance.filter(|a| *a != usual.look()),
        color: s.color.filter(|c| *c != usual.ink()),
        opacity: s.opacity.filter(|v| *v != 1.0),
        thickness: s.thickness.filter(|v| *v != ShadingElement::THICKNESS),
        join_style: s.join_style.filter(|j| *j != usual.join()),
        border_level: s.border_level.filter(|l| *l != usual.reach()),
        extend_horizontal: s.extend_horizontal.filter(|v| *v != 0.0),
        extend_vertical: s.extend_vertical.filter(|v| *v != 0.0),
        round: s.round.filter(|v| *v != 0.0),
        softness_x: s.softness_x.filter(|v| *v != usual.usual_soft()),
        softness_y: s.softness_y.filter(|v| *v != usual.usual_soft()),
        softness_glow: s.softness_glow.filter(|v| *v != 0.0),
        softness_blend: s.softness_blend.filter(|v| *v != 1.0),
        offset: s.offset.filter(|o| *o != usual.usual_shift()),
        offset_z: s.offset_z.filter(|v| *v != 0.0),
        color_type: s.color_type.filter(|c| *c != ColorType::Solid),
        stops: stops_checked(&s.stops)?,
        mapping_level: s.mapping_level.filter(|l| *l != MappingLevel::Character),
        mapping_angle: s.mapping_angle.filter(|v| *v != 0.0),
        mapping_size: s.mapping_size.filter(|v| *v != 1.0),
        mapping_aspect: s.mapping_aspect.filter(|v| *v != 1.0),
        shading_mapping: s
            .shading_mapping
            .filter(|m| *m != ShadingMapping::default()),
        image_sampling: s.image_sampling.filter(|v| *v != ImageSampling::default()),
        image_edges: s.image_edges.filter(|e| *e != ImageEdges::default()),
        image_source: s.image_source.filter(|v| *v != ImageSource::default()),
        image_file: s.image_file.clone().filter(|p| !p.trim().is_empty()),
        clip_offset: s.clip_offset.filter(|v| *v != 0),
        clip_extend: s.clip_extend.filter(|v| *v != ClipExtend::default()),
        brush: s.brush.filter(|v| *v != BrushImage::default()),
        transform: TextTransform {
            rotation_order: None,
            ..s.transform.plain()
        },
        priority: s.priority.filter(|v| *v != usual.usual_rank()),
        timeline_colors: crate::model::TimelineSpace::Sdr,
        ..s.clone()
    })
}

fn transform_values_checked(what: &str, c: &TextTransform) -> Result<()> {
    let why = format!("{what} angles are from -1000000 to 1000000 degrees");
    for v in [c.angle, c.x_rotation, c.y_rotation] {
        within(v, Mask::TURNS, &why)?;
    }
    let parts = [c.pivot_z, c.shear_x, c.shear_y, c.size_x, c.size_y];
    for v in c.pivot.into_iter().flatten().map(Some).chain(parts) {
        let why = format!("{what} pivot, shears and sizes are from -1000000 to 1000000");
        within(v, TextPlus::VALUES, &why)?;
    }
    Ok(())
}

fn char_shading_checked(s: &CharacterShading) -> Result<CharacterShading> {
    if !(1..=ShadingElement::ELEMENTS).contains(&s.element) {
        return Err(Error::invalid("a text's shading elements are 1 to 8"));
    }
    for v in s.color.into_iter().flatten() {
        within(
            Some(v),
            ShadingElement::COLORS,
            "a shading override's color is from -1000000 to 1000000",
        )?;
    }
    within(
        s.opacity,
        ShadingElement::OPACITIES,
        "a shading override's opacity is from 0 to 1",
    )?;
    for (what, v) in [("glow", s.softness_glow), ("blend", s.softness_blend)] {
        let why = format!("a shading override's softness {what} is from 0 to 1");
        within(v, ShadingElement::PARTS, &why)?;
    }
    for (what, v) in [
        ("thickness", s.thickness),
        ("round", s.round),
        ("softness x", s.softness_x),
        ("softness y", s.softness_y),
    ] {
        let why = format!("a shading override's {what} is from 0 to 1000000");
        within(v, ShadingElement::AMOUNTS, &why)?;
    }
    let [ox, oy] = s.offset.map_or([None; 2], |o| o.map(Some));
    for (what, v) in [
        ("extend horizontal", s.extend_horizontal),
        ("extend vertical", s.extend_vertical),
        ("priority", s.priority),
        ("offset", ox),
        ("offset", oy),
        ("offset z", s.offset_z),
        ("mapping size", s.mapping_size),
        ("mapping aspect", s.mapping_aspect),
    ] {
        let why = format!("a shading override's {what} is from -1000000 to 1000000");
        within(v, ShadingElement::SHIFTS, &why)?;
    }
    within(
        s.mapping_angle,
        Mask::TURNS,
        "a shading override's mapping angle is from -1000000 to 1000000 degrees",
    )?;
    transform_values_checked("a shading override's", &s.transform)?;
    Ok(s.clone())
}

fn char_styles_checked(styles: &[CharacterStyle]) -> Result<Vec<CharacterStyle>> {
    let mut cleaned = Vec::with_capacity(styles.len());
    for s in styles {
        if s.start >= s.end {
            return Err(Error::invalid(
                "a character style range needs start less than end",
            ));
        }
        within(
            s.size,
            Mask::SIZES,
            "a character style's size is from 0 to 1000000",
        )?;
        within(
            s.tracking,
            TextPlus::VALUES,
            "a character style's tracking is from -1000000 to 1000000",
        )?;
        for v in s.offset.into_iter().flatten() {
            within(
                Some(v),
                TextPlus::VALUES,
                "a character style's offset is from -1000000 to 1000000",
            )?;
        }
        within(
            s.offset_z,
            TextPlus::VALUES,
            "a character style's offset z is from -1000000 to 1000000",
        )?;
        transform_values_checked("a character style's", &s.transform)?;
        let mut shading = Vec::new();
        for sh in &s.shading {
            let checked = char_shading_checked(sh)?;
            if !checked.is_empty() {
                shading.push(checked);
            }
        }
        shading.sort_by_key(|x| x.element);
        if shading.windows(2).any(|w| w[0].element == w[1].element) {
            return Err(Error::invalid(
                "a character style has one override per shading element",
            ));
        }
        let named = |n: &Option<String>| n.clone().filter(|x| !x.trim().is_empty());
        cleaned.push(CharacterStyle {
            font: named(&s.font),
            style: named(&s.style),
            shading,
            ..s.clone()
        });
    }
    let normalized = crate::text_modifiers::normalize_styles(&cleaned);
    if normalized.len() > CharacterLevelStyling::MAX_STYLES {
        return Err(Error::invalid(format!(
            "character level styling keeps at most {} ranges",
            CharacterLevelStyling::MAX_STYLES
        )));
    }
    Ok(normalized)
}

fn cls_checked(cls: &CharacterLevelStyling) -> Result<CharacterLevelStyling> {
    let styles = char_styles_checked(&cls.styles)?;
    if cls.style_keys.windows(2).any(|w| w[0].frame >= w[1].frame) {
        return Err(Error::invalid(
            "character style keyframes out of order or on one frame",
        ));
    }
    let mut style_keys = Vec::with_capacity(cls.style_keys.len());
    for k in &cls.style_keys {
        style_keys.push(CharacterStyleKey {
            frame: k.frame,
            styles: char_styles_checked(&k.styles)?,
        });
    }
    Ok(CharacterLevelStyling { styles, style_keys })
}

fn plain_follower_checked(f: &FollowerModifier) -> Result<FollowerModifier> {
    for (what, idx) in [
        ("first character", f.first_character),
        ("last character", f.last_character),
    ] {
        if idx.is_some_and(|i| i > FollowerModifier::INDEX_MAX) {
            return Err(Error::invalid(format!(
                "a follower's {what} is from 0 to {}",
                FollowerModifier::INDEX_MAX
            )));
        }
    }
    within(
        f.delay,
        TextPlus::VALUES,
        "a follower's delay is from -1000000 to 1000000",
    )?;
    if f.manual_delays.len() > FollowerModifier::MAX_MANUAL_DELAYS {
        return Err(Error::invalid(format!(
            "a follower has at most {} manual delays",
            FollowerModifier::MAX_MANUAL_DELAYS
        )));
    }
    for &d in &f.manual_delays {
        within(
            Some(d),
            TextPlus::VALUES,
            "a follower's manual delay is from -1000000 to 1000000",
        )?;
    }
    within(
        f.size,
        Mask::SIZES,
        "a follower's size is from 0 to 1000000",
    )?;
    for (what, v) in [
        ("tracking", f.tracking),
        ("line spacing", f.line_spacing),
        ("vertical anchor", f.vertical_anchor),
        ("horizontal anchor", f.horizontal_anchor),
        ("word spacing", f.word_spacing),
        ("character offset z", f.character_offset_z),
    ] {
        let why = format!("a follower's {what} is from -1000000 to 1000000");
        within(v, TextPlus::VALUES, &why)?;
    }
    for v in f.character_offset.into_iter().flatten() {
        within(
            Some(v),
            TextPlus::VALUES,
            "a follower's character offset is from -1000000 to 1000000",
        )?;
    }
    for (what, c) in [
        ("a follower's character", &f.character),
        ("a follower's word", &f.word),
        ("a follower's line", &f.line),
    ] {
        transform_values_checked(what, c)?;
    }
    let mut shading = Vec::new();
    for s in &f.shading {
        let checked = shading_checked(s)?;
        if !checked.plain() {
            shading.push(checked);
        }
    }
    shading.sort_by_key(|s| s.element);
    if shading.windows(2).any(|w| w[0].element == w[1].element) {
        return Err(Error::invalid("a follower has one of each shading element"));
    }
    Ok(FollowerModifier {
        range: f.range.filter(|r| *r != FollowerRange::default()),
        first_character: f
            .first_character
            .filter(|v| *v != FollowerModifier::FIRST_USUAL),
        last_character: f
            .last_character
            .filter(|v| *v != FollowerModifier::LAST_USUAL),
        order: f.order.filter(|o| *o != FollowerOrder::default()),
        delay_type: f.delay_type.filter(|d| *d != FollowerDelayType::default()),
        delay: f.delay.filter(|v| *v != 0.0),
        manual_delays: f.manual_delays.clone(),
        size: f.size.filter(|v| *v != TextPlus::SIZE),
        tracking: f.tracking.filter(|v| *v != 1.0),
        line_spacing: f.line_spacing.filter(|v| *v != 1.0),
        vertical_anchor: f.vertical_anchor.filter(|v| *v != 0.0),
        horizontal_anchor: f.horizontal_anchor.filter(|v| *v != 0.0),
        word_spacing: f.word_spacing.filter(|v| *v != 1.0),
        character_offset: f.character_offset.filter(|v| *v != [0.0, 0.0]),
        character_offset_z: f.character_offset_z.filter(|v| *v != 0.0),
        character: f.character.plain(),
        word: f.word.plain(),
        line: f.line.plain(),
        shading,
        keys: f.keys.clone(),
    })
}

fn follower_checked(f: &FollowerModifier) -> Result<FollowerModifier> {
    let keys = keys_checked(f, "follower", plain_follower_checked)?;
    Ok(FollowerModifier {
        keys,
        ..plain_follower_checked(f)?
    })
}

fn plain_scramble_checked(ts: &TextScrambleModifier) -> Result<TextScrambleModifier> {
    within(
        ts.randomness,
        TextScrambleModifier::RANDOMNESSES,
        "a text scramble's randomness is from 0 to 1000000",
    )?;
    Ok(TextScrambleModifier {
        randomness: ts.randomness.filter(|v| *v != 0.0),
        substitute_chars: ts
            .substitute_chars
            .clone()
            .filter(|s| s != TextScrambleModifier::SUBSTITUTE_USUAL),
        ..ts.clone()
    })
}

fn scramble_checked(ts: &TextScrambleModifier) -> Result<TextScrambleModifier> {
    let keys = keys_checked(ts, "text scramble", plain_scramble_checked)?;
    Ok(TextScrambleModifier {
        keys,
        ..plain_scramble_checked(ts)?
    })
}

fn timer_checked(tt: &TextTimerModifier) -> Result<TextTimerModifier> {
    if tt.start_hrs.is_some_and(|h| h > 23) {
        return Err(Error::invalid(
            "a text timer's start hours are from 0 to 23",
        ));
    }
    if tt.start_mins.is_some_and(|m| m > 59) {
        return Err(Error::invalid(
            "a text timer's start minutes are from 0 to 59",
        ));
    }
    if tt.start_secs.is_some_and(|s| s > 59) {
        return Err(Error::invalid(
            "a text timer's start seconds are from 0 to 59",
        ));
    }
    let (lo, hi) = TextTimerModifier::START_FRAMES;
    if tt.start_frame.is_some_and(|f| !(lo..=hi).contains(&f)) {
        return Err(Error::invalid(
            "a text timer's start frame is from -1000000 to 1000000",
        ));
    }
    Ok(TextTimerModifier {
        mode: tt.mode.filter(|m| *m != TextTimerMode::default()),
        start_hrs: tt.start_hrs.filter(|v| *v != 0),
        start_mins: tt
            .start_mins
            .filter(|v| *v != TextTimerModifier::START_MINS_USUAL),
        start_secs: tt.start_secs.filter(|v| *v != 0),
        start_frame: tt.start_frame.filter(|v| *v != 0),
        ..tt.clone()
    })
}

fn time_code_checked(tc: &TimeCodeModifier) -> Result<TimeCodeModifier> {
    within(
        tc.start_offset,
        TimeCodeModifier::START_OFFSETS,
        "a time code's start offset is from -1000000 to 1000000000",
    )?;
    within(
        tc.fps,
        TimeCodeModifier::FPS_RANGE,
        "a time code's frames per second is from 1 to 1000",
    )?;
    let (lo, hi) = TimeCodeModifier::PAD_RANGE;
    if tc.pad_digits.is_some_and(|p| !(lo..=hi).contains(&p)) {
        return Err(Error::invalid("a time code's pad digits are from 1 to 8"));
    }
    Ok(TimeCodeModifier {
        start_offset: tc.start_offset.filter(|v| *v != 0.0),
        fps: tc.fps.filter(|v| *v != TimeCodeModifier::FPS_USUAL),
        pad_digits: tc.pad_digits.filter(|v| *v != TimeCodeModifier::PAD_USUAL),
        ..tc.clone()
    })
}

fn modifiers_checked(modifiers: &[TextModifier]) -> Result<Vec<TextModifier>> {
    if modifiers.len() > TextModifier::MAX {
        return Err(Error::invalid(format!(
            "a text has at most {} modifiers, not {}",
            TextModifier::MAX,
            modifiers.len()
        )));
    }
    modifiers
        .iter()
        .map(|m| {
            Ok(match m {
                TextModifier::CharacterLevelStyling(cls) => {
                    TextModifier::CharacterLevelStyling(Box::new(cls_checked(cls)?))
                }
                TextModifier::CompName => TextModifier::CompName,
                TextModifier::Follower(f) => TextModifier::Follower(Box::new(follower_checked(f)?)),
                TextModifier::TextScramble(ts) => TextModifier::TextScramble(scramble_checked(ts)?),
                TextModifier::TextTimer(tt) => TextModifier::TextTimer(timer_checked(tt)?),
                TextModifier::TimeCode(tc) => TextModifier::TimeCode(time_code_checked(tc)?),
            })
        })
        .collect()
}

fn tracker_checked(t: &Tracker) -> Result<Tracker> {
    if t.patterns.len() > Tracker::PATTERNS_KEPT {
        return Err(Error::invalid(format!(
            "a tracker has {} patterns at most",
            Tracker::PATTERNS_KEPT
        )));
    }
    let patterns = t.patterns.iter().map(pattern_checked);
    let patterns = patterns.collect::<Result<Vec<_>>>()?;
    within(
        t.subtractive_additive,
        Merge::SLIDES,
        "a tracker's subtractive/additive is from 0 to 1",
    )?;
    for v in t.pivot.into_iter().flatten() {
        let why = "a tracker's pivot is two fractions, each from -10 to 10";
        within(Some(v), Pattern::PLACES, why)?;
    }
    let why = "a tracker's custom time is from -1000000 to 1000000";
    within(t.custom_time, Tracker::TIMES, why)?;
    let why = "a tracker's fade frames are from 0 to 1000000";
    within(t.fade_frames, Tracker::FADES, why)?;
    if let Some(why) = t.find.as_ref().and_then(FindValues::problem) {
        return Err(Error::invalid(format!("a tracker's find values: {why}")));
    }
    let why = "a tracker's match tolerance is from 0 to 1";
    within(t.match_tolerance, (0.0, 1.0), why)?;
    if t.intermediate_points
        .is_some_and(|k| k > Tracker::MOST_POINTS)
    {
        return Err(Error::invalid(format!(
            "a tracker has {} intermediate points at most",
            Tracker::MOST_POINTS
        )));
    }
    if let Some(k) = t
        .pivot_tracker
        .filter(|k| *k == 0 || *k as usize > patterns.len())
    {
        return Err(Error::invalid(format!(
            "the tracker has no pattern {k} for its pivot"
        )));
    }
    if t.corners
        .into_iter()
        .flatten()
        .any(|k| k == 0 || k as usize > Tracker::PATTERNS_KEPT)
    {
        return Err(Error::invalid(format!(
            "a corner of a tracker is a pattern number from 1 to {}",
            Tracker::PATTERNS_KEPT
        )));
    }
    Ok(Tracker {
        patterns,
        operation: t.operation.filter(|o| *o != TrackerOperation::default()),
        mapping_type: t.mapping_type.filter(|m| *m != MappingType::default()),
        corners: t.corners.filter(|c| *c != Tracker::CORNER_PATTERNS),
        merge: t.merge.filter(|m| *m != TrackerMerge::default()),
        edges: t.edges.filter(|e| *e != MergeEdges::default()),
        filter_method: t.filter_method.filter(|f| *f != FilterMethod::default()),
        window_method: t.window_method.filter(|w| *w != WindowMethod::default()),
        apply_mode: t.apply_mode.filter(|a| *a != ApplyMode::default()),
        operator: t.operator.filter(|o| *o != MergeOperator::default()),
        subtractive_additive: t.subtractive_additive.filter(|v| *v != 1.0),
        pivot_type: t.pivot_type.filter(|p| *p != PivotType::default()),
        pivot_tracker: t.pivot_tracker.filter(|k| *k != 1),
        pivot: t.pivot.filter(|p| *p != Tracker::PIVOT),
        reference_time: t.reference_time.filter(|r| *r != ReferenceTime::default()),
        custom_time: t.custom_time.filter(|v| *v != 0.0),
        intermediate_points: t.intermediate_points.filter(|k| *k != 0),
        fade_frames: t.fade_frames.filter(|v| *v != Tracker::FADE),
        adaptive_mode: t.adaptive_mode.filter(|a| *a != AdaptiveMode::default()),
        match_tolerance: t.match_tolerance.filter(|v| *v != Tracker::TOLERANCE),
        path_center: t.path_center.filter(|c| *c != PathCenter::default()),
        find: t.find.filter(|f| *f != FindValues::default()),
        made: t.made.filter(|m| *m as usize > t.patterns.len()),
        ..t.clone()
    })
}

fn pattern_checked(p: &Pattern) -> Result<Pattern> {
    let keys = keys_checked(p, "pattern", plain_pattern_checked)?;
    Ok(Pattern {
        keys,
        ..plain_pattern_checked(p)?
    })
}

fn plain_pattern_checked(p: &Pattern) -> Result<Pattern> {
    let name = p.name.trim().to_string();
    if name.is_empty() {
        return Err(Error::invalid("a pattern of a tracker has a name"));
    }
    for v in p.center.into_iter().flatten() {
        let why = "a pattern's center is two fractions, each from -10 to 10";
        within(Some(v), Pattern::PLACES, why)?;
    }
    for v in p.tracked_center.into_iter().flatten() {
        let why = "a pattern's tracked center is two fractions, each from -10 to 10";
        within(Some(v), Pattern::PLACES, why)?;
    }
    for v in p.offset.into_iter().flatten() {
        let why = "a pattern's offset is two fractions, each from -1000000 to 1000000";
        within(Some(v), Pattern::OFFSETS, why)?;
    }
    let why = "a pattern's width and height are from 0.001 to 0.5";
    within(p.width, Pattern::SIDES, why)?;
    within(p.height, Pattern::SIDES, why)?;
    let why = "a pattern's search width and height are from 0.001 to 1";
    within(p.search_width, Pattern::SEARCHES, why)?;
    within(p.search_height, Pattern::SEARCHES, why)?;
    let (lo, hi) = Pattern::SELECT_TIMES;
    if p.select_time.is_some_and(|f| !(lo..=hi).contains(&f)) {
        return Err(Error::invalid(
            "a pattern's select time is a frame from -1000000 to 1000000",
        ));
    }
    let path = p.path.as_ref();
    let problem = |m: &crate::model::MotionPath| {
        crate::motion::samples_problem(&m.samples).or_else(|| crate::motion::parts_problem(m))
    };
    if let Some(why) = path.and_then(problem) {
        return Err(Error::invalid(format!("{name}: {why}")));
    }
    Ok(Pattern {
        name,
        center: p.center.filter(|c| *c != Pattern::CENTER),
        width: p.width.filter(|v| *v != Pattern::WIDTH),
        height: p.height.filter(|v| *v != Pattern::HEIGHT),
        offset: p.offset.filter(|o| *o != [0.0, 0.0]),
        kind: p.kind.filter(|k| *k != PatternKind::default()),
        search_width: p.search_width.filter(|v| *v != Pattern::SEARCH),
        search_height: p.search_height.filter(|v| *v != Pattern::SEARCH),
        channel: p.channel.filter(|c| *c != PatternChannel::default()),
        select_time: p.select_time.filter(|f| *f != 0),
        tracked_center: p
            .tracked_center
            .filter(|c| p.path.is_none() && *c != p.middle()),
        ..p.clone()
    })
}

fn connect_checked(c: &Composition, n: &Node) -> Result<()> {
    let tracked = |t: &str| c.node(t).and_then(|x| x.tool.tracker()).is_some();
    let no_tracker = |t: &str| {
        Error::invalid(format!(
            "{} follows {t}, but the composition has no tracker {t}",
            n.name
        ))
    };
    if let Some(k) = &n.connect {
        center_connect_checked(c, n, k)?;
        if !tracked(&k.tracker) {
            return Err(no_tracker(&k.tracker));
        }
    }
    if !n.connect_numbers.is_empty() && n.tool.tracker().is_some() {
        return Err(Error::invalid(format!(
            "{} is a tracker: its numbers follow no tracker",
            n.name
        )));
    }
    for (i, k) in n.connect_numbers.iter().enumerate() {
        let what = k.value.name();
        if k.value.pair() || k.value.switch() || !n.takes(k.value) {
            return Err(Error::invalid(format!(
                "{} ({}) has no number {what} to follow a tracker",
                n.name,
                n.tool.label()
            )));
        }
        if let Tool::Merge(m) = &n.tool
            && m.locks(k.value)
        {
            return Err(Error::invalid(format!(
                "{}'s {what} is the size of the picture while auto_resolution is on",
                n.name
            )));
        }
        if n.connect_numbers[..i].iter().any(|o| o.value == k.value) {
            return Err(Error::invalid(format!(
                "{} follows two outputs with its {what}: give one",
                n.name
            )));
        }
        if !tracked(&k.tracker) {
            return Err(no_tracker(&k.tracker));
        }
        let usual = n.usual_point(k.value).map(|[x, _]| x);
        if n.read(k.value).map(|(x, _)| x) != usual || !n.keys_of(k.value).is_empty() {
            return Err(Error::invalid(format!(
                "{} follows a tracker with its {what}, so it is at its usual value, with no keyframes",
                n.name
            )));
        }
    }
    Ok(())
}

fn center_connect_checked(c: &Composition, n: &Node, k: &Connect) -> Result<()> {
    let Some((own, _)) = n.read_point(EffectValue::Center) else {
        return Err(Error::invalid(format!(
            "{} ({}) has no center to follow a tracker",
            n.name,
            n.tool.label()
        )));
    };
    let output = k.output.unwrap_or_default();
    if k.size && !n.tool.is_mask() {
        return Err(Error::invalid(format!(
            "{} ({}) is no mask: only a mask grows and turns with a pattern",
            n.name,
            n.tool.label()
        )));
    }
    if k.size && output != PointOutput::OffsetPosition {
        return Err(Error::invalid(format!(
            "{} grows and turns with a pattern only when it follows offset_position",
            n.name
        )));
    }
    match (k.pattern, output) {
        (None, PointOutput::OffsetPosition | PointOutput::PerspectiveOffsetPosition) => {
            return Err(Error::invalid(format!(
                "{} follows an output of a pattern of {}: give `pattern`",
                n.name, k.tracker
            )));
        }
        (Some(_), PointOutput::SteadyAxis) => {
            return Err(Error::invalid(format!(
                "{} follows steady_axis, an output of all of {}: leave out `pattern`",
                n.name, k.tracker
            )));
        }
        (Some(q), _) if c.node(&k.tracker).is_some() && c.pattern(k).is_none() => {
            return Err(Error::invalid(format!(
                "{} follows pattern {q} of {}, but {} has no pattern {q}",
                n.name, k.tracker, k.tracker
            )));
        }
        _ => {}
    }
    let mut usual = n.clone();
    usual.center_to_usual();
    if usual.read_point(EffectValue::Center).map(|(p, _)| p) != Some(own)
        || !n.keys_of(EffectValue::Center).is_empty()
    {
        return Err(Error::invalid(format!(
            "{} follows a tracker, so its own center is at its usual value, with no keyframes",
            n.name
        )));
    }
    Ok(())
}

fn mask_checked(m: &Mask, tool: &str) -> Result<Mask> {
    let polygon = tool == "polygon";
    within(m.level, Mask::LEVELS, "a mask's level is from 0 to 1")?;
    within(
        m.soft_edge,
        Mask::SOFT_EDGES,
        "a mask's soft edge is from 0 to 1",
    )?;
    if m.passes
        .is_some_and(|n| !(1..=Blur::MOST_PASSES).contains(&n))
    {
        return Err(Error::invalid("a mask's passes are from 1 to 64"));
    }
    within(
        m.border_width,
        Mask::BORDERS,
        "a mask's border width is from -1 to 1",
    )?;
    if m.clipping == Some(BlurClipping::Domain) {
        return Err(Error::invalid("a mask's clipping is none or frame"));
    }
    for v in m.center.into_iter().flatten() {
        within(
            Some(v),
            Mask::PLACES,
            "a mask's center is two fractions, each from -10 to 10",
        )?;
    }
    let shaped = [("width", m.width), ("height", m.height), ("angle", m.angle)];
    let tilted = [
        ("size", m.size),
        ("z rotation", m.z_rotation),
        ("x rotation", m.x_rotation),
        ("y rotation", m.y_rotation),
    ];
    let shaped: &[(&str, Option<f64>)] = &shaped;
    let tilted: &[(&str, Option<f64>)] = &tilted;
    let (own, other) = match polygon {
        true => (tilted, shaped),
        false => (shaped, tilted),
    };
    if let Some((what, _)) = other.iter().find(|(_, v)| v.is_some()) {
        return Err(Error::invalid(format!("a {tool} has no {what}")));
    }
    for &(what, v) in own {
        let (range, unit) = match what {
            "width" | "height" | "size" => (Mask::SIZES, ""),
            _ => (Mask::TURNS, " degrees"),
        };
        within(
            v,
            range,
            &format!("a mask's {what} is from {} to {}{unit}", range.0, range.1),
        )?;
    }
    if m.corner_radius.is_some() && tool != "rectangle" {
        return Err(Error::invalid("only a rectangle has a corner radius"));
    }
    within(
        m.corner_radius,
        Mask::CORNERS,
        "a corner radius is from 0 to 1",
    )?;
    if m.join_style.is_some() && tool != "rectangle" {
        return Err(Error::invalid("only a rectangle has a join style"));
    }
    if !polygon && !m.points.is_empty() {
        return Err(Error::invalid("only a polygon has points"));
    }
    if !polygon && m.fill_method.is_some() {
        return Err(Error::invalid("only a polygon has a fill method"));
    }
    let most = Mask::POINTS_KEPT;
    if m.points.len() > most {
        return Err(Error::invalid(format!(
            "a polygon has at most {most} points, not {}",
            m.points.len()
        )));
    }
    for v in m.points.iter().flatten() {
        within(
            Some(*v),
            Mask::PLACES,
            "a polygon's points are fractions, each from -10 to 10",
        )?;
    }
    Ok(Mask {
        level: m.level.filter(|v| *v != Mask::LEVEL),
        soft_edge: m.soft_edge.filter(|v| *v != 0.0),
        filter: m.filter.filter(|f| *f != BlurFilter::default()),
        passes: m.passes.filter(|v| *v != Blur::PASSES),
        border_width: m.border_width.filter(|v| *v != 0.0),
        paint_mode: m.paint_mode.filter(|p| *p != PaintMode::default()),
        center: m.center.filter(|c| *c != Mask::MIDDLE),
        width: m.width.filter(|v| *v != Mask::SIZE),
        height: m.height.filter(|v| *v != Mask::SIZE),
        angle: m.angle.filter(|v| *v != 0.0),
        size: m.size.filter(|v| *v != Mask::SCALE),
        z_rotation: m.z_rotation.filter(|v| *v != 0.0),
        x_rotation: m.x_rotation.filter(|v| *v != 0.0),
        y_rotation: m.y_rotation.filter(|v| *v != 0.0),
        corner_radius: m.corner_radius.filter(|v| *v != 0.0),
        join_style: m.join_style.filter(|j| *j != Mask::JOIN),
        fill_method: m.fill_method.filter(|f| *f != FillMethod::default()),
        clipping: m.clipping.filter(|c| *c != BlurClipping::None),
        ..m.clone()
    })
}

pub fn composition_checked(c: &Composition) -> Result<Composition> {
    for (i, n) in c.nodes.iter().enumerate() {
        if !named_well(&n.name) {
            return Err(Error::invalid(format!(
                "{:?} is no node name: letters, digits and _, with no digit first",
                n.name
            )));
        }
        if c.nodes[..i].iter().any(|m| m.name == n.name) {
            return Err(Error::invalid(format!("two nodes are named {}", n.name)));
        }
        let once = n.tool.is_media();
        if once && c.nodes[..i].iter().any(|m| m.tool == n.tool) {
            return Err(Error::invalid(format!(
                "a composition has one {} node",
                n.tool.label()
            )));
        }
        for input in NodeInput::ALL {
            let Some(from) = n.join(input) else {
                continue;
            };
            let what = input.label();
            if !n.tool.takes(input) {
                return Err(Error::invalid(format!("{} has no {what}", n.name)));
            }
            match c.node(from) {
                None => {
                    return Err(Error::invalid(format!(
                        "{}'s {what} is {from}, which is no node",
                        n.name
                    )));
                }
                Some(m) if !n.tool.takes_from(input, &m.tool) => {
                    return Err(Error::invalid(format!(
                        "{}'s {what} is {from}, a {}, which doesn't fit there",
                        n.name,
                        m.tool.label()
                    )));
                }
                Some(_) => {}
            }
        }
        connect_checked(c, n)?;
    }
    if let Some(at) = c.loops() {
        return Err(Error::invalid(format!(
            "the composition's joins make a loop through {at}"
        )));
    }
    Ok(Composition {
        nodes: c
            .nodes
            .iter()
            .map(node_checked)
            .collect::<Result<Vec<_>>>()?,
        loop_play: c.loop_play,
        ping_pong: c.ping_pong,
        start: c.start,
    })
}

fn stabilization_checked(s: &Stabilization) -> Result<Option<Stabilization>> {
    let v = &s.values;
    within(
        v.cropping_ratio,
        Stabilizing::CROPPING_RATIO,
        "a stabilization's cropping_ratio is from 0.25 to 1",
    )?;
    within(
        v.smooth,
        Stabilizing::SMOOTH,
        "a stabilization's smooth is from 0.25 to 1",
    )?;
    within(
        v.strength,
        Stabilizing::STRENGTH,
        "a stabilization's strength is from -1 to 1",
    )?;
    if let Some(m) = &s.made {
        let finite = m.frames.iter().flatten().all(|v| v.is_finite());
        if m.frames.is_empty() || !finite {
            return Err(Error::invalid(
                "a stabilization's correction has a finite map for each frame",
            ));
        }
    }
    let out = Stabilization {
        values: v.normal(),
        off: s.off,
        made: s.made.clone().map(|m| crate::model::Stabilized {
            with: m.with.normal(),
            ..m
        }),
    };
    Ok((!out.is_usual()).then_some(out))
}

pub fn steadies(p: &Project, ti: usize, c: &Clip) -> Result<Vec<crate::model::Media>> {
    takes(p, ti, c)?;
    let shown = match p.clip_compound(c) {
        Some(_) if !c.is_generator() => {
            let mut all = Vec::new();
            inside(p, c, &mut all);
            Some(all)
        }
        _ => p
            .media(&c.media)
            .filter(|m| !c.is_block() && m.info.video.is_some())
            .map(|m| vec![m.clone()]),
    };
    shown.ok_or_else(|| {
        Error::invalid(format!(
            "{} takes no stabilization: only a clip of a file or a compound clip does",
            c.id
        ))
    })
}

fn inside(p: &Project, c: &Clip, all: &mut Vec<crate::model::Media>) {
    match p.clip_compound(c) {
        Some(k) => {
            for inner in p.compound_tracks(k).iter().flat_map(|t| t.clips) {
                inside(p, inner, all);
            }
        }
        None => {
            if let Some(m) = p.media(&c.media)
                && !all.iter().any(|a| a.id == m.id)
            {
                all.push(m.clone());
            }
        }
    }
}

pub fn stabilizable(
    p: &Project,
    id: &str,
    set: &StabilizationSet,
) -> Result<(Vec<crate::model::Media>, Stabilization)> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    let media = steadies(p, ti, c)?;
    let old = c.picture.as_ref().and_then(|x| x.stabilization.clone());
    let next = set.on(&old.unwrap_or_default());
    let checked = stabilization_checked(&next)?.unwrap_or_default();
    Ok((media, checked))
}

pub fn stabilized(
    p: &mut Project,
    id: &str,
    values: Stabilization,
    s: crate::stabilize::Steadied,
) -> Result<Value> {
    let (ti, ci) = locate(p, id)?;
    let mut c = p.tracks.clip_mut(ti, ci);
    let mut picture = c.picture.clone().unwrap_or_default();
    picture.stabilization = Some(Stabilization {
        made: Some(s.made),
        ..values
    });
    c.picture = checked(&picture)?;
    let shown = |m: crate::stabilize::Motion| json!({ "motion": rounded(m.motion), "shake": rounded(m.shake) });
    Ok(json!({
        "clip": id,
        "frames": s.frames,
        "zoom": rounded(s.zoom),
        "before": shown(s.before),
        "after": shown(s.after),
    }))
}

pub fn reframable(p: &Project, id: &str) -> Result<crate::model::Media> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    takes(p, ti, c)?;
    let media = p
        .media(&c.media)
        .filter(|m| !c.is_block() && m.info.video.is_some() && !m.is_still());
    media.cloned().ok_or_else(|| {
        Error::invalid(format!(
            "{} is not footage: only a clip from a video file is reframed",
            c.id
        ))
    })
}

pub fn reframed(p: &mut Project, id: &str, moved: crate::reframe::Moved) -> Result<Value> {
    let (ti, ci) = locate(p, id)?;
    let mut c = p.tracks.clip_mut(ti, ci);
    let frames = c.duration.max(1) as f64;
    let mut picture = c.picture.clone().unwrap_or_default();
    picture.position_y_keys = crate::keyframes::y_keys(&moved.keys, &moved.y);
    picture.position_keys = moved.keys;
    c.picture = checked(&picture)?;
    let axes = [("pan", moved.axes[0]), ("tilt", moved.axes[1])];
    let axes: Vec<&str> = axes.iter().filter(|(_, on)| *on).map(|(a, _)| *a).collect();
    Ok(json!({
        "clip": id,
        "keys": picture.position_keys.len(),
        "axes": axes,
        "seen": rounded(moved.seen as f64 / frames),
    }))
}

fn rounded(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn zoom_checked(z: &DynamicZoom) -> Result<()> {
    for b in [z.start, z.end] {
        if !b
            .center
            .iter()
            .all(|v| v.is_finite() && v.abs() <= DynamicZoom::REACH)
        {
            return Err(Error::invalid(
                "a Dynamic Zoom box's middle is two fractions of the picture, each from -100 to 100",
            ));
        }
        if !(DynamicZoom::SIZE.0..=DynamicZoom::SIZE.1).contains(&b.size) {
            return Err(Error::invalid(
                "a Dynamic Zoom box's size is a fraction of the picture, from 1/100 to 100",
            ));
        }
    }
    Ok(())
}

pub fn has_picture(c: &Clip) -> bool {
    c.video && (c.generator.is_none() || c.draws())
}

pub fn takes_effects(c: &Clip) -> bool {
    has_picture(c) && !c.generates()
}

pub(super) fn takes(p: &Project, ti: usize, c: &Clip) -> Result<()> {
    if c.generator.is_some() && !c.draws() {
        return Err(Error::invalid(format!(
            "{} is a block from another editor's file, which plays as a gap",
            c.id
        )));
    }
    if !c.video || p.tracks.at(ti).kind != TrackKind::Video {
        return Err(Error::invalid(format!("{} has no picture", c.id)));
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PictureChange {
    pub position: Option<Option<[f64; 2]>>,
    pub zoom: Option<[f64; 2]>,
    pub zoom_link: Option<bool>,
    pub rotation: Option<f64>,
    pub anchor: Option<Option<[f64; 2]>>,
    pub pitch: Option<f64>,
    pub yaw: Option<f64>,
    pub flip_horizontal: Option<bool>,
    pub flip_vertical: Option<bool>,
    pub transform_off: Option<bool>,
    pub crop: [Option<f64>; 4],
    pub crop_off: Option<bool>,
    pub crop_softness: Option<f64>,
    pub distortion: Option<f64>,
    pub lens_correction_off: Option<bool>,
    pub dynamic_zoom: Option<Option<DynamicZoomSet>>,
    pub stabilization: Option<StabilizationSet>,
    pub composite_mode: Option<CompositeMode>,
    pub opacity: Option<f64>,
    pub scaling: Option<ClipScaling>,
    pub resize_filter: Option<ClipResizeFilter>,
    pub follow: Option<Option<super::motion::PathFollowPatch>>,
}

impl PictureChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn names(&self, v: PictureValue) -> bool {
        match v {
            PictureValue::Position | PictureValue::PositionX | PictureValue::PositionY => {
                self.position.is_some()
            }
            PictureValue::Zoom | PictureValue::ZoomX | PictureValue::ZoomY => self.zoom.is_some(),
            PictureValue::Rotation => self.rotation.is_some(),
            PictureValue::Anchor => self.anchor.is_some(),
            PictureValue::Pitch => self.pitch.is_some(),
            PictureValue::Yaw => self.yaw.is_some(),
            PictureValue::CropLeft => self.crop[0].is_some(),
            PictureValue::CropRight => self.crop[1].is_some(),
            PictureValue::CropTop => self.crop[2].is_some(),
            PictureValue::CropBottom => self.crop[3].is_some(),
            PictureValue::CropSoftness => self.crop_softness.is_some(),
            PictureValue::Distortion => self.distortion.is_some(),
            PictureValue::Opacity => self.opacity.is_some(),
        }
    }
}

pub fn changed(old: &Picture, change: &PictureChange) -> Picture {
    let mut p = old.clone();
    if let Some(at) = change.position {
        p.position = at;
    }
    if let Some(z) = change.zoom {
        p.zoom = Some(z);
    }
    if let Some(on) = change.zoom_link {
        p.zoom_link = (!on).then_some(false);
    }
    if let Some(r) = change.rotation {
        p.rotation = Some(r);
    }
    if let Some(at) = change.anchor {
        p.anchor = at;
    }
    if let Some(v) = change.pitch {
        p.pitch = Some(v);
    }
    if let Some(v) = change.yaw {
        p.yaw = Some(v);
    }
    if let Some(f) = change.flip_horizontal {
        p.flip_horizontal = f;
    }
    if let Some(f) = change.flip_vertical {
        p.flip_vertical = f;
    }
    if let Some(off) = change.transform_off {
        p.transform_off = off;
    }
    if let Some(off) = change.crop_off {
        p.crop_off = off;
    }
    let [left, right, top, bottom] = change.crop;
    let c = &mut p.crop;
    for (side, to) in [
        (&mut c.left, left),
        (&mut c.right, right),
        (&mut c.top, top),
        (&mut c.bottom, bottom),
    ] {
        if let Some(v) = to {
            *side = v;
        }
    }
    if let Some(s) = change.crop_softness {
        p.crop_softness = Some(s);
    }
    if let Some(d) = change.distortion {
        p.distortion = Some(d);
    }
    if let Some(off) = change.lens_correction_off {
        p.lens_correction_off = off;
    }
    if let Some(z) = change.dynamic_zoom {
        p.dynamic_zoom = z.map(|z| z.on(p.dynamic_zoom.unwrap_or_default()));
    }
    if let Some(s) = change.stabilization {
        p.stabilization = Some(s.on(&p.stabilization.take().unwrap_or_default()));
    }
    if let Some(m) = change.composite_mode {
        p.composite_mode = Some(m);
    }
    if let Some(o) = change.opacity {
        p.opacity = Some(o);
    }
    if let Some(s) = change.scaling {
        p.scaling = s;
    }
    if let Some(f) = change.resize_filter {
        p.resize_filter = f;
    }
    p
}

const NEEDS: &str = "picture.set needs a position, zoom, rotation, anchor, pitch, yaw, flip, crop, crop softness, distortion, switch, Dynamic Zoom, composite mode, opacity, scaling, resize filter, stabilization or follow";

pub fn set(p: &mut Project, ids: &[String], change: &PictureChange, at: Option<i64>) -> Result<()> {
    if change.is_empty() {
        return Err(Error::usage(NEEDS));
    }
    let mut applied = false;
    let mut missed = false;
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        let c = &p.tracks.at(ti).clips[ci];
        takes(p, ti, c)?;
        if change.stabilization.is_some() {
            steadies(p, ti, c)?;
        }
        let old = c.picture.clone().unwrap_or_default();
        let next = changed(&old, change);
        let frame = at.map(|t| c.content_at(t));
        let mut picture = old.clone();
        let mut wrote = false;
        for v in PictureValue::ALL {
            let was = crate::keyframes::plain_channel(&old, v);
            let now = crate::keyframes::plain_channel(&next, v);
            let named = change.names(v);
            if was == now && !(named && old.has_keys(v)) {
                wrote |= named;
                continue;
            }
            if old.has_keys(v) {
                match frame {
                    Some(f) => {
                        picture.put_channel(v, f, now);
                        wrote = true;
                    }
                    None => missed = true,
                }
            } else {
                crate::keyframes::write_channel(&mut picture, v, now);
                wrote = true;
            }
        }
        if next.zoom_link != old.zoom_link {
            picture.zoom_link = next.zoom_link;
            wrote = true;
        }
        if next.flip_horizontal != old.flip_horizontal {
            picture.flip_horizontal = next.flip_horizontal;
            wrote = true;
        }
        if next.flip_vertical != old.flip_vertical {
            picture.flip_vertical = next.flip_vertical;
            wrote = true;
        }
        if (next.transform_off, next.crop_off, next.lens_correction_off)
            != (old.transform_off, old.crop_off, old.lens_correction_off)
        {
            picture.transform_off = next.transform_off;
            picture.crop_off = next.crop_off;
            picture.lens_correction_off = next.lens_correction_off;
            wrote = true;
        }
        if next.dynamic_zoom != old.dynamic_zoom {
            picture.dynamic_zoom = next.dynamic_zoom;
            wrote = true;
        }
        if change.stabilization.is_some() {
            picture.stabilization = next.stabilization.clone();
            wrote = true;
        }
        if next.mode() != old.mode() {
            picture.composite_mode = next.composite_mode;
            wrote = true;
        }
        if change.scaling.is_some() {
            picture.scaling = next.scaling;
            wrote = true;
        }
        if change.resize_filter.is_some() {
            picture.resize_filter = next.resize_filter;
            wrote = true;
        }
        if let Some(follow) = &change.follow {
            picture.follow = match follow {
                None => None,
                Some(fp) => Some(super::motion::apply_follow(
                    p,
                    old.follow.as_ref(),
                    fp,
                    None,
                    false,
                    Some(id),
                )?),
            };
            wrote = true;
        }
        if !wrote {
            continue;
        }
        applied = true;
        let picture = checked(&picture)?;
        p.tracks.clip_mut(ti, ci).picture = picture;
    }
    if !applied {
        return Err(if missed {
            Error::invalid("a value with keyframes needs `at` or a playhead")
        } else {
            Error::usage(NEEDS)
        });
    }
    Ok(())
}

pub fn clear(p: &mut Project, ids: &[String], tool: Option<PictureTool>) -> Result<()> {
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        let mut c = p.tracks.clip_mut(ti, ci);
        let Some(old) = c.picture.take() else {
            continue;
        };
        let kept = match tool {
            Some(t) => cleared(&old, t),
            None => Picture {
                effects: old.effects.clone(),
                composition: old.composition.clone(),
                grade: old.grade.clone(),
                scaling: old.scaling,
                resize_filter: old.resize_filter,
                input_sizing: old.input_sizing.clone(),
                ..Picture::default()
            },
        };
        c.picture = (!kept.is_usual()).then(|| Shared::new(kept));
    }
    Ok(())
}

pub fn cleared(old: &Picture, tool: PictureTool) -> Picture {
    let old = old.clone();
    match tool {
        PictureTool::Transform => Picture {
            transform_off: old.transform_off,
            crop_off: old.crop_off,
            crop: old.crop,
            crop_left_keys: old.crop_left_keys,
            crop_right_keys: old.crop_right_keys,
            crop_top_keys: old.crop_top_keys,
            crop_bottom_keys: old.crop_bottom_keys,
            crop_softness: old.crop_softness,
            crop_softness_keys: old.crop_softness_keys,
            distortion: old.distortion,
            distortion_keys: old.distortion_keys,
            lens_correction_off: old.lens_correction_off,
            dynamic_zoom: old.dynamic_zoom,
            composite_mode: old.composite_mode,
            opacity: old.opacity,
            opacity_keys: old.opacity_keys,
            effects: old.effects,
            composition: old.composition,
            grade: old.grade,
            scaling: old.scaling,
            resize_filter: old.resize_filter,
            stabilization: old.stabilization,
            rate: old.rate,
            input_sizing: old.input_sizing,
            follow: old.follow,
            ..Picture::default()
        },
        PictureTool::Crop => {
            let mut kept = Picture {
                crop: Crop::default(),
                crop_softness: None,
                ..old
            };
            kept.clear_crop_keys();
            kept
        }
        PictureTool::LensCorrection => Picture {
            distortion: None,
            distortion_keys: Vec::new(),
            ..old
        },
        PictureTool::Composition => Picture {
            composition: None,
            ..old
        },
        PictureTool::DynamicZoom => Picture {
            dynamic_zoom: None,
            ..old
        },
        PictureTool::Composite => Picture {
            composite_mode: None,
            opacity: None,
            opacity_keys: Vec::new(),
            ..old
        },
        PictureTool::Stabilization => Picture {
            stabilization: None,
            ..old
        },
    }
}

pub fn working(p: Picture) -> Picture {
    let mut p = p;
    if p.crop_off {
        p = cleared(&p, PictureTool::Crop);
    }
    if p.transform_off {
        p = cleared(&p, PictureTool::Transform);
    }
    if p.lens_correction_off {
        p = cleared(&p, PictureTool::LensCorrection);
    }
    p.transform_off = false;
    p.crop_off = false;
    p.lens_correction_off = false;
    p.stabilization = p
        .stabilization
        .and_then(|s| s.working().cloned())
        .map(|made| Stabilization {
            made: Some(made),
            ..Stabilization::default()
        });
    p
}

pub fn shown(c: &Clip) -> Value {
    let p = c.picture.clone().unwrap_or_default();
    let crop = p.crop;
    json!({
        "clip": c.id,
        "position": p.place(),
        "zoom": p.scale(),
        "zoom_link": p.zoom_link != Some(false),
        "rotation": p.turn(),
        "anchor": p.pivot(),
        "pitch": p.pitch(),
        "yaw": p.yaw(),
        "flip_horizontal": p.flip_horizontal,
        "flip_vertical": p.flip_vertical,
        "transform_off": p.transform_off,
        "crop": {
            "left": crop.left, "right": crop.right, "top": crop.top, "bottom": crop.bottom,
            "softness": p.softness(),
        },
        "crop_off": p.crop_off,
        "distortion": p.distortion(),
        "lens_correction_off": p.lens_correction_off,
        "dynamic_zoom": p.dynamic_zoom.as_ref().map(zoom_shown),
        "composite_mode": p.mode(),
        "opacity": p.opaque(),
        "scaling": p.scaling,
        "resize_filter": p.resize_filter,
        "stabilization": stabilization_shown(p.stabilization.as_ref()),
        "input_sizing": super::input_sizing::shown(p.input_sizing.as_ref()),
        "follow": p.follow,
        "effects": p.effects.iter().map(effect_shown).collect::<Vec<_>>(),
    })
}

pub fn lens_analyzable(p: &Project, id: &str) -> Result<Vec<crate::model::Media>> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    steadies(p, ti, c).map_err(|_| {
        Error::invalid(format!(
            "{id} takes no Lens Correction analysis: only a clip of a file or a compound clip does"
        ))
    })
}

pub fn lens_analyzed(p: &mut Project, id: &str, distortion: f64, at: Option<i64>) -> Result<Value> {
    let (ti, ci) = locate(p, id)?;
    let mut c = p.tracks.clip_mut(ti, ci);
    let clamped = distortion.clamp(-Picture::DISTORTION, Picture::DISTORTION);
    let mut picture = c.picture.clone().unwrap_or_default();
    picture.lens_correction_off = false;
    if picture.has_keys(PictureValue::Distortion) {
        let effective = at
            .filter(|&t| t >= c.start && t < c.end())
            .unwrap_or_else(|| c.start + (c.duration - 1).max(0) / 2);
        let frame = c.content_at(effective);
        picture.put_channel(PictureValue::Distortion, frame, [clamped, 0.0]);
    } else {
        picture.distortion = Some(clamped).filter(|d| *d != 0.0);
    }
    c.picture = checked(&picture)?;
    Ok(json!({ "clip": id, "distortion": clamped }))
}

pub fn stabilization_shown(s: Option<&Stabilization>) -> Value {
    let usual = Stabilization::default();
    let s = s.unwrap_or(&usual);
    let v = &s.values;
    json!({
        "on": !s.off,
        "mode": v.mode,
        "camera_lock": v.camera_lock,
        "zoom": v.zoom,
        "cropping_ratio": v.cropping_ratio(),
        "smooth": v.smooth(),
        "strength": v.strength(),
        "stabilized": s.made.is_some(),
        "changed": s.made.is_some() && !s.ready(),
    })
}

pub fn effect_shown(e: &Effect) -> Value {
    let mut out = json!({
        "kind": e.kind(),
        "on": e.on,
        "blend": e.mixed(),
        "use_alpha": e.use_alpha,
        "render_cache": e.render_cache,
        "mask": e.mask,
    });
    let more = match &e.kind {
        EffectKind::GaussianBlur(b) => json!({
            "strength": b.across(),
            "split": b.split,
            "vertical_strength": b.vertical_strength.unwrap_or(GaussianBlur::STRENGTH),
            "horizontal_channels": b.across_channels(),
            "vertical_channels": b.down_channels(),
            "border": b.edge(),
        }),
        EffectKind::MosaicBlur(m) => json!({
            "pixel_frequency": m.frequency(),
            "smooth_strength": m.smooth(),
            "cell_shape": m.shape(),
            "aliasing": m.box_size(),
            "x_offset": m.offsets()[0],
            "y_offset": m.offsets()[1],
            "aspect": m.stretch(),
            "position": m.place(),
            "border": m.edge(),
            "antialias": m.antialias,
            "blur_alpha": m.blurs_alpha(),
            "whole_cells": m.whole_cells,
        }),
        EffectKind::Glow(g) => json!({
            "output": g.shows(),
            "input_alpha": g.alpha(),
            "threshold": g.shine(),
            "alpha_threshold": g.alpha_shine(),
            "spread": g.wide(),
            "hv_ratio": g.ratio(),
            "relative_spread": g.relative(),
            "gain": g.bright(),
            "gamma": g.curve(),
            "saturation": g.colorful(),
            "color_filter": g.filter(),
            "secondary": g.secondary,
            "secondary_gain": g.second_bright(),
            "secondary_spread": g.second_wide(),
            "secondary_color": g.second_color(),
            "atmosphere": g.atmosphere,
            "atmosphere_strength": g.noise_strength(),
            "atmosphere_detail": g.noise_detail(),
            "atmosphere_scale": g.noise_scale(),
            "atmosphere_ratio": g.noise_ratio(),
            "atmosphere_evolution": g.noise_evolution(),
            "atmosphere_seethe": g.noise_seethe(),
            "atmosphere_tracked": g.atmosphere_tracked,
            "framing": g.frames(),
            "composite_type": g.over(),
            "opacity": g.shown(),
            "invert": g.invert,
            "recovery": g.recovers(),
        }),
        EffectKind::FilmGrain(g) => json!({
            "preset": g.preset(),
            "grain_composite": g.over(),
            "opacity": g.shown(),
            "grain_only": g.grain_only,
            "freeze": g.freeze,
            "texture": g.rough(),
            "grain_size": g.large(),
            "grain_aspect": g.stretch(),
            "grain_strength": g.strong(),
            "offset": g.middle(),
            "symmetry": g.lean(),
            "softness": g.soft(),
            "saturation": g.colorful(),
            "detail_loss": g.lost(),
            "channel_gains": g.gains(),
            "shadows": g.tones()[0],
            "midtones": g.tones()[1],
            "highlights": g.tones()[2],
            "animate": g.animate,
        }),
        EffectKind::Vignette(v) => json!({
            "operating_mode": v.mode(),
            "border_shape": v.shape(),
            "size": v.large(),
            "rotation": v.turn(),
            "anamorphism": v.stretch(),
            "center": v.middle(),
            "softness": v.soft(),
            "transparency": v.through(),
            "color": v.tint(),
            "composite_type": v.mixing(),
        }),
        EffectKind::Sharpen(s) => json!({
            "sharpen_amount": s.amount(),
            "fine_detail_size": s.size(),
            "fine_details": s.fine(),
            "medium_details": s.medium(),
            "large_details": s.large(),
            "sharpen_chroma": s.chroma(),
        }),
        EffectKind::ColorSpaceTransform(t) => json!({
            "input_color_space": t.input_space(),
            "input_gamma": t.input_curve(),
            "output_color_space": t.output_space(),
            "output_gamma": t.output_curve(),
            "tone_mapping": t.tone(),
            "custom_max_input": t.custom_max_in(),
            "max_input": t.max_in_nits(),
            "custom_max_output": t.custom_max(),
            "max_output": t.max_nits(),
            "adaptation": t.adapt(),
            "sat_rolloff_start": t.rolloff_start(),
            "sat_rolloff_limit": t.rolloff_limit(),
            "gamut_mapping": t.gamut(),
            "saturation_knee": t.sat_knee(),
            "saturation_max": t.sat_max(),
            "forward_ootf": t.forward(),
            "inverse_ootf": t.inverse(),
            "white_point_adaptation": t.adapts(),
            "diffuse_white_203": t.white_203(),
            "hdr_standard_conversion": t.standard_conversion(),
        }),
    };
    if let (Some(out), Some(more)) = (out.as_object_mut(), more.as_object()) {
        out.extend(more.clone());
    }
    out
}

pub fn zoom_shown(z: &DynamicZoom) -> Value {
    let shown = |b: &ZoomBox| json!({ "center": b.center, "size": b.size });
    json!({ "start": shown(&z.start), "end": shown(&z.end), "ease": z.ease })
}

pub fn get(p: &Project, id: &str) -> Result<Value> {
    let (ti, ci) = p
        .find_clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let c = &p.tracks.at(ti).clips[ci];
    takes(p, ti, c)?;
    Ok(shown(c))
}

pub fn point(what: &str, raw: &[f64]) -> Result<Option<[f64; 2]>> {
    match raw {
        [] => Ok(None),
        [x, y] => Ok(Some([*x, *y])),
        _ => Err(Error::usage(format!(
            "a picture's {what} is two fractions, x and y, or none for the middle"
        ))),
    }
}

pub fn zoom(raw: &[f64], what: &str) -> Result<[f64; 2]> {
    match raw {
        [z] => Ok([*z, *z]),
        [x, y] => Ok([*x, *y]),
        _ => Err(Error::usage(format!(
            "a {what}'s zoom is one number for both ways, or two, across and down"
        ))),
    }
}

pub fn violation(p: &Project, ti: usize, c: &Clip) -> Option<String> {
    let picture = c.picture.as_ref()?;
    if let Err(e) = takes(p, ti, c) {
        return Some(e.message);
    }
    if c.generates() && picture.composition.is_some() {
        return Some(format!("{} is a generator, which has no composition", c.id));
    }
    if picture.stabilization.is_some()
        && let Err(e) = steadies(p, ti, c)
    {
        return Some(e.message);
    }
    let count = p.settings.node_stack_layers.len();
    if let Some(g) = &picture.grade
        && (g.layers.len() >= count || !g.kept_layers.is_empty() && g.layers.len() + 1 != count)
    {
        return Some(format!(
            "{}: the grade does not fit {count} node stack layers",
            c.id
        ));
    }
    checked(picture)
        .err()
        .map(|e| format!("{}: {}", c.id, e.message))
}

#[cfg(test)]
mod tests {
    use crate::model::{Picture, PictureTool, TextPlus};

    #[test]
    fn a_text_anchor_past_the_end_of_its_slider_is_kept() {
        let t = TextPlus {
            horizontal_anchor: Some(2.0),
            ..TextPlus::default()
        };
        let checked = super::text_checked(&t).map(|t| t.horizontal_anchor);
        assert_eq!(checked.ok(), Some(Some(2.0)));
    }

    #[test]
    fn a_text_layout_size_below_zero_is_kept() {
        let t = TextPlus {
            layout_size: Some(-1.0),
            ..TextPlus::default()
        };
        let checked = super::text_checked(&t).map(|t| t.layout_size);
        assert_eq!(checked.ok(), Some(Some(-1.0)));
    }

    #[test]
    fn default_transform_sliders_are_stripped() {
        let t = crate::model::ColorSpaceTransform {
            max_input: Some(100.0),
            max_output: Some(100.0),
            adaptation: Some(9.0),
            sat_rolloff_start: Some(100.0),
            sat_rolloff_limit: Some(10000.0),
            saturation_knee: Some(0.9),
            saturation_max: Some(1.0),
            ..Default::default()
        };
        let out = super::transform_checked(&t).expect("checked");
        assert_eq!(
            (
                out.max_input,
                out.max_output,
                out.adaptation,
                out.sat_rolloff_start,
                out.sat_rolloff_limit,
                out.saturation_knee,
                out.saturation_max,
            ),
            (None, None, None, None, None, None, None)
        );
    }

    #[test]
    fn out_of_range_adaptation_is_refused() {
        let t = crate::model::ColorSpaceTransform {
            adaptation: Some(0.0),
            ..Default::default()
        };
        assert!(super::transform_checked(&t).is_err());
    }

    #[test]
    fn out_of_range_saturation_knee_is_refused() {
        let t = crate::model::ColorSpaceTransform {
            saturation_knee: Some(1.3),
            ..Default::default()
        };
        assert!(super::transform_checked(&t).is_err());
    }

    #[test]
    fn davinci_tone_mapping_serializes_as_davinci() {
        let s = serde_json::to_string(&crate::model::TransformToneMapping::DaVinci).expect("json");
        assert_eq!(s, "\"davinci\"");
    }

    #[test]
    fn lens_correction_clear_resets_distortion_and_keys_only() {
        let p = Picture {
            distortion: Some(0.4),
            distortion_keys: vec![crate::model::Keyframe {
                frame: 0,
                value: 0.4,
                in_handle: None,
                out_handle: None,
                step: None,
                repeat: None,
            }],
            lens_correction_off: true,
            rotation: Some(15.0),
            ..Picture::default()
        };
        let out = super::cleared(&p, PictureTool::LensCorrection);
        assert_eq!(out.distortion, None);
        assert!(out.distortion_keys.is_empty());
        assert!(out.lens_correction_off);
        assert_eq!(out.rotation, Some(15.0));
    }

    #[test]
    fn lens_correction_working_clears_distortion_when_off() {
        let p = Picture {
            distortion: Some(0.4),
            lens_correction_off: true,
            ..Picture::default()
        };
        let out = super::working(p);
        assert_eq!(out.distortion, None);
        assert!(!out.lens_correction_off);
    }

    #[test]
    fn lens_distortion_keyframe_interpolates_between_frames() {
        let p = Picture {
            distortion_keys: vec![
                crate::model::Keyframe {
                    frame: 0,
                    value: -0.2,
                    in_handle: None,
                    out_handle: None,
                    step: None,
                    repeat: None,
                },
                crate::model::Keyframe {
                    frame: 20,
                    value: 0.6,
                    in_handle: None,
                    out_handle: None,
                    step: None,
                    repeat: None,
                },
            ],
            ..Picture::default()
        };
        assert!((p.sampled(10.0).distortion() - 0.2).abs() < 1e-9);
    }

    #[test]
    fn picture_analyze_lens_sets_distortion_and_enables_tool() {
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let path = f.editor.project().media("m1").unwrap().path.clone();
        f.env.lens_distortions.insert(path, 0.325);
        let cid = f.append("m1", 0, 48);
        f.ok(json!({
            "method": "picture.set",
            "params": { "clips": cid, "lens_correction_off": true }
        }));
        let res = f.ok(json!({
            "method": "picture.analyze_lens",
            "params": { "clips": cid }
        }));
        assert_eq!(res.result["clips"][0]["distortion"], 0.325);
        let pic = f
            .editor
            .project()
            .clip(&cid)
            .unwrap()
            .picture
            .as_ref()
            .unwrap();
        assert_eq!(pic.distortion(), 0.325);
        assert!(!pic.lens_correction_off);
    }

    #[test]
    fn lens_looks_and_keyed_analyze_match_trimmed_and_middle_frames() {
        use crate::model::{Composition, Node, Tool};
        use crate::request::{OneOrMany, Request};
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let path = f.editor.project().media("m1").unwrap().path.clone();
        f.env.lens_distortions.insert(path, 0.4);
        let cid = f.append("m1", 40, 60);
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": cid, "param": "distortion", "value": 0.1, "at": "0f" }
        }));
        let at_five = Request::PictureAnalyzeLens {
            clips: OneOrMany::One(cid.clone()),
            at: None,
        };
        let trimmed = crate::editor::lens_looks(f.editor.project(), &at_five, Some(5));
        assert_eq!(trimmed.len(), 1);
        assert_eq!(trimmed[0].2, 45);
        let trimmed_mid = crate::editor::lens_looks(f.editor.project(), &at_five, Some(999));
        assert_eq!(trimmed_mid[0].2, 49);

        let mut with_comp = f.editor.project().clone();
        let mut comp = Composition::plain();
        comp.start = 12;
        comp.nodes.push(Node::new(
            "Blur1",
            Tool::Blur(Default::default()),
            [1.0, 0.0],
        ));
        let mut pic_with_comp = with_comp
            .clip(&cid)
            .unwrap()
            .picture
            .as_deref()
            .cloned()
            .unwrap_or_default();
        pic_with_comp.composition = Some(comp);
        let (ti, ci) = super::locate(&with_comp, &cid).unwrap();
        with_comp.tracks.clip_mut(ti, ci).picture = Some(crate::shared::Shared::new(pic_with_comp));
        let looks_comp = crate::editor::lens_looks(&with_comp, &at_five, Some(5));
        assert_eq!(looks_comp.len(), 1);
        assert_eq!(looks_comp[0].2, 45);
        assert!(looks_comp[0].1.video.iter().all(|piece| {
            piece
                .placed()
                .iter()
                .all(|p| p.picture.composition.is_none())
        }));

        f.ok(json!({
            "method": "picture.analyze_lens",
            "params": { "clips": cid, "at": "00:00:10:00" }
        }));
        let pic = f
            .editor
            .project()
            .clip(&cid)
            .unwrap()
            .picture
            .as_ref()
            .unwrap();
        assert_eq!(
            pic.distortion_keys
                .iter()
                .map(|k| k.frame)
                .collect::<Vec<_>>(),
            vec![40, 49]
        );
        assert_eq!(pic.sampled(49.0).distortion(), 0.4);
    }

    #[test]
    fn picture_resize_filter_sets_clears_and_resolves_project_fallback() {
        use crate::model::{ClipResizeFilter, ResizeFilter};
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let cid = f.append("m1", 0, 60);
        f.ok(json!({
            "method": "picture.set",
            "params": { "clips": cid, "resize_filter": "lanczos", "rotation": 15.0 }
        }));
        let got = f.ok(json!({ "method": "picture.get", "params": { "clip": cid } }));
        assert_eq!(got.result["resize_filter"], json!("lanczos"));
        assert_eq!(
            ClipResizeFilter::Lanczos.or(ResizeFilter::Mitchell),
            ResizeFilter::Lanczos
        );
        assert_eq!(
            ClipResizeFilter::Project.or(ResizeFilter::Mitchell),
            ResizeFilter::Mitchell
        );
        f.ok(json!({ "method": "picture.clear", "params": { "clips": cid } }));
        let after = f.ok(json!({ "method": "picture.get", "params": { "clip": cid } }));
        assert_eq!(after.result["rotation"], json!(0.0));
        assert_eq!(after.result["resize_filter"], json!("lanczos"));
        f.ok(json!({
            "method": "picture.set",
            "params": { "clips": cid, "resize_filter": "project" }
        }));
        assert!(f.editor.project().clip(&cid).unwrap().picture.is_none());
    }
}
