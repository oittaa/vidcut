use vidcut_project::grade::{
    Key, KeyFold, MASK_TINT, MASK_TINT_LEVEL, MATTE_BLUR_STEP, MATTE_RADIUS_STEP, Masking,
    Qualifying, key_blur_spread,
};
use vidcut_project::model::{
    KeyOutput, KeyerFinesse, MaskFinesse, MaskStroke, MatteTiming, MatteTransform, MediaId,
    MorphMode, MorphShape, QUALIFIER_CHROMA, QUALIFIER_LUM_MIDDLE, QUALIFIER_LUM_SCALE,
    QUALIFIER_LUMA, QUALIFIER_SAT_SCALE, Qualifier, QualifierMode,
};
use vidcut_project::window_key::{
    CURVE_SAMPLE, FAR_OUTSIDE, Keying, Outline as WindowOutline, Shaped, texel_map,
};

use super::super::{Gpu, begin};
use super::{
    BORDER_CLAMP, Pass, REACH, Spare, StoragePool, Texture, Views, blurred_between, cells_buffer,
    draw_step, flag, float_bytes, passes, passes_within, spare_ready,
};

pub(super) const KEY_SLOTS: [u32; 2] = [8, 9];

const QUALIFIER_BLUR_MOST: f64 = 4.0;

const MORPH_DIRECT_MAX: f64 = 8.0;

const CURVE_CHANNELS: usize = 4;

const NO_CHANNEL: f64 = -1.0;

const WINDOW_CELLS: usize = 23;

const WINDOW_TRACK: usize = 14;

const WINDOW_INVERT: u32 = 1;

const WINDOW_MASK: u32 = 2;

const WINDOW_STARTS: u32 = 4;

const WINDOW_ENDS: u32 = 8;

pub(in super::super) struct MatteTexture {
    pub(super) media: Option<MediaId>,
    pub(super) timing: MatteTiming,
    pub(super) alpha: bool,
    pub(super) size: (u32, u32),
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) kept: Option<wgpu::Buffer>,
}

impl MatteTexture {
    pub(super) fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut matte"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Self {
            media: None,
            timing: MatteTiming::default(),
            alpha: false,
            size,
            texture,
            view,
            kept: None,
        }
    }
}

pub(super) struct Spot {
    map: [f64; 9],
    matte_locked: [f64; 8],
    matte_free: [f64; 8],
    frame: [f64; 2],
}

impl Spot {
    pub(super) fn of(back: &[f64; 8], matte_free: [f64; 8], frame: [f64; 2]) -> Self {
        Self {
            map: texel_map(back, frame),
            matte_locked: *back,
            matte_free,
            frame,
        }
    }

    pub(super) fn shot(back: &[f64; 8], matte_back: [f64; 8], frame: [f64; 2]) -> Self {
        Self {
            map: texel_map(back, frame),
            matte_locked: matte_back,
            matte_free: matte_back,
            frame,
        }
    }
}

fn frame_map(back: &[f64; 8], [w, h]: [f64; 2]) -> [f64; 9] {
    let [a, b, e, c, d, f, g, k] = *back;
    [w * a, w * b, w * e, h * c, h * d, h * f, g, k, 1.0]
}

pub(super) fn matte_map(spot: &Spot, transform: Option<&MatteTransform>) -> [f64; 9] {
    let [w, h] = spot.frame;
    match transform {
        None => frame_map(&spot.matte_locked, [w, h]),
        Some(tr) => {
            let [a, b, e, c, d, f, g, k] = spot.matte_free;
            let px_to_frame = [w * a, w * b, w * e, h * c, h * d, h * f, g, k];
            let sized = vidcut_project::place::sized_back(&tr.as_sizing(), (w, h));
            let m = vidcut_project::place::chain(&px_to_frame, &sized);
            [m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], 1.0]
        }
    }
}

pub(super) fn key_parts<'a>(key: &Key, at: &[&'a Texture]) -> (f64, Option<&'a wgpu::TextureView>) {
    match *key {
        Key::Flat(k) => (k, None),
        Key::Map(r) => (1.0, Some(&at[r].view)),
    }
}

fn window_cells(shaped: &[&Shaped], channel: &dyn Fn(usize) -> f64) -> (Vec<f64>, f64) {
    let mut points: Vec<f64> = Vec::new();
    let mut cells: Vec<f64> = Vec::new();
    for (i, s) in shaped.iter().enumerate() {
        let flags = [
            (s.invert, WINDOW_INVERT),
            (s.mask, WINDOW_MASK),
            (s.starts, WINDOW_STARTS),
            (s.ends, WINDOW_ENDS),
        ];
        let flags: u32 = flags.iter().filter(|(on, _)| *on).map(|(_, bit)| bit).sum();
        let mut c = [0.0; WINDOW_CELLS];
        c[1..7].copy_from_slice(&[
            f64::from(flags),
            s.opacity,
            s.turn[0],
            s.turn[1],
            s.middle[0],
            s.middle[1],
        ]);
        let mut placed = |list: &[[f64; 2]]| {
            let first = (points.len() / 2) as f64;
            points.extend(list.iter().flatten());
            [first, list.len() as f64]
        };
        let (kind, shape): (f64, Vec<f64>) = match &s.outline {
            WindowOutline::Circle {
                radius,
                soft,
                shrink,
            } => (0.0, vec![*radius, *soft, shrink[0], shrink[1]]),
            WindowOutline::Linear {
                quad, ramp, inside, ..
            } => {
                let [first, _] = placed(quad);
                let mut v = ramp.to_vec();
                v.extend([first, *inside]);
                (1.0, v)
            }
            WindowOutline::Polygon {
                points: corners,
                inside,
                outside,
            } => {
                let [first, n] = placed(corners);
                (2.0, vec![*inside, *outside, first, n, FAR_OUTSIDE])
            }
            WindowOutline::Curve { inner, outer, .. } => {
                let [a, na] = placed(inner);
                let [b, nb] = match outer == inner {
                    true => [a, na],
                    false => placed(outer),
                };
                (4.0, vec![a, na, b, nb, CURVE_SAMPLE, channel(i)])
            }
            WindowOutline::Gradient { soft } => (3.0, vec![*soft, 0.0, 0.0, 0.0]),
        };
        c[0] = kind;
        c[7..7 + shape.len()].copy_from_slice(&shape);
        c[WINDOW_TRACK..].copy_from_slice(&s.track);
        cells.extend(c);
    }
    let start = points.len() as f64;
    points.extend(cells);
    (points, start)
}

fn window_bytes(
    spot: &Spot,
    (count, start): (usize, f64),
    (held, ends, output): (bool, bool, KeyOutput),
) -> Vec<u8> {
    let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = spot.map;
    float_bytes(&[
        m0,
        m1,
        m2,
        count as f64,
        m3,
        m4,
        m5,
        start,
        m6,
        m7,
        m8,
        flag(held),
        output.gain,
        output.offset,
        flag(output.invert),
        flag(!ends),
    ])
}

fn texel_spread(spot: &Spot, (w, h): (u32, u32), blur: f64) -> [f64; 2] {
    let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = spot.map;
    let at = |x: f64, y: f64| {
        let z = m6 * x + m7 * y + m8;
        [(m0 * x + m1 * y + m2) / z, (m3 * x + m4 * y + m5) / z]
    };
    let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
    let [q, qx, qy] = [at(cx, cy), at(cx + 1.0, cy), at(cx, cy + 1.0)];
    let [a, c] = [qx[0] - q[0], qx[1] - q[1]];
    let [b, d] = [qy[0] - q[0], qy[1] - q[1]];
    let det = a * d - b * c;
    if !det.is_finite() || det.abs() < f64::EPSILON {
        return [0.0; 2];
    }
    [blur * d.hypot(b) / det.abs(), blur * c.hypot(a) / det.abs()]
}

fn curve_blur(s: &Shaped) -> f64 {
    match &s.outline {
        WindowOutline::Curve { blur, inner, .. } if inner.len() >= 3 => *blur,
        _ => 0.0,
    }
}

fn curves_blurred<'a>(
    gpu: &Gpu,
    storage: &mut StoragePool,
    (soft, spot): (&[&Shaped], &Spot),
    scratch: &'a [Texture; 2],
    encoder: &mut wgpu::CommandEncoder,
) -> &'a Texture {
    let size = scratch[0].texture.size();
    let size = (size.width, size.height);
    let (floats, start) = window_cells(soft, &|_| NO_CHANNEL);
    let buffer = cells_buffer(gpu, storage, &floats);
    let how = (false, true, KeyOutput::default());
    let bytes = window_bytes(spot, (soft.len(), start), how);
    let views = Views {
        cells: Some(&buffer),
        ..Views::same(&scratch[1].view)
    };
    let drawn = (&gpu.blur().window_curves, &bytes[..]);
    draw_step(gpu, drawn, views, &scratch[0].view, encoder);
    let mut across = [0.0; CURVE_CHANNELS];
    let mut down = [0.0; CURVE_CHANNELS];
    for (c, s) in soft.iter().enumerate() {
        [across[c], down[c]] = texel_spread(spot, size, curve_blur(s));
    }
    let ways: Vec<(Pass, bool)> = (passes(across).into_iter().map(|p| (p, false)))
        .chain(passes(down).into_iter().map(|p| (p, true)))
        .collect();
    let textures = (&scratch[0], &scratch[1]);
    blurred_between(
        gpu,
        (&ways, BORDER_CLAMP),
        ([0.0; 4], [0.0; 4]),
        textures,
        encoder,
    )
}

fn key_runs(shaped: &[Shaped]) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let (mut start, mut count) = (0, 0);
    for (i, s) in shaped.iter().enumerate() {
        if curve_blur(s) > 0.0 {
            if count == CURVE_CHANNELS {
                runs.push(start..i);
                (start, count) = (i, 0);
            }
            count += 1;
        }
    }
    runs.push(start..shaped.len());
    runs
}

pub(super) fn key_into(
    gpu: &Gpu,
    to: &Texture,
    (keying, spot): (&Keying, &Spot),
    (scratch, spare, storage): (&[Texture; 2], &mut Spare, &mut StoragePool),
    encoder: &mut wgpu::CommandEncoder,
) {
    let shaped = keying.shaped(spot.frame);
    let runs = key_runs(&shaped);
    let size = to.texture.size();
    let size = (size.width, size.height);
    if runs.len() > 1 {
        spare_ready(gpu, spare, size, KEY_SLOTS);
    }
    let held = KEY_SLOTS.map(|slot| spare.peek(&(size.0, size.1, slot)));
    let mut state: Option<&Texture> = None;
    for (j, run) in runs.iter().enumerate() {
        let part: Vec<&Shaped> = shaped[run.clone()].iter().collect();
        let soft: Vec<&Shaped> = (part.iter().copied())
            .filter(|s| curve_blur(s) > 0.0)
            .collect();
        let curves = (!soft.is_empty())
            .then(|| curves_blurred(gpu, storage, (&soft, spot), scratch, encoder));
        let channel = |i: usize| match curve_blur(part[i]) > 0.0 {
            true => (part[..i].iter().filter(|s| curve_blur(s) > 0.0)).count() as f64,
            false => NO_CHANNEL,
        };
        let (floats, start) = window_cells(&part, &channel);
        let buffer = cells_buffer(gpu, storage, &floats);
        let ends = j + 1 == runs.len();
        let how = (state.is_some(), ends, keying.output);
        let bytes = window_bytes(spot, (part.len(), start), how);
        let dummy = curves.unwrap_or(&scratch[0]);
        let out = match (ends, held[j % 2]) {
            (false, Some(t)) => t,
            _ => to,
        };
        let views = Views {
            source: &dummy.view,
            start: &state.unwrap_or(dummy).view,
            second: &dummy.view,
            mask: &dummy.view,
            cells: Some(&buffer),
        };
        let drawn = (&gpu.blur().window_key, &bytes[..]);
        draw_step(gpu, drawn, views, &out.view, encoder);
        state = Some(out);
    }
}

pub(super) fn key_fold_into(
    gpu: &Gpu,
    to: &Texture,
    (acc, input, fold): (&Key, &Key, &KeyFold),
    (at, dummy): (&[&Texture], &Texture),
    encoder: &mut wgpu::CommandEncoder,
) {
    let part = |key: &Key| match *key {
        Key::Flat(v) => (v, false, &dummy.view),
        Key::Map(r) => (0.0, true, &at[r].view),
    };
    let ((a, a_map, start), (k, k_map, source)) = (part(acc), part(input));
    let (finish, (first, out)) = match fold.finish {
        Some(f) => (true, f),
        None => (false, (false, KeyOutput::default())),
    };
    let bytes = float_bytes(&[
        fold.gain,
        fold.offset,
        flag(fold.invert),
        flag(fold.matte),
        a,
        flag(a_map),
        k,
        flag(k_map),
        flag(finish),
        flag(first),
        out.gain,
        out.offset,
        flag(out.invert),
        flag(fold.alone),
        0.0,
        0.0,
    ]);
    let views = Views::with(source, start);
    draw_step(
        gpu,
        (&gpu.blur().key_fold, &bytes[..]),
        views,
        &to.view,
        encoder,
    );
}

fn key_fold_single_into(
    gpu: &Gpu,
    on: &Texture,
    (alone, output): (bool, Option<KeyOutput>),
    scratch: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    let (finish, out) = match output {
        Some(out) => (true, out),
        None => (false, KeyOutput::default()),
    };
    let bytes = float_bytes(&[
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        flag(finish),
        1.0,
        out.gain,
        out.offset,
        flag(out.invert),
        flag(alone),
        0.0,
        0.0,
    ]);
    draw_step(
        gpu,
        (&gpu.blur().key_fold, &bytes[..]),
        Views::same(&on.view),
        &scratch.view,
        encoder,
    );
    encoder.copy_texture_to_texture(
        scratch.texture.as_image_copy(),
        on.texture.as_image_copy(),
        on.texture.size(),
    );
}

fn key_clean_into(
    gpu: &Gpu,
    on: &Texture,
    (amount, white, spot): (f64, bool, &Spot),
    scratch: &[Texture; 2],
    encoder: &mut wgpu::CommandEncoder,
) {
    let (b, w) = Qualifier::clean_params(amount);
    let sigma = Qualifier::clean_sigma(spot.frame);
    let size = on.texture.size();
    let [sx, sy] = texel_spread(spot, (size.width, size.height), sigma);
    let low = if sx.max(sy) > 0.0 {
        encoder.copy_texture_to_texture(
            on.texture.as_image_copy(),
            scratch[0].texture.as_image_copy(),
            size,
        );
        spread_within_into(
            gpu,
            &scratch[0],
            ([sigma, sigma], spot),
            &scratch[1],
            QUALIFIER_BLUR_MOST,
            encoder,
        );
        &scratch[0].view
    } else {
        &on.view
    };
    let bytes = float_bytes(&[b, w, flag(white), 0.0]);
    let views = Views::with(&on.view, low);
    draw_step(
        gpu,
        (&gpu.blur().key_clean, &bytes[..]),
        views,
        &scratch[1].view,
        encoder,
    );
    encoder.copy_texture_to_texture(
        scratch[1].texture.as_image_copy(),
        on.texture.as_image_copy(),
        size,
    );
}

fn key_morph_disk_into(
    gpu: &Gpu,
    on: &Texture,
    (mode, radius_px, spot): (MorphMode, u32, &Spot),
    scratch: &[Texture; 2],
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = on.texture.size();
    let [rx, ry] = texel_spread(spot, (size.width, size.height), f64::from(radius_px));
    if rx.max(ry) < 1.0 {
        return;
    }
    let ways: &[bool] = match mode {
        MorphMode::Shrink => &[false],
        MorphMode::Grow => &[true],
        MorphMode::Opening => &[false, true],
        MorphMode::Closing => &[true, false],
    };
    let use_bounds = rx.max(ry) > MORPH_DIRECT_MAX;
    for &grow in ways {
        let bounds = if use_bounds {
            let h_bytes = float_bytes(&[rx, ry, 0.0, 0.0]);
            draw_step(
                gpu,
                (&gpu.blur().key_morph_box, &h_bytes[..]),
                Views::same(&on.view),
                &scratch[1].view,
                encoder,
            );
            let v_bytes = float_bytes(&[rx, ry, 1.0, 0.0]);
            draw_step(
                gpu,
                (&gpu.blur().key_morph_box, &v_bytes[..]),
                Views::same(&scratch[1].view),
                &scratch[0].view,
                encoder,
            );
            &scratch[0].view
        } else {
            &on.view
        };
        let bytes = float_bytes(&[rx, ry, flag(use_bounds), flag(grow)]);
        draw_step(
            gpu,
            (&gpu.blur().key_morph_disk, &bytes[..]),
            Views::with(&on.view, bounds),
            &scratch[1].view,
            encoder,
        );
        encoder.copy_texture_to_texture(
            scratch[1].texture.as_image_copy(),
            on.texture.as_image_copy(),
            size,
        );
    }
}

pub(super) fn qualified_into(
    gpu: &Gpu,
    storage: &mut StoragePool,
    (from, to): (&Texture, &Texture),
    (q, (count, strokes)): (&Qualifier, (u32, &[f32])),
    (out_mode, out): (f64, KeyOutput),
    encoder: &mut wgpu::CommandEncoder,
) {
    let [hue, sat, lum] = [q.hue_edges(), q.sat_edges(), q.lum_edges()];
    let [r, g, b] = QUALIFIER_LUMA;
    let [cr, cb] = QUALIFIER_CHROMA;
    let [one, two, three] = q.parts();
    let mode = match q.mode {
        QualifierMode::Rgb => [1.0, 0.0, 0.0, 0.0],
        QualifierMode::ThreeD => [
            2.0,
            f64::from(q.space_3d.code()),
            f64::from(count),
            flag(q.mode_3d == vidcut_project::model::Qualifier3dMode::Luma),
        ],
        QualifierMode::Hsl | QualifierMode::Lum => [0.0; 4],
    };
    let owned = (!strokes.is_empty()).then(|| {
        let cells: Vec<u8> = strokes.iter().flat_map(|v| v.to_le_bytes()).collect();
        storage.upload(gpu, "vidcut qualifier strokes", &cells)
    });
    let buffer = owned.as_ref().unwrap_or(&gpu.blur().empty_strokes);
    let mut values = Vec::with_capacity(44);
    values.extend_from_slice(&hue);
    values.extend_from_slice(&sat);
    values.extend_from_slice(&lum);
    values.extend_from_slice(&[flag(one), flag(two), flag(three), flag(q.invert)]);
    values.extend_from_slice(&[r, g, b, QUALIFIER_LUM_SCALE]);
    values.extend_from_slice(&[cr, cb, QUALIFIER_SAT_SCALE, QUALIFIER_LUM_MIDDLE]);
    values.extend_from_slice(&[out_mode, out.gain, out.offset, flag(out.invert)]);
    for edges in q.rgb_edges() {
        values.extend_from_slice(&edges);
    }
    values.extend_from_slice(&mode);
    let bytes = float_bytes(&values);
    let views = Views {
        cells: Some(buffer),
        ..Views::same(&from.view)
    };
    let step = (&gpu.blur().key_qualify, &bytes[..]);
    draw_step(gpu, step, views, &to.view, encoder);
}

fn cleaned_into(
    gpu: &Gpu,
    on: &Texture,
    (q, spot): (&Qualifier, &Spot),
    scratch: &[Texture; 2],
    encoder: &mut wgpu::CommandEncoder,
) {
    if q.clean_black > 0.0 {
        key_clean_into(gpu, on, (q.clean_black, false, spot), scratch, encoder);
    }
    if q.clean_white > 0.0 {
        key_clean_into(gpu, on, (q.clean_white, true, spot), scratch, encoder);
    }
    let radius = Qualifier::morph_radius_px(q.morph_radius, spot.frame[1]);
    if radius > 0 {
        key_morph_disk_into(gpu, on, (q.morph_mode, radius, spot), scratch, encoder);
    }
}

pub(super) fn matte_refined(
    gpu: &Gpu,
    on: &Texture,
    (f, spot): (&KeyerFinesse, &Spot),
    scratch: &[Texture; 2],
    encoder: &mut wgpu::CommandEncoder,
) {
    let sigma = Qualifier::blur_sigma(f.blur_radius, spot.frame[1]);
    if sigma > 0.0 {
        let how = ([sigma; 2], spot);
        spread_within_into(gpu, on, how, &scratch[0], QUALIFIER_BLUR_MOST, encoder);
    }
    let q = Qualifier {
        clean_black: f.clean_black,
        clean_white: f.clean_white,
        morph_mode: f.morph_mode,
        morph_radius: f.morph_radius,
        ..Default::default()
    };
    cleaned_into(gpu, on, (&q, spot), scratch, encoder);
    let levels = MaskFinesse {
        in_out_ratio: f.in_out_ratio,
        black_clip: f.black_clip,
        white_clip: f.white_clip,
        ..Default::default()
    };
    finesse_into(gpu, on, (&levels, spot), &scratch[0], encoder);
}

pub(super) fn key_qualify_into(
    gpu: &Gpu,
    storage: &mut StoragePool,
    (from, to): (&Texture, &Texture),
    (how, spot): (&Qualifying, &Spot),
    scratch: &[Texture; 2],
    encoder: &mut wgpu::CommandEncoder,
) {
    let q = &how.qualifier;
    let blur_sigma = Qualifier::blur_sigma(q.blur_radius, spot.frame[1]);
    let morph_px = Qualifier::morph_radius_px(q.morph_radius, spot.frame[1]);
    let has_blur = blur_sigma > 0.0;
    let has_clean_white = q.clean_white > 0.0;
    let has_clean_black = q.clean_black > 0.0;
    let has_morph = morph_px > 0;
    let has_post_phi = has_clean_white || has_clean_black || has_morph;
    let (out_mode, out, mut output_done) = match (has_blur, has_post_phi, how.phi, how.output) {
        (false, false, false, None) => (0.0, KeyOutput::default(), true),
        (false, false, false, Some(out)) => (1.0, out, true),
        (false, false, true, Some(out)) => (2.0, out, true),
        (false, false, true, None) => (3.0, KeyOutput::default(), true),
        (false, true, true, _) => (3.0, KeyOutput::default(), false),
        (false, true, false, _) | (true, ..) => (0.0, KeyOutput::default(), false),
    };
    let (count, strokes) = match q.mode {
        QualifierMode::ThreeD => q.pack_three_d_strokes(),
        _ => (0, Vec::new()),
    };
    let key = (q, (count, &strokes[..]));
    qualified_into(gpu, storage, (from, to), key, (out_mode, out), encoder);
    if has_blur {
        spread_within_into(
            gpu,
            to,
            ([blur_sigma, blur_sigma], spot),
            &scratch[0],
            QUALIFIER_BLUR_MOST,
            encoder,
        );
        if how.phi {
            let final_out = (!has_post_phi).then_some(how.output).flatten();
            key_fold_single_into(gpu, to, (false, final_out), &scratch[0], encoder);
            if !has_post_phi {
                output_done = true;
            }
        }
    }
    cleaned_into(gpu, to, (q, spot), scratch, encoder);
    if !output_done
        && let Some(out) = how.output
        && !out.is_usual()
    {
        key_fold_single_into(gpu, to, (true, Some(out)), &scratch[0], encoder);
    }
}

pub(super) fn mask_into(
    gpu: &Gpu,
    storage: &mut StoragePool,
    masks: &vidcut_project::masks::MaskMaps,
    to: &Texture,
    (masking, spot): (&Masking, &Spot),
    scratch: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    let maps: Vec<_> = (masking.maps.iter())
        .filter_map(|name| masks.get(name))
        .collect();
    let mut cells: Vec<u8> = maps
        .iter()
        .flat_map(|m| m.iter().flat_map(|v| v.to_le_bytes()))
        .collect();
    cells.extend(float_bytes(&stroke_cells(&masking.strokes, spot.frame)));
    if cells.is_empty() {
        cells.extend(0f32.to_le_bytes());
    }
    let buffer = storage.upload(gpu, "vidcut masks", &cells);
    let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = spot.map;
    let [w, h] = spot.frame;
    let count = maps.len() as f64;
    let strokes = masking.strokes.len() as f64;
    let bytes = float_bytes(&[
        m0,
        m1,
        m2,
        0.0,
        m3,
        m4,
        m5,
        0.0,
        m6,
        m7,
        m8,
        0.0,
        w,
        h,
        count,
        0.0,
        strokes,
        flag(masking.whole),
        0.0,
        0.0,
    ]);
    let views = Views {
        cells: Some(&buffer),
        ..Views::same(&scratch.view)
    };
    draw_step(
        gpu,
        (&gpu.blur().mask_key, &bytes[..]),
        views,
        &to.view,
        encoder,
    );
    finesse_into(gpu, to, (&masking.finesse, spot), scratch, encoder);
}

fn stroke_cells(strokes: &[MaskStroke], [w, h]: [f64; 2]) -> Vec<f64> {
    let mut out = Vec::new();
    for s in strokes {
        let reach = (s.width * w).max(1.0) / 2.0;
        let points: Vec<[f64; 2]> = s.points.iter().map(|[x, y]| [x * w, y * h]).collect();
        let edge = reach + 1.0;
        let low = |i: usize| points.iter().map(|v| v[i]).fold(f64::INFINITY, f64::min) - edge;
        let high = |i: usize| {
            points
                .iter()
                .map(|v| v[i])
                .fold(f64::NEG_INFINITY, f64::max)
                + edge
        };
        let to = if s.subtract { 0.0 } else { 1.0 };
        out.extend([
            points.len() as f64,
            reach,
            to,
            low(0),
            low(1),
            high(0),
            high(1),
            0.0,
        ]);
        out.extend(points.iter().flatten());
    }
    out
}

pub(super) fn finesse_into(
    gpu: &Gpu,
    on: &Texture,
    (f, spot): (&MaskFinesse, &Spot),
    scratch: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = on.texture.size();
    let radius = MATTE_RADIUS_STEP * f64::from(f.radius) * spot.frame[0];
    let [rx, ry] = texel_spread(spot, (size.width, size.height), radius);
    if f.radius > 0 && rx.max(ry) >= 1.0 {
        let ways: &[bool] = match f.mode {
            MorphMode::Shrink => &[false],
            MorphMode::Grow => &[true],
            MorphMode::Opening => &[false, true],
            MorphMode::Closing => &[true, false],
        };
        let shape = match f.shape {
            MorphShape::Square => 0.0,
            MorphShape::Circle => 1.0,
            MorphShape::Diamond => 2.0,
        };
        let mut from = on;
        for &grow in ways {
            for _ in 0..f.iterations {
                let to = if std::ptr::eq(from, on) { scratch } else { on };
                let bytes = float_bytes(&[rx, ry, shape, flag(grow)]);
                let views = Views::same(&from.view);
                draw_step(
                    gpu,
                    (&gpu.blur().key_morph, &bytes[..]),
                    views,
                    &to.view,
                    encoder,
                );
                from = to;
            }
        }
        if !std::ptr::eq(from, on) {
            encoder.copy_texture_to_texture(
                from.texture.as_image_copy(),
                on.texture.as_image_copy(),
                on.texture.size(),
            );
        }
    }
    if f.blur_radius > 0.0 {
        let s = MATTE_BLUR_STEP * f.blur_radius * spot.frame[1];
        spread_into(gpu, on, ([s, s], spot), scratch, encoder);
    }
    let ratio = f.in_out_ratio / 100.0;
    let levels = [
        (-ratio).max(0.0),
        1.0 - ratio.max(0.0),
        f.black_clip / 100.0,
        f.white_clip / 100.0,
    ];
    if levels != [0.0, 1.0, 0.0, 1.0] {
        let bytes = float_bytes(&levels);
        let views = Views::same(&on.view);
        draw_step(
            gpu,
            (&gpu.blur().key_levels, &bytes[..]),
            views,
            &scratch.view,
            encoder,
        );
        encoder.copy_texture_to_texture(
            scratch.texture.as_image_copy(),
            on.texture.as_image_copy(),
            on.texture.size(),
        );
    }
}

pub(super) fn tint_into(
    gpu: &Gpu,
    (from, to): (&Texture, &Texture),
    key: &Key,
    (at, scratch): (&[&Texture], &Texture),
    encoder: &mut wgpu::CommandEncoder,
) {
    let (k, map) = key_parts(key, at);
    let [r, g, b] = MASK_TINT;
    let bytes = float_bytes(&[r, g, b, MASK_TINT_LEVEL, k, flag(map.is_some()), 0.0, 0.0]);
    let views = Views::with(&from.view, map.unwrap_or(&from.view));
    let into = if std::ptr::eq(from, to) { scratch } else { to };
    draw_step(
        gpu,
        (&gpu.blur().mask_tint, &bytes[..]),
        views,
        &into.view,
        encoder,
    );
    if !std::ptr::eq(into, to) {
        encoder.copy_texture_to_texture(
            into.texture.as_image_copy(),
            to.texture.as_image_copy(),
            to.texture.size(),
        );
    }
}

pub(super) fn key_blur_into(
    gpu: &Gpu,
    on: &Texture,
    (blur, spot): ((f64, f64), &Spot),
    scratch: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    spread_into(
        gpu,
        on,
        (key_blur_spread(blur, spot.frame[1]), spot),
        scratch,
        encoder,
    );
}

pub(super) fn spread_into(
    gpu: &Gpu,
    on: &Texture,
    ([sx, sy], spot): ([f64; 2], &Spot),
    scratch: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = on.texture.size();
    let size = (size.width, size.height);
    let across = texel_spread(spot, size, sx)[0];
    let down = texel_spread(spot, size, sy)[1];
    let ways: Vec<(Pass, bool)> = (passes([across; 4]).into_iter().map(|p| (p, false)))
        .chain(passes([down; 4]).into_iter().map(|p| (p, true)))
        .collect();
    let zero = ([0.0; 4], [0.0; 4]);
    let out = blurred_between(gpu, (&ways, BORDER_CLAMP), zero, (on, scratch), encoder);
    if !std::ptr::eq(out, on) {
        encoder.copy_texture_to_texture(
            out.texture.as_image_copy(),
            on.texture.as_image_copy(),
            on.texture.size(),
        );
    }
}

fn spread_within_into(
    gpu: &Gpu,
    on: &Texture,
    ([sx, sy], spot): ([f64; 2], &Spot),
    scratch: &Texture,
    most: f64,
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = on.texture.size();
    let size = (size.width, size.height);
    let across = texel_spread(spot, size, sx)[0];
    let down = texel_spread(spot, size, sy)[1];
    let ways: Vec<(Pass, bool)> = (passes_within([across; 4], most, REACH)
        .into_iter()
        .map(|p| (p, false)))
    .chain(
        passes_within([down; 4], most, REACH)
            .into_iter()
            .map(|p| (p, true)),
    )
    .collect();
    let zero = ([0.0; 4], [0.0; 4]);
    let out = blurred_between(gpu, (&ways, BORDER_CLAMP), zero, (on, scratch), encoder);
    if !std::ptr::eq(out, on) {
        encoder.copy_texture_to_texture(
            out.texture.as_image_copy(),
            on.texture.as_image_copy(),
            on.texture.size(),
        );
    }
}

pub(super) fn matte_into(
    gpu: &Gpu,
    to: &Texture,
    (media, timing, alpha, transform): (
        Option<MediaId>,
        MatteTiming,
        bool,
        Option<&MatteTransform>,
    ),
    (mattes, spot): (&[MatteTexture], &Spot),
    encoder: &mut wgpu::CommandEncoder,
) {
    let found = mattes
        .iter()
        .find(|t| media.is_some() && t.media == media && t.timing == timing && t.alpha == alpha);
    let Some(m) = found else {
        drop(begin(encoder, &to.view, Some(wgpu::Color::TRANSPARENT)));
        return;
    };
    let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = matte_map(spot, transform);
    let [w, h] = spot.frame;
    let bytes = float_bytes(&[
        m0,
        m1,
        m2,
        0.0,
        m3,
        m4,
        m5,
        0.0,
        m6,
        m7,
        m8,
        0.0,
        w,
        h,
        flag(alpha),
        0.0,
    ]);
    draw_step(
        gpu,
        (&gpu.blur().matte, &bytes[..]),
        Views::same(&m.view),
        &to.view,
        encoder,
    );
}
