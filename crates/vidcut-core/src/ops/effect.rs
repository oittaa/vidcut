use serde_json::{Value, json};

use crate::effect_keys::Keyed;
use crate::error::{Error, Result};
use crate::model::{
    ColorSpaceTransform, Ease, Effect, EffectKind, EffectType, EffectValue, FilmGrain,
    GaussianBlur, Glow, GrainPreset, MosaicBlur, Project, Sharpen, TimelineSpace, Vignette,
};
use crate::request::{EffectChange, KindChange};

use super::locate;
use super::picture::{checked, effect_checked, takes};

pub fn add(p: &mut Project, ids: &[String], kind: EffectType) -> Result<Value> {
    let mut out = Vec::new();
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        takes(p, ti, &p.tracks.at(ti).clips[ci])?;
        if p.tracks.at(ti).clips[ci].generates() {
            return Err(Error::invalid(format!(
                "{id} is a generator, which takes no effects"
            )));
        }
        let picture = p
            .tracks
            .content_mut(ti, ci)
            .picture
            .get_or_insert_with(Default::default);
        picture.effects.push(kind.made());
        out.push(json!({ "clip": id, "effect": picture.effects.len() - 1 }));
    }
    Ok(json!(out))
}

fn effects_of<'a>(p: &'a mut Project, id: &str, n: usize) -> Result<&'a mut Vec<Effect>> {
    let (ti, ci) = locate(p, id)?;
    takes(p, ti, &p.tracks.at(ti).clips[ci])?;
    let effects = p
        .tracks
        .content_mut(ti, ci)
        .picture
        .as_mut()
        .map(|x| &mut x.effects)
        .filter(|e| n < e.len());
    effects.ok_or_else(|| {
        Error::not_found(format!(
            "{id} has no effect {n}; a clip's effects count from 0"
        ))
    })
}

fn tidied(p: &mut Project, id: &str) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let mut c = p.tracks.clip_mut(ti, ci);
    if let Some(picture) = c.picture.take() {
        c.picture = checked(&picture)?;
    }
    Ok(())
}

pub(super) fn taken<T>(from: &mut Option<T>, to: &mut T) {
    if let Some(v) = from.take() {
        *to = v;
    }
}

pub(super) fn given<T>(from: &mut Option<T>, to: &mut Option<T>) {
    if from.is_some() {
        *to = from.take();
    }
}

macro_rules! take_fields {
    ($src:expr => $dst:expr; given: $($g:ident),+ $(,)?) => {{
        let (src, dst) = (&mut *($src), &mut *($dst));
        $(crate::ops::effect::given(&mut src.$g, &mut dst.$g);)+
    }};
    ($src:expr => $dst:expr; taken: $($t:ident),+ $(,)?) => {{
        let (src, dst) = (&mut *($src), &mut *($dst));
        $(crate::ops::effect::taken(&mut src.$t, &mut dst.$t);)+
    }};
    ($src:expr => $dst:expr; given: $($g:ident),+; taken: $($t:ident),+ $(,)?) => {{
        let (src, dst) = (&mut *($src), &mut *($dst));
        $(crate::ops::effect::given(&mut src.$g, &mut dst.$g);)+
        $(crate::ops::effect::taken(&mut src.$t, &mut dst.$t);)+
    }};
    ($src:expr => $dst:expr; map: $($from:ident => $($to:ident).+),+ $(,)?) => {{
        let (src, dst) = (&mut *($src), &mut *($dst));
        $(crate::ops::effect::given(&mut src.$from, &mut dst.$($to).+);)+
    }};
}

pub(super) use take_fields;

fn fixed_floats<const N: usize>(
    raw: Option<Vec<f64>>,
    to: &mut Option<[f64; N]>,
    err: impl FnOnce() -> Error,
) -> Result<()> {
    if let Some(k) = raw {
        *to = Some(<[f64; N]>::try_from(k).map_err(|_| err())?);
    }
    Ok(())
}

fn channels(what: &str, raw: Option<Vec<f64>>, to: &mut Option<[f64; 4]>) -> Result<()> {
    fixed_floats(raw, to, || {
        Error::usage(format!(
            "{what} is four numbers: red, green, blue and alpha"
        ))
    })
}

fn color(what: &str, raw: Option<Vec<f64>>, to: &mut Option<[f64; 3]>) -> Result<()> {
    fixed_floats(raw, to, || {
        Error::usage(format!("{what} is three numbers: red, green and blue"))
    })
}

fn gaussian_values(c: &mut KindChange, b: &mut GaussianBlur) -> Result<()> {
    take_fields!(c => b; given: strength, vertical_strength, border; taken: split);
    channels(
        "horizontal_channels",
        c.horizontal_channels.take(),
        &mut b.horizontal_channels,
    )?;
    channels(
        "vertical_channels",
        c.vertical_channels.take(),
        &mut b.vertical_channels,
    )
}

fn mosaic_values(c: &mut KindChange, m: &mut MosaicBlur) -> Result<()> {
    take_fields!(c => m;
        given: pixel_frequency, smooth_strength, cell_shape, aliasing, x_offset, y_offset, aspect,
               border, blur_alpha;
        taken: antialias, whole_cells
    );
    fixed_floats(c.position.take(), &mut m.position, || {
        Error::usage("position is two numbers: x and y")
    })
}

fn glow_values(c: &mut KindChange, g: &mut Glow) -> Result<()> {
    take_fields!(c => g;
        given: output, input_alpha, threshold, alpha_threshold, spread, hv_ratio, gain, gamma,
               saturation, secondary_gain, secondary_spread, atmosphere_strength,
               atmosphere_detail, atmosphere_scale, atmosphere_ratio, atmosphere_evolution,
               atmosphere_seethe, framing, composite_type, opacity, recovery;
        taken: secondary, atmosphere, atmosphere_tracked, invert
    );
    color(
        "relative_spread",
        c.relative_spread.take(),
        &mut g.relative_spread,
    )?;
    color("color_filter", c.color_filter.take(), &mut g.color_filter)?;
    color(
        "secondary_color",
        c.secondary_color.take(),
        &mut g.secondary_color,
    )
}

fn grain_values(c: &mut KindChange, g: &mut FilmGrain) -> Result<()> {
    if let Some(preset) = c.preset.take() {
        g.take_preset(preset);
    }
    let stock = g.stock();
    take_fields!(c => g;
        given: grain_composite, opacity, texture, grain_size, grain_aspect, grain_strength,
               offset, symmetry, softness, saturation, detail_loss, shadows, midtones, highlights;
        taken: grain_only, freeze, animate
    );
    color(
        "channel_gains",
        c.channel_gains.take(),
        &mut g.channel_gains,
    )?;
    if g.stock() != stock {
        g.preset = Some(GrainPreset::Custom);
    }
    Ok(())
}

fn vignette_values(c: &mut KindChange, v: &mut Vignette) -> Result<()> {
    take_fields!(c => v;
        given: operating_mode, border_shape, size, rotation, anamorphism, softness, transparency,
               composite_type
    );
    fixed_floats(c.center.take(), &mut v.center, || {
        Error::usage("center is two numbers: x and y")
    })?;
    color("color", c.color.take(), &mut v.color)
}

fn sharpen_values(c: &mut KindChange, s: &mut Sharpen) {
    take_fields!(c => s;
        given: sharpen_amount, fine_detail_size, fine_details, medium_details, large_details,
               sharpen_chroma
    );
}

fn transform_values(c: &mut KindChange, t: &mut ColorSpaceTransform, timeline: TimelineSpace) {
    let old_gammas = (t.input_curve(), t.output_curve());
    let explicit_fwd = c.forward_ootf.is_some();
    let explicit_inv = c.inverse_ootf.is_some();
    take_fields!(c => t;
        given: input_color_space, input_gamma, output_color_space, output_gamma, tone_mapping,
               custom_max_input, max_input, custom_max_output, max_output, adaptation,
               sat_rolloff_start, sat_rolloff_limit, gamut_mapping, saturation_knee,
               saturation_max, forward_ootf, inverse_ootf, white_point_adaptation,
               diffuse_white_203, hdr_standard_conversion
    );
    let new_gammas = (t.input_curve(), t.output_curve());
    if new_gammas != old_gammas {
        let (fwd, inv) =
            crate::color_spaces::auto_ootf(new_gammas.0.on(timeline), new_gammas.1.on(timeline));
        if !explicit_fwd {
            t.forward_ootf = Some(fwd).filter(|&v| v);
        }
        if !explicit_inv {
            t.inverse_ootf = Some(inv).filter(|&v| v);
        }
    }
}

fn applied(e: &Effect, change: &EffectChange, timeline: TimelineSpace) -> Result<Effect> {
    let mut next = e.clone();
    let mut left = change.clone();
    take_fields!(&mut left => &mut next; given: blend; taken: on, use_alpha, render_cache);
    left.mask = None;
    kind_applied(&mut next.kind, &mut left.values, timeline)?;
    if left != EffectChange::default() {
        return Err(Error::invalid(format!(
            "effects.set has a value that a {} doesn't have",
            e.kind().name()
        )));
    }
    Ok(next)
}

pub(super) fn kind_applied(
    kind: &mut EffectKind,
    c: &mut KindChange,
    timeline: TimelineSpace,
) -> Result<()> {
    match kind {
        EffectKind::GaussianBlur(b) => gaussian_values(c, b)?,
        EffectKind::MosaicBlur(m) => mosaic_values(c, m)?,
        EffectKind::Glow(g) => glow_values(c, g)?,
        EffectKind::FilmGrain(g) => grain_values(c, g)?,
        EffectKind::Vignette(v) => vignette_values(c, v)?,
        EffectKind::Sharpen(s) => sharpen_values(c, s),
        EffectKind::ColorSpaceTransform(t) => transform_values(c, t, timeline),
    }
    Ok(())
}

fn named_values(
    e: &Effect,
    change: &EffectChange,
    timeline: TimelineSpace,
) -> Result<Vec<EffectValue>> {
    let values = e.values();
    let probe = |fill: f64| {
        let mut probe = e.clone();
        for v in &values {
            probe.write(*v, if v.switch() { fill } else { f64::NAN });
        }
        applied(&probe, change, timeline)
    };
    let (off, on) = (probe(0.0)?, probe(1.0)?);
    Ok(values
        .into_iter()
        .filter(|v| off.takes(*v) && !off.plain(*v).is_nan() && off.plain(*v) == on.plain(*v))
        .collect())
}

pub(super) fn source_frame(p: &Project, id: &str, at: i64) -> Result<i64> {
    let (ti, ci) = locate(p, id)?;
    Ok(p.tracks.at(ti).clips[ci].content_at(at))
}

pub(super) fn apply_change(
    e: &mut Effect,
    label: &str,
    change: &EffectChange,
    frame: Option<i64>,
    timeline: TimelineSpace,
) -> Result<()> {
    let mut next = applied(e, change, timeline)?;
    let named = named_values(e, change, timeline)?;
    for value in e.keys.iter().map(|k| k.value).filter(|v| named.contains(v)) {
        let Some(frame) = frame else {
            return Err(Error::usage(format!(
                "{label}'s {} has keyframes: give `at` for the keyframe",
                value.name().replace('_', " ")
            )));
        };
        let to = next.point(value);
        if to != e.point_at(value, frame as f64) {
            next.put_point(value, frame, to);
        }
        next.write_point(value, e.point(value));
    }
    *e = effect_checked(&next)?;
    Ok(())
}

pub(super) fn toggle_key(
    e: &mut Effect,
    label: &str,
    frame: i64,
    ease: Option<Ease>,
) -> Result<bool> {
    let keyed = match ease {
        Some(ease) if e.has_key_at(frame) => {
            e.ease_keys(frame, ease);
            true
        }
        Some(_) => {
            return Err(Error::invalid(format!(
                "{label} has no keyframes on source frame {frame}"
            )));
        }
        None => e.toggle_keys(frame),
    };
    *e = effect_checked(e)?;
    Ok(keyed)
}

pub fn set(
    p: &mut Project,
    id: &str,
    n: usize,
    change: &EffectChange,
    mask: Option<&Option<super::motion::EffectMaskPatch>>,
    at: Option<i64>,
) -> Result<()> {
    if *change == EffectChange::default() && mask.is_none() {
        return Err(Error::usage("effects.set needs a value to change"));
    }
    let frame = at.map(|t| source_frame(p, id, t)).transpose()?;
    let old_mask = effects_of(p, id, n)?[n].mask.clone();
    let next_mask = match mask {
        Some(None) => Some(None),
        Some(Some(mp)) => Some(Some(super::motion::apply_mask(
            p,
            id,
            old_mask.as_ref(),
            mp,
        )?)),
        None => None,
    };
    let timeline = crate::render::timeline_colors(p);
    let e = &mut effects_of(p, id, n)?[n];
    if let Some(m) = next_mask {
        e.mask = m;
    }
    apply_change(e, id, change, frame, timeline)
}

pub fn key(p: &mut Project, id: &str, n: usize, at: i64, ease: Option<Ease>) -> Result<Value> {
    let frame = source_frame(p, id, at)?;
    let e = &mut effects_of(p, id, n)?[n];
    let keyed = toggle_key(e, &format!("effect {n} of {id}"), frame, ease)?;
    Ok(json!({ "clip": id, "effect": n, "frame": frame, "keyed": keyed }))
}

pub fn reset(p: &mut Project, id: &str, n: usize) -> Result<()> {
    let e = &mut effects_of(p, id, n)?[n];
    if e.on {
        *e = Effect {
            render_cache: e.render_cache,
            ..e.kind().made()
        };
    }
    Ok(())
}

pub fn remove(p: &mut Project, id: &str, n: usize) -> Result<()> {
    effects_of(p, id, n)?.remove(n);
    tidied(p, id)
}

pub fn shift(p: &mut Project, id: &str, n: usize, to: usize) -> Result<()> {
    let effects = effects_of(p, id, n)?;
    if to >= effects.len() {
        return Err(Error::invalid(format!(
            "{id} has {} effects; `to` counts from 0",
            effects.len()
        )));
    }
    let e = effects.remove(n);
    effects.insert(to, e);
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::model::EffectKind;
    use crate::test_support::Fixture;

    #[test]
    fn cst_gamma_changes_auto_toggle_ootf_and_preserve_explicit_overrides() {
        let mut f = Fixture::new(&[(2.0, false)]);
        let clip = f.append("m1", 0, 24);
        f.ok(json!({
            "method": "effects.add",
            "params": {"clips": clip, "kind": "color_space_transform"}
        }));
        let cst = |f: &Fixture| {
            let e = &f
                .editor
                .project()
                .clip(&clip)
                .unwrap()
                .picture
                .as_ref()
                .unwrap()
                .effects[0];
            let EffectKind::ColorSpaceTransform(t) = &e.kind else {
                panic!("not cst");
            };
            (t.forward(), t.inverse())
        };
        assert_eq!(cst(&f), (false, false));
        f.ok(json!({
            "method": "effects.set",
            "params": {"clip": clip, "effect": 0, "input_gamma": "sony_s_log3"}
        }));
        assert_eq!(cst(&f), (true, false));
        f.ok(json!({
            "method": "effects.set",
            "params": {"clip": clip, "effect": 0, "input_gamma": "gamma24", "output_gamma": "rec2100_st2084_scene"}
        }));
        assert_eq!(cst(&f), (false, true));
        f.ok(json!({
            "method": "effects.set",
            "params": {"clip": clip, "effect": 0, "output_gamma": "rec2100_st2084"}
        }));
        assert_eq!(cst(&f), (false, false));
        f.ok(json!({
            "method": "effects.set",
            "params": {"clip": clip, "effect": 0, "input_gamma": "sony_s_log3", "forward_ootf": false}
        }));
        assert_eq!(cst(&f), (false, false));
    }
}
