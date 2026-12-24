use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    ColorSpaceTransformShown, DynamicZoomSet, DynamicZoomShown, EffectShown, EffectShownValues,
    FilmGrainShown, GaussianBlurShown, GlowShown, InputSizingShown, KeyerShown, LensAnalyzedClip,
    MosaicBlurShown, PictureCropAnswer, PictureGetAnswer, PictureStabilizeAnswer, ReframedClip,
    SharpenShown, StabilizationMotion, StabilizationSet, StabilizationShown, VignetteShown,
};
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{
    Clip, ClipId, ClipResizeFilter, ClipScaling, CompositeMode, Effect, EffectKind, GaussianBlur,
    InputSizing, Picture, PictureTool, Project, SheetId, Stabilization, cleared,
};
use vidcut_project::shared::Shared;

use vidcut_project::lookup::locate;
use vidcut_project::lookup::picture::{checked, stabilization_checked, steadies, takes};

pub(crate) fn ungraded_usual(mut p: Picture, frame: [f64; 2]) -> Option<Shared<Picture>> {
    p.grade = p.grade.filter(|g| !g.is_usual(frame));
    p.stored()
}

pub(crate) fn stabilizable(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    set: &StabilizationSet,
) -> Result<(Vec<vidcut_project::model::Media>, Stabilization)> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    let media = steadies(p, sheet_id, ti, &c)?;
    let old = c.picture.as_ref().and_then(|x| x.stabilization.clone());
    let next = set.on(&old.unwrap_or_default());
    let checked = stabilization_checked(&next)?.unwrap_or_default();
    Ok((media, checked))
}

pub fn stabilized(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    values: Stabilization,
    s: vidcut_project::stabilize::Steadied,
) -> Result<PictureStabilizeAnswer> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
    let mut picture = c.picture.clone().unwrap_or_default();
    picture.stabilization = Some(Stabilization {
        made: Some(s.made),
        ..values
    });
    c.picture = checked(&picture)?;
    let motion = |m: vidcut_project::stabilize::Motion| StabilizationMotion {
        motion: rounded(m.motion),
        shake: rounded(m.shake),
    };
    Ok(PictureStabilizeAnswer {
        clip: id,
        frames: s.frames,
        zoom: rounded(s.zoom),
        before: motion(s.before),
        after: motion(s.after),
    })
}

pub fn reframed(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    moved: vidcut_project::motion::Reframed,
) -> Result<ReframedClip> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
    let frames = c.duration.max(1) as f64;
    let mut picture = c.picture.clone().unwrap_or_default();
    picture.position_y_keys = vidcut_project::keyframes::y_keys(&moved.keys, &moved.y);
    picture.position_keys = moved.keys;
    c.picture = checked(&picture)?;
    let axes = [("pan", moved.axes[0]), ("tilt", moved.axes[1])];
    let axes: Vec<String> = axes
        .iter()
        .filter(|(_, on)| *on)
        .map(|(a, _)| (*a).to_string())
        .collect();
    Ok(ReframedClip {
        clip: id,
        keys: picture.position_keys.len(),
        axes,
        seen: rounded(moved.seen as f64 / frames),
    })
}

fn rounded(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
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
    pub(crate) fn is_empty(&self) -> bool {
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

pub(crate) fn changed(old: &Picture, change: &PictureChange) -> Picture {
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

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    change: &PictureChange,
    at: Option<i64>,
) -> Result<()> {
    if change.is_empty() {
        return Err(Error::usage(NEEDS));
    }
    let mut applied = false;
    let mut missed = false;
    for &id in ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        takes(p, sheet_id, ti, &c)?;
        if change.stabilization.is_some() {
            steadies(p, sheet_id, ti, &c)?;
        }
        let old = c.picture.clone().unwrap_or_default();
        let next = changed(&old, change);
        let frame = at.map(|t| c.content_at(t));
        let mut picture = old.clone();
        let mut wrote = false;
        for v in PictureValue::ALL {
            let was = vidcut_project::keyframes::plain_channel(&old, v);
            let now = vidcut_project::keyframes::plain_channel(&next, v);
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
                vidcut_project::keyframes::write_channel(&mut picture, v, now);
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
                    sheet_id,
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
        p.tracks_mut(sheet_id).clip_mut(ti, ci).picture = picture;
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

pub fn clear(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    tool: Option<PictureTool>,
) -> Result<()> {
    for &id in ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
        let Some(old) = c.picture.take() else {
            continue;
        };
        let kept = match tool {
            Some(t) => cleared(&old, t),
            None => Picture {
                rate: old.rate,
                effects: old.effects.clone(),
                composition: old.composition.clone(),
                grade: old.grade.clone(),
                scaling: old.scaling,
                resize_filter: old.resize_filter,
                input_sizing: old.input_sizing.clone(),
                ..Picture::default()
            },
        };
        c.picture = kept.stored();
    }
    Ok(())
}

pub(crate) fn lens_analyzed(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    distortion: f64,
    at: Option<i64>,
) -> Result<LensAnalyzedClip> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
    let clamped = distortion.clamp(-Picture::DISTORTION, Picture::DISTORTION);
    let mut picture = c.picture.clone().unwrap_or_default();
    picture.lens_correction_off = false;
    if picture.has_keys(PictureValue::Distortion) {
        let effective = at
            .filter(|&t| t >= c.start && t < c.end())
            .unwrap_or_else(|| c.start + (c.duration - 1).max(0) / 2);
        let frame = c.view().content_at(effective);
        picture.put_channel(PictureValue::Distortion, frame, [clamped, 0.0]);
    } else {
        picture.distortion = Some(clamped).filter(|d| *d != 0.0);
    }
    c.picture = checked(&picture)?;
    Ok(LensAnalyzedClip {
        clip: id,
        distortion: clamped,
    })
}

fn input_sizing_shown(s: Option<&InputSizing>) -> InputSizingShown {
    let usual = InputSizing::default();
    let s = s.unwrap_or(&usual);
    let v = &s.values;
    InputSizingShown {
        pan: v.pan,
        tilt: v.tilt,
        zoom: v.zoom,
        rotate: v.rotate,
        width: v.width,
        height: v.height,
        pitch: v.pitch,
        yaw: v.yaw,
        flip_horizontal: v.flip_horizontal,
        flip_vertical: v.flip_vertical,
        keys: s.keys.clone(),
    }
}

fn stabilization_shown(s: Option<&Stabilization>) -> StabilizationShown {
    let usual = Stabilization::default();
    let s = s.unwrap_or(&usual);
    let v = &s.values;
    StabilizationShown {
        on: !s.off,
        mode: v.mode,
        camera_lock: v.camera_lock,
        zoom: v.zoom,
        cropping_ratio: v.cropping_ratio(),
        smooth: v.smooth(),
        strength: v.strength(),
        stabilized: s.made.is_some(),
        changed: s.made.is_some() && !s.ready(),
    }
}

fn effect_shown(e: &Effect) -> EffectShown {
    let values = match &e.kind {
        EffectKind::GaussianBlur(b) => EffectShownValues::GaussianBlur(GaussianBlurShown {
            strength: b.across(),
            split: b.split,
            vertical_strength: b.vertical_strength.unwrap_or(GaussianBlur::STRENGTH),
            horizontal_channels: b.across_channels(),
            vertical_channels: b.down_channels(),
            border: b.edge(),
        }),
        EffectKind::MosaicBlur(m) => EffectShownValues::MosaicBlur(MosaicBlurShown {
            pixel_frequency: m.frequency(),
            smooth_strength: m.smooth(),
            cell_shape: m.shape(),
            aliasing: m.box_size(),
            x_offset: m.offsets()[0],
            y_offset: m.offsets()[1],
            aspect: m.stretch(),
            position: m.place(),
            border: m.edge(),
            antialias: m.antialias,
            blur_alpha: m.blurs_alpha(),
            whole_cells: m.whole_cells,
        }),
        EffectKind::Glow(g) => EffectShownValues::Glow(Box::new(GlowShown {
            output: g.shows(),
            input_alpha: g.alpha(),
            threshold: g.shine(),
            alpha_threshold: g.alpha_shine(),
            spread: g.wide(),
            hv_ratio: g.ratio(),
            relative_spread: g.relative(),
            gain: g.bright(),
            gamma: g.curve(),
            saturation: g.colorful(),
            color_filter: g.filter(),
            secondary: g.secondary,
            secondary_gain: g.second_bright(),
            secondary_spread: g.second_wide(),
            secondary_color: g.second_color(),
            atmosphere: g.atmosphere,
            atmosphere_strength: g.noise_strength(),
            atmosphere_detail: g.noise_detail(),
            atmosphere_scale: g.noise_scale(),
            atmosphere_ratio: g.noise_ratio(),
            atmosphere_evolution: g.noise_evolution(),
            atmosphere_seethe: g.noise_seethe(),
            atmosphere_tracked: g.atmosphere_tracked,
            framing: g.frames(),
            composite_type: g.over(),
            opacity: g.shown(),
            invert: g.invert,
            recovery: g.recovers(),
        })),
        EffectKind::FilmGrain(g) => EffectShownValues::FilmGrain(Box::new(FilmGrainShown {
            preset: g.preset(),
            grain_composite: g.over(),
            opacity: g.shown(),
            grain_only: g.grain_only,
            freeze: g.freeze,
            texture: g.rough(),
            grain_size: g.large(),
            grain_aspect: g.stretch(),
            grain_strength: g.strong(),
            offset: g.middle(),
            symmetry: g.lean(),
            softness: g.soft(),
            saturation: g.colorful(),
            detail_loss: g.lost(),
            channel_gains: g.gains(),
            shadows: g.tones()[0],
            midtones: g.tones()[1],
            highlights: g.tones()[2],
            animate: g.animate,
        })),
        EffectKind::Vignette(v) => EffectShownValues::Vignette(VignetteShown {
            operating_mode: v.mode(),
            border_shape: v.shape(),
            size: v.large(),
            rotation: v.turn(),
            anamorphism: v.stretch(),
            center: v.middle(),
            softness: v.soft(),
            transparency: v.through(),
            color: v.tint(),
            composite_type: v.mixing(),
        }),
        EffectKind::Sharpen(s) => EffectShownValues::Sharpen(SharpenShown {
            sharpen_amount: s.amount(),
            fine_detail_size: s.size(),
            fine_details: s.fine(),
            medium_details: s.medium(),
            large_details: s.large(),
            sharpen_chroma: s.chroma(),
        }),
        EffectKind::ColorSpaceTransform(t) => {
            EffectShownValues::ColorSpaceTransform(Box::new(ColorSpaceTransformShown {
                input_color_space: t.input_space(),
                input_gamma: t.input_curve(),
                output_color_space: t.output_space(),
                output_gamma: t.output_curve(),
                tone_mapping: t.tone(),
                custom_max_input: t.custom_max_in(),
                max_input: t.max_in_nits(),
                custom_max_output: t.custom_max(),
                max_output: t.max_nits(),
                adaptation: t.adapt(),
                sat_rolloff_start: t.rolloff_start(),
                sat_rolloff_limit: t.rolloff_limit(),
                gamut_mapping: t.gamut(),
                saturation_knee: t.sat_knee(),
                saturation_max: t.sat_max(),
                forward_ootf: t.forward(),
                inverse_ootf: t.inverse(),
                white_point_adaptation: t.adapts(),
                diffuse_white_203: t.white_203(),
                hdr_standard_conversion: t.standard_conversion(),
            }))
        }
        EffectKind::Keyer(k) => EffectShownValues::Keyer(KeyerShown {
            strokes: k.strokes.clone(),
            key_width: k.width(),
            softness: k.soft(),
            despill: k.despills(),
            invert: k.invert,
            keyer_output: k.shows(),
            finesse: k.finesse(),
        }),
    };
    EffectShown {
        kind: e.kind(),
        on: e.on,
        blend: e.mixed(),
        use_alpha: e.use_alpha,
        render_cache: e.render_cache,
        mask: e.mask.clone(),
        values,
    }
}

pub fn get(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<PictureGetAnswer> {
    let (ti, ci) = p
        .find_clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    takes(p, sheet_id, ti, &c)?;
    let pic = c.picture.clone().unwrap_or_default();
    let crop = pic.crop;
    Ok(PictureGetAnswer {
        clip: c.id,
        position: pic.place(),
        zoom: pic.scale(),
        zoom_link: pic.zoom_link != Some(false),
        rotation: pic.turn(),
        anchor: pic.pivot(),
        pitch: pic.pitch(),
        yaw: pic.yaw(),
        flip_horizontal: pic.flip_horizontal,
        flip_vertical: pic.flip_vertical,
        transform_off: pic.transform_off,
        crop: PictureCropAnswer {
            left: crop.left,
            right: crop.right,
            top: crop.top,
            bottom: crop.bottom,
            softness: pic.softness(),
        },
        crop_off: pic.crop_off,
        distortion: pic.distortion(),
        lens_correction_off: pic.lens_correction_off,
        dynamic_zoom: pic.dynamic_zoom.as_ref().map(|z| DynamicZoomShown {
            start: z.start,
            end: z.end,
            ease: z.ease,
        }),
        composite_mode: pic.mode(),
        opacity: pic.opaque(),
        scaling: Some(pic.scaling),
        resize_filter: Some(pic.resize_filter),
        stabilization: stabilization_shown(pic.stabilization.as_ref()),
        input_sizing: input_sizing_shown(pic.input_sizing.as_ref()),
        follow: pic.follow.clone(),
        effects: pic.effects.iter().map(effect_shown).collect(),
    })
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

pub(crate) fn violation(p: &Project, sheet_id: &SheetId, ti: usize, c: &Clip) -> Option<String> {
    let picture = c.picture.as_ref()?;
    if let Err(e) = takes(p, sheet_id, ti, c) {
        return Some(e.message);
    }
    if c.generates() && picture.composition.is_some() {
        return Some(format!("{} is a generator, which has no composition", c.id));
    }
    if picture.stabilization.is_some()
        && let Err(e) = steadies(p, sheet_id, ti, c)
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
    None
}

#[cfg(test)]
mod tests {
    use vidcut_project::model::{Picture, PictureTool};

    #[test]
    fn davinci_tone_mapping_serializes_as_davinci() {
        let s = serde_json::to_string(&vidcut_project::model::TransformToneMapping::DaVinci)
            .expect("json");
        assert_eq!(s, "\"davinci\"");
    }

    #[test]
    fn lens_correction_clear_resets_distortion_and_keys_only() {
        let p = Picture {
            distortion: Some(0.4),
            distortion_keys: vec![vidcut_project::model::Keyframe {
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
        let out = vidcut_project::model::working(p);
        assert_eq!(out.distortion, None);
        assert!(!out.lens_correction_off);
    }

    #[test]
    fn lens_distortion_keyframe_interpolates_between_frames() {
        let p = Picture {
            distortion_keys: vec![
                vidcut_project::model::Keyframe {
                    frame: 0,
                    value: -0.2,
                    in_handle: None,
                    out_handle: None,
                    step: None,
                    repeat: None,
                },
                vidcut_project::model::Keyframe {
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
}
