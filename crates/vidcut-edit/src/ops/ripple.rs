use vidcut_base::error::{Error, Result};
use vidcut_project::lookup;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::model::{
    AutoColor, ClipId, ColorSpaceTransform, Copied, CopiedNode, Corrector, Effect, EffectKind,
    EffectMask, FilmGrain, GaussianBlur, Glow, GradeWindow, KeyInput, KeyOutput, Keyer, MosaicBlur,
    Picture, Project, Qualifier, QualifierStroke, Sharpen, SheetId, SoftClip, Vignette,
    WindowShape, custom_handles_empty,
};

use super::grade;

macro_rules! field {
    ($b:expr, $n:expr, $t:expr, $f:ident) => {
        if $b.$f != $n.$f {
            $t.$f.clone_from(&$n.$f);
        }
    };
}

macro_rules! arr {
    ($b:expr, $n:expr, $t:expr, $f:ident) => {
        ripple_slice(&$b.$f, &$n.$f, &mut $t.$f);
    };
}

macro_rules! opt_arr {
    ($b:expr, $n:expr, $t:expr, $f:ident) => {
        ripple_opt(&$b.$f, &$n.$f, &mut $t.$f, |bv, nv, tv| {
            ripple_slice(bv, nv, tv)
        });
    };
}

fn ripple_slice<T: Clone + PartialEq>(b: &[T], n: &[T], t: &mut [T]) {
    if b.len() != n.len() || t.len() != n.len() {
        return;
    }
    for i in 0..n.len() {
        if b[i] != n[i] {
            t[i].clone_from(&n[i]);
        }
    }
}

fn ripple_vec_with<T: Clone + PartialEq>(
    b: &[T],
    n: &[T],
    t: &mut Vec<T>,
    mut elem: impl FnMut(&T, &T, &mut T),
) {
    if b == n {
        return;
    }
    if b.len() != n.len() {
        t.clear();
        t.extend_from_slice(n);
        return;
    }
    for i in 0..n.len() {
        if b[i] != n[i] {
            if let Some(ti) = t.get_mut(i) {
                elem(&b[i], &n[i], ti);
            } else {
                t.clear();
                t.extend_from_slice(n);
                return;
            }
        }
    }
}

fn ripple_opt<T: Clone + PartialEq>(
    b: &Option<T>,
    n: &Option<T>,
    t: &mut Option<T>,
    diff: impl FnOnce(&T, &T, &mut T),
) {
    match (b, n) {
        (Some(bv), Some(nv)) => match t {
            Some(tv) => diff(bv, nv, tv),
            None if bv != nv => *t = Some(nv.clone()),
            None => {}
        },
        (bv, nv) if bv != nv => t.clone_from(nv),
        _ => {}
    }
}

fn ripple_auto_color(b: &AutoColor, n: &AutoColor, t: &mut AutoColor) {
    field!(b, n, t, on);
    arr!(b, n, t, exposure);
    arr!(b, n, t, white);
}

fn ripple_soft_clip(b: &SoftClip, n: &SoftClip, t: &mut SoftClip) {
    if b == n {
        return;
    }
    if b.is_usual() || n.is_usual() {
        *t = *n;
        return;
    }
    arr!(b, n, t, low);
    arr!(b, n, t, low_soft);
    arr!(b, n, t, high);
    arr!(b, n, t, high_soft);
}

fn ripple_corrector(b: &Corrector, n: &Corrector, t: &mut Corrector) {
    arr!(b, n, t, lift);
    arr!(b, n, t, gamma);
    arr!(b, n, t, gain);
    arr!(b, n, t, offset);
    field!(b, n, t, contrast);
    field!(b, n, t, pivot);
    field!(b, n, t, saturation);
    field!(b, n, t, hue);
    field!(b, n, t, lum_mix);
    field!(b, n, t, temp);
    field!(b, n, t, tint);
    field!(b, n, t, color_boost);
    field!(b, n, t, shadows);
    field!(b, n, t, highlights);
    field!(b, n, t, midtone_detail);
    arr!(b, n, t, log_shadow);
    arr!(b, n, t, log_midtone);
    arr!(b, n, t, log_highlight);
    field!(b, n, t, low_range);
    field!(b, n, t, high_range);
    arr!(b, n, t, curves);
    if b.curve_handles != n.curve_handles {
        if custom_handles_empty(&b.curve_handles) || custom_handles_empty(&n.curve_handles) {
            t.curve_handles.clone_from(&n.curve_handles);
        } else {
            for c in 0..b.curve_handles.len() {
                ripple_vec_with(
                    &b.curve_handles[c],
                    &n.curve_handles[c],
                    &mut t.curve_handles[c],
                    |bv, nv, tv| {
                        for j in 0..2 {
                            ripple_slice(&bv[j], &nv[j], &mut tv[j]);
                        }
                    },
                );
            }
        }
    }
    arr!(b, n, t, curve_intensity);
    ripple_soft_clip(&b.soft_clip, &n.soft_clip, &mut t.soft_clip);
    field!(b, n, t, hue_vs_hue);
    field!(b, n, t, hue_vs_sat);
    field!(b, n, t, hue_vs_lum);
    field!(b, n, t, lum_vs_sat);
    field!(b, n, t, sat_vs_sat);
    field!(b, n, t, sat_vs_lum);
    ripple_opt(
        &b.auto_color,
        &n.auto_color,
        &mut t.auto_color,
        ripple_auto_color,
    );
}

fn ripple_key_output(b: &KeyOutput, n: &KeyOutput, t: &mut KeyOutput) {
    if b == n {
        return;
    }
    if b.is_usual() || n.is_usual() {
        *t = *n;
        return;
    }
    field!(b, n, t, gain);
    field!(b, n, t, offset);
    field!(b, n, t, invert);
}

fn ripple_key_input(b: &KeyInput, n: &KeyInput, t: &mut KeyInput) {
    if b == n {
        return;
    }
    if b.is_usual() || n.is_usual() {
        *t = *n;
        return;
    }
    field!(b, n, t, invert);
    field!(b, n, t, mask);
    field!(b, n, t, gain);
    field!(b, n, t, offset);
    field!(b, n, t, blur);
    field!(b, n, t, blur_ratio);
}

fn ripple_stroke(b: &QualifierStroke, n: &QualifierStroke, t: &mut QualifierStroke) {
    field!(b, n, t, add);
    field!(b, n, t, enabled);
    ripple_vec_with(&b.points, &n.points, &mut t.points, |bv, nv, tv| {
        ripple_slice(bv, nv, tv);
    });
    ripple_vec_with(&b.samples, &n.samples, &mut t.samples, |bv, nv, tv| {
        ripple_slice(bv, nv, tv);
    });
    arr!(b, n, t, average);
}

fn ripple_qualifier(b: &Qualifier, n: &Qualifier, t: &mut Qualifier) {
    if b == n {
        return;
    }
    if b.is_usual() || n.is_usual() {
        t.clone_from(n);
        return;
    }
    field!(b, n, t, mode);
    field!(b, n, t, hue_center);
    field!(b, n, t, hue_width);
    field!(b, n, t, hue_soft);
    field!(b, n, t, hue_sym);
    field!(b, n, t, sat_low);
    field!(b, n, t, sat_high);
    field!(b, n, t, sat_low_soft);
    field!(b, n, t, sat_high_soft);
    field!(b, n, t, lum_low);
    field!(b, n, t, lum_high);
    field!(b, n, t, lum_low_soft);
    field!(b, n, t, lum_high_soft);
    field!(b, n, t, red_low);
    field!(b, n, t, red_high);
    field!(b, n, t, red_low_soft);
    field!(b, n, t, red_high_soft);
    field!(b, n, t, green_low);
    field!(b, n, t, green_high);
    field!(b, n, t, green_low_soft);
    field!(b, n, t, green_high_soft);
    field!(b, n, t, blue_low);
    field!(b, n, t, blue_high);
    field!(b, n, t, blue_low_soft);
    field!(b, n, t, blue_high_soft);
    field!(b, n, t, hue);
    field!(b, n, t, sat);
    field!(b, n, t, lum);
    field!(b, n, t, red);
    field!(b, n, t, green);
    field!(b, n, t, blue);
    field!(b, n, t, invert);
    field!(b, n, t, gain);
    field!(b, n, t, offset);
    field!(b, n, t, key_invert);
    field!(b, n, t, mask);
    field!(b, n, t, space_3d);
    field!(b, n, t, mode_3d);
    field!(b, n, t, despill);
    field!(b, n, t, chroma_tolerance);
    field!(b, n, t, chroma_softness);
    field!(b, n, t, adaptive_softness);
    field!(b, n, t, chroma_x);
    field!(b, n, t, chroma_y);
    field!(b, n, t, chroma_angle);
    field!(b, n, t, luma_low_3d);
    field!(b, n, t, luma_high_3d);
    field!(b, n, t, luma_low_soft_3d);
    field!(b, n, t, luma_high_soft_3d);
    ripple_vec_with(&b.strokes, &n.strokes, &mut t.strokes, ripple_stroke);
    field!(b, n, t, blur_radius);
    field!(b, n, t, clean_black);
    field!(b, n, t, clean_white);
    field!(b, n, t, morph_mode);
    field!(b, n, t, morph_radius);
}

fn set_scalar_soft(t: &mut WindowShape, soft: f64) {
    match t {
        WindowShape::Circle { soft: ts }
        | WindowShape::Gradient { soft: ts }
        | WindowShape::Curve { soft: ts, .. } => *ts = soft,
        WindowShape::Linear { .. } | WindowShape::Polygon { .. } => {}
    }
}

fn set_inside_outside(t: &mut WindowShape, inside: Option<f64>, outside: Option<f64>) {
    if let WindowShape::Polygon {
        inside: ti,
        outside: to,
        ..
    }
    | WindowShape::Curve {
        inside: ti,
        outside: to,
        ..
    } = t
    {
        if let Some(v) = inside {
            *ti = v;
        }
        if let Some(v) = outside {
            *to = v;
        }
    }
}

fn ripple_window_shape(b: &WindowShape, n: &WindowShape, t: &mut WindowShape) {
    if b.kind() != n.kind() {
        t.clone_from(n);
        return;
    }
    match (b, n) {
        (
            WindowShape::Linear {
                soft: bs,
                points: bp,
            },
            WindowShape::Linear {
                soft: ns,
                points: np,
            },
        ) => {
            if let WindowShape::Linear {
                soft: ts,
                points: tp,
            } = t
            {
                ripple_slice(bs, ns, ts);
                for i in 0..4 {
                    ripple_slice(&bp[i], &np[i], &mut tp[i]);
                }
            }
        }
        (WindowShape::Circle { soft: bs }, WindowShape::Circle { soft: ns })
        | (WindowShape::Gradient { soft: bs }, WindowShape::Gradient { soft: ns }) => {
            if bs != ns {
                set_scalar_soft(t, *ns);
            }
        }
        (
            WindowShape::Polygon {
                points: bp,
                inside: bi,
                outside: bo,
            },
            WindowShape::Polygon {
                points: np,
                inside: ni,
                outside: no,
            },
        ) => {
            if let WindowShape::Polygon { points: tp, .. } = t {
                ripple_vec_with(bp, np, tp, |bv, nv, tv| ripple_slice(bv, nv, tv));
            }
            set_inside_outside(t, (bi != ni).then_some(*ni), (bo != no).then_some(*no));
        }
        (
            WindowShape::Curve {
                points: bp,
                soft: bs,
                inside: bi,
                outside: bo,
                inner: bin,
                outer: bout,
            },
            WindowShape::Curve {
                points: np,
                soft: ns,
                inside: ni,
                outside: no,
                inner: nin,
                outer: nout,
            },
        ) => {
            if bs != ns {
                set_scalar_soft(t, *ns);
            }
            set_inside_outside(t, (bi != ni).then_some(*ni), (bo != no).then_some(*no));
            if let WindowShape::Curve {
                points: tp,
                inner: tin,
                outer: tout,
                ..
            } = t
            {
                ripple_vec_with(bp, np, tp, |bv, nv, tv| {
                    for j in 0..3 {
                        ripple_slice(&bv[j], &nv[j], &mut tv[j]);
                    }
                });
                ripple_opt(bin, nin, tin, |bv, nv, tv| {
                    ripple_vec_with(bv, nv, tv, |a, b, c| ripple_slice(a, b, c))
                });
                ripple_opt(bout, nout, tout, |bv, nv, tv| {
                    ripple_vec_with(bv, nv, tv, |a, b, c| ripple_slice(a, b, c))
                });
            }
        }
        _ => {}
    }
}

fn ripple_window(b: &GradeWindow, n: &GradeWindow, t: &mut GradeWindow, include_unkeyed: bool) {
    ripple_window_shape(&b.shape, &n.shape, &mut t.shape);
    field!(b, n, t, on);
    field!(b, n, t, name);
    field!(b, n, t, invert);
    field!(b, n, t, mask);
    field!(b, n, t, size);
    field!(b, n, t, aspect);
    field!(b, n, t, pan);
    field!(b, n, t, tilt);
    field!(b, n, t, rotate);
    field!(b, n, t, opacity);
    field!(b, n, t, follow);
    if include_unkeyed {
        field!(b, n, t, track);
        field!(b, n, t, moves);
        field!(b, n, t, keys);
        field!(b, n, t, auto_key);
    }
}

fn ripple_effect_mask(b: &EffectMask, n: &EffectMask, t: &mut EffectMask) {
    field!(b, n, t, on);
    field!(b, n, t, shape);
    if b.center != n.center {
        if b.center == Picture::MIDDLE || n.center == Picture::MIDDLE {
            t.center = n.center;
        } else {
            arr!(b, n, t, center);
        }
    }
    if b.size != n.size {
        if b.size == EffectMask::SIZE || n.size == EffectMask::SIZE {
            t.size = n.size;
        } else {
            arr!(b, n, t, size);
        }
    }
    ripple_vec_with(&b.points, &n.points, &mut t.points, |bv, nv, tv| {
        ripple_slice(bv, nv, tv);
    });
    field!(b, n, t, rotation);
    field!(b, n, t, soft);
    field!(b, n, t, invert);
    field!(b, n, t, follow);
}

fn ripple_gaussian_blur(b: &GaussianBlur, n: &GaussianBlur, t: &mut GaussianBlur) {
    field!(b, n, t, strength);
    field!(b, n, t, split);
    field!(b, n, t, vertical_strength);
    opt_arr!(b, n, t, horizontal_channels);
    opt_arr!(b, n, t, vertical_channels);
    field!(b, n, t, border);
}

fn ripple_mosaic_blur(b: &MosaicBlur, n: &MosaicBlur, t: &mut MosaicBlur) {
    field!(b, n, t, pixel_frequency);
    field!(b, n, t, smooth_strength);
    field!(b, n, t, cell_shape);
    field!(b, n, t, aliasing);
    field!(b, n, t, x_offset);
    field!(b, n, t, y_offset);
    field!(b, n, t, aspect);
    opt_arr!(b, n, t, position);
    field!(b, n, t, border);
    field!(b, n, t, antialias);
    field!(b, n, t, blur_alpha);
    field!(b, n, t, whole_cells);
}

fn ripple_glow(b: &Glow, n: &Glow, t: &mut Glow) {
    field!(b, n, t, output);
    field!(b, n, t, input_alpha);
    field!(b, n, t, threshold);
    field!(b, n, t, alpha_threshold);
    field!(b, n, t, spread);
    field!(b, n, t, hv_ratio);
    opt_arr!(b, n, t, relative_spread);
    field!(b, n, t, gain);
    field!(b, n, t, gamma);
    field!(b, n, t, saturation);
    opt_arr!(b, n, t, color_filter);
    field!(b, n, t, secondary);
    field!(b, n, t, secondary_gain);
    field!(b, n, t, secondary_spread);
    opt_arr!(b, n, t, secondary_color);
    field!(b, n, t, atmosphere);
    field!(b, n, t, atmosphere_strength);
    field!(b, n, t, atmosphere_detail);
    field!(b, n, t, atmosphere_scale);
    field!(b, n, t, atmosphere_ratio);
    field!(b, n, t, atmosphere_evolution);
    field!(b, n, t, atmosphere_seethe);
    field!(b, n, t, atmosphere_tracked);
    field!(b, n, t, framing);
    field!(b, n, t, composite_type);
    field!(b, n, t, opacity);
    field!(b, n, t, invert);
    field!(b, n, t, recovery);
}

fn ripple_film_grain(b: &FilmGrain, n: &FilmGrain, t: &mut FilmGrain) {
    field!(b, n, t, preset);
    field!(b, n, t, grain_composite);
    field!(b, n, t, opacity);
    field!(b, n, t, grain_only);
    field!(b, n, t, freeze);
    field!(b, n, t, texture);
    field!(b, n, t, grain_size);
    field!(b, n, t, grain_aspect);
    field!(b, n, t, grain_strength);
    field!(b, n, t, offset);
    field!(b, n, t, symmetry);
    field!(b, n, t, softness);
    field!(b, n, t, saturation);
    field!(b, n, t, detail_loss);
    opt_arr!(b, n, t, channel_gains);
    field!(b, n, t, shadows);
    field!(b, n, t, midtones);
    field!(b, n, t, highlights);
    field!(b, n, t, animate);
}

fn ripple_vignette(b: &Vignette, n: &Vignette, t: &mut Vignette) {
    field!(b, n, t, operating_mode);
    field!(b, n, t, border_shape);
    field!(b, n, t, size);
    field!(b, n, t, rotation);
    field!(b, n, t, anamorphism);
    opt_arr!(b, n, t, center);
    field!(b, n, t, softness);
    field!(b, n, t, transparency);
    opt_arr!(b, n, t, color);
    field!(b, n, t, composite_type);
}

fn ripple_sharpen(b: &Sharpen, n: &Sharpen, t: &mut Sharpen) {
    field!(b, n, t, sharpen_amount);
    field!(b, n, t, fine_detail_size);
    field!(b, n, t, fine_details);
    field!(b, n, t, medium_details);
    field!(b, n, t, large_details);
    field!(b, n, t, sharpen_chroma);
}

fn ripple_keyer(b: &Keyer, n: &Keyer, t: &mut Keyer) {
    ripple_vec_with(&b.strokes, &n.strokes, &mut t.strokes, ripple_stroke);
    field!(b, n, t, key_width);
    field!(b, n, t, softness);
    field!(b, n, t, despill);
    field!(b, n, t, invert);
    field!(b, n, t, keyer_output);
    field!(b, n, t, morph_mode);
    field!(b, n, t, blur_radius);
    field!(b, n, t, clean_black);
    field!(b, n, t, clean_white);
    field!(b, n, t, black_clip);
    field!(b, n, t, white_clip);
    field!(b, n, t, in_out_ratio);
    field!(b, n, t, morph_radius);
}

fn ripple_cst(b: &ColorSpaceTransform, n: &ColorSpaceTransform, t: &mut ColorSpaceTransform) {
    field!(b, n, t, input_color_space);
    field!(b, n, t, input_gamma);
    field!(b, n, t, output_color_space);
    field!(b, n, t, output_gamma);
    field!(b, n, t, tone_mapping);
    field!(b, n, t, custom_max_input);
    field!(b, n, t, max_input);
    field!(b, n, t, custom_max_output);
    field!(b, n, t, max_output);
    field!(b, n, t, adaptation);
    field!(b, n, t, sat_rolloff_start);
    field!(b, n, t, sat_rolloff_limit);
    field!(b, n, t, gamut_mapping);
    field!(b, n, t, saturation_knee);
    field!(b, n, t, saturation_max);
    field!(b, n, t, forward_ootf);
    field!(b, n, t, inverse_ootf);
    field!(b, n, t, white_point_adaptation);
    field!(b, n, t, diffuse_white_203);
    field!(b, n, t, hdr_standard_conversion);
}

fn effect_kind_tag(e: Option<&Effect>) -> Option<std::mem::Discriminant<EffectKind>> {
    e.map(|x| std::mem::discriminant(&x.kind))
}

fn ripple_effect_kind(b: &EffectKind, n: &EffectKind, t: &mut EffectKind) {
    match (b, n, t) {
        (
            EffectKind::GaussianBlur(bv),
            EffectKind::GaussianBlur(nv),
            EffectKind::GaussianBlur(tv),
        ) => ripple_gaussian_blur(bv, nv, tv),
        (EffectKind::MosaicBlur(bv), EffectKind::MosaicBlur(nv), EffectKind::MosaicBlur(tv)) => {
            ripple_mosaic_blur(bv, nv, tv)
        }
        (EffectKind::Glow(bv), EffectKind::Glow(nv), EffectKind::Glow(tv)) => {
            ripple_glow(bv, nv, tv)
        }
        (EffectKind::FilmGrain(bv), EffectKind::FilmGrain(nv), EffectKind::FilmGrain(tv)) => {
            ripple_film_grain(bv, nv, tv)
        }
        (EffectKind::Vignette(bv), EffectKind::Vignette(nv), EffectKind::Vignette(tv)) => {
            ripple_vignette(bv, nv, tv)
        }
        (EffectKind::Sharpen(bv), EffectKind::Sharpen(nv), EffectKind::Sharpen(tv)) => {
            ripple_sharpen(bv, nv, tv)
        }
        (
            EffectKind::ColorSpaceTransform(bv),
            EffectKind::ColorSpaceTransform(nv),
            EffectKind::ColorSpaceTransform(tv),
        ) => ripple_cst(bv, nv, tv),
        (EffectKind::Keyer(bv), EffectKind::Keyer(nv), EffectKind::Keyer(tv)) => {
            ripple_keyer(bv, nv, tv)
        }
        _ => {}
    }
}

fn ripple_effect(b: &Option<Effect>, n: &Option<Effect>, t: &mut Option<Effect>) {
    let b_tag = effect_kind_tag(b.as_ref());
    let n_tag = effect_kind_tag(n.as_ref());
    if b_tag != n_tag {
        t.clone_from(n);
        return;
    }
    if effect_kind_tag(t.as_ref()) != n_tag {
        return;
    }
    if let (Some(be), Some(ne), Some(te)) = (b, n, t) {
        field!(be, ne, te, on);
        field!(be, ne, te, blend);
        field!(be, ne, te, use_alpha);
        field!(be, ne, te, render_cache);
        ripple_opt(&be.mask, &ne.mask, &mut te.mask, ripple_effect_mask);
        field!(be, ne, te, keys);
        ripple_effect_kind(&be.kind, &ne.kind, &mut te.kind);
    }
}

fn same_except_kept(a: &CopiedNode, b: &CopiedNode) -> bool {
    a.values == b.values
        && a.keys == b.keys
        && a.animated == b.animated
        && a.key == b.key
        && a.key_input == b.key_input
        && a.qualifier == b.qualifier
        && a.windows == b.windows
        && a.effect == b.effect
        && a.shared == b.shared
}

fn apply(b: &CopiedNode, n: &CopiedNode, t: &mut CopiedNode) {
    ripple_corrector(&b.values, &n.values, &mut t.values);
    let keys_whole = b.keys != n.keys;
    if keys_whole {
        t.keys.clone_from(&n.keys);
    } else {
        for k in &mut t.keys {
            ripple_corrector(&b.values, &n.values, &mut k.values);
            ripple_key_output(&b.key, &n.key, &mut k.key);
            ripple_key_input(&b.key_input, &n.key_input, &mut k.key_input);
            ripple_qualifier(&b.qualifier, &n.qualifier, &mut k.qualifier);
        }
    }
    field!(b, n, t, animated);
    ripple_key_output(&b.key, &n.key, &mut t.key);
    ripple_key_input(&b.key_input, &n.key_input, &mut t.key_input);
    ripple_qualifier(&b.qualifier, &n.qualifier, &mut t.qualifier);
    if b.windows.len() == n.windows.len() {
        for (i, (bw, nw)) in b.windows.iter().zip(&n.windows).enumerate() {
            if bw == nw {
                continue;
            }
            let Some(tw) = t.windows.get_mut(i) else {
                t.windows.clone_from(&n.windows);
                break;
            };
            let w_keys_whole = bw.keys != nw.keys;
            ripple_window(bw, nw, tw, true);
            if !w_keys_whole {
                for k in &mut tw.keys {
                    ripple_window(bw, nw, &mut k.window, false);
                }
            }
        }
    } else if b.windows != n.windows {
        t.windows.clone_from(&n.windows);
    }
    ripple_effect(&b.effect, &n.effect, &mut t.effect);
    field!(b, n, t, shared);
}

pub fn ripple(
    p: &mut Project,
    sheet_id: &SheetId,
    from: &GradeOf,
    n: u32,
    before: &Copied<CopiedNode>,
    to: &[GradeOf],
) -> Result<Vec<ClipId>> {
    let timeline = |o: &GradeOf| matches!(o, GradeOf::Timeline);
    if timeline(from) || to.iter().any(timeline) {
        return Err(Error::invalid(
            "a ripple goes from a clip grade to clip grades",
        ));
    }
    let now = lookup::grade::copy(p, sheet_id, from, n)?.raw().clone();
    let was = before.onto(p, grade::shown_file(p, sheet_id, from));
    if same_except_kept(&was, &now) {
        return Ok(Vec::new());
    }
    let mut rippled = Vec::new();
    for one in to.iter().filter(|o| *o != from) {
        let GradeOf::Clip(id, _) = *one else {
            continue;
        };
        let g = lookup::grade::stored(p, sheet_id, one)?;
        if g.corrector(n).is_none() || g.node(n).is_some_and(|d| d.locked) {
            continue;
        }
        let mut settings = lookup::grade::copy(p, sheet_id, one, n)?.raw().clone();
        apply(&was, &now, &mut settings);
        let settings = Copied::new(settings, p.fps());
        grade::paste(p, sheet_id, std::slice::from_ref(one), n, &settings)?;
        rippled.push(id);
    }
    Ok(rippled)
}
