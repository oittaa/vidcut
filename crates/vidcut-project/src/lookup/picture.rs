use crate::model::SheetId;
use serde_json::{Value, json};

use crate::lookup::locate;
use crate::model::{
    Clip, ClipId, DynamicZoom, Effect, EffectKind, GaussianBlur, Project, Stabilization, TrackKind,
    ZoomBox,
};
use vidcut_base::error::{Error, Result};

pub fn steadies(
    p: &Project,
    sheet_id: &SheetId,
    ti: usize,
    c: &Clip,
) -> Result<Vec<crate::model::Media>> {
    takes(p, sheet_id, ti, c)?;
    let shown = match p.clip_played(c) {
        Some(_) if !c.is_generator() => {
            let mut all = Vec::new();
            inside(p, c, &mut all);
            Some(all)
        }
        _ => p
            .clip_media(c)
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
    match p.clip_played(c) {
        Some(k) => {
            for inner in k.contents().tracks.every_clip() {
                inside(p, &inner, all);
            }
        }
        None => {
            if let Some(m) = p.clip_media(c)
                && !all.iter().any(|a| a.id == m.id)
            {
                all.push(m.clone());
            }
        }
    }
}

pub fn reframable(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<crate::model::Media> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = &p.tracks(sheet_id).at(ti).clips[ci];
    takes(p, sheet_id, ti, c)?;
    let media = p
        .clip_media(c)
        .filter(|m| !c.is_block() && m.info.video.is_some() && !m.is_still());
    media.cloned().ok_or_else(|| {
        Error::invalid(format!(
            "{} is not footage: only a clip from a video file is reframed",
            c.id
        ))
    })
}

pub fn has_picture(c: &Clip) -> bool {
    c.video && (c.generator().is_none() || c.draws())
}

pub fn takes_effects(c: &Clip) -> bool {
    has_picture(c) && !c.generates()
}

pub fn takes(p: &Project, sheet_id: &SheetId, ti: usize, c: &Clip) -> Result<()> {
    if c.generator().is_some() && !c.draws() {
        return Err(Error::invalid(format!(
            "{} is a block from another editor's file, which plays as a gap",
            c.id
        )));
    }
    if !c.video || p.tracks(sheet_id).at(ti).kind != TrackKind::Video {
        return Err(Error::invalid(format!("{} has no picture", c.id)));
    }
    Ok(())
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

pub fn lens_analyzable(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
) -> Result<Vec<crate::model::Media>> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = &p.tracks(sheet_id).at(ti).clips[ci];
    steadies(p, sheet_id, ti, c).map_err(|_| {
        Error::invalid(format!(
            "{id} takes no Lens Correction analysis: only a clip of a file or a compound clip does"
        ))
    })
}

fn stabilization_shown(s: Option<&Stabilization>) -> Value {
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

fn effect_shown(e: &Effect) -> Value {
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
