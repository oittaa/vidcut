use vidcut_plan::place::{
    Escaping, GeneratorPost, Lookup, MAX_FOLDS, Making, Merging, Noising, Op, Painting, Program,
    Rippling, Skying, Working,
};
use vidcut_project::model::{
    ApplyMode, BackgroundFill, CircleShape, FilterMethod, GradientRepeat, GradientStop,
    GradientType, ImageColorSpace, ImageDepth, InterpolationSpace, JoinStyle, MandelbrotGradient,
    MaskChannel, MergeEdges, MergeOperator, NoiseColoring, PaintMode, PlasmaOperation,
    WindowMethod,
};
use vidcut_project::place::{
    Bitmaping, Boxing, Figure, Masks, Outline, Picturing, Shaping, Softening,
};

use super::super::{Gpu, begin};
use super::effects::Step;
use super::letters::letters_into;
use super::{
    BORDER_CLAMP, MOST, Pass, Pipes, StoragePool, Texture, Views, Worked, cells_buffer, draw_step,
    effects_into, flag, float_bytes, gaussian_ways, pass_bytes,
};
use crate::burn::FontSet;

const MASK_NEAR: f64 = 4.0;

const MOST_BOX: f64 = 65536.0;

fn box_passes(width: f64) -> Vec<Pass> {
    let width = width.min(MOST_BOX);
    if width <= 1.0 {
        return Vec::new();
    }
    let pass = |width: f64, step: u32, taps: u32| Pass {
        spread: [width, 0.0, 0.0, 0.0],
        step,
        taps,
    };
    if width <= 2.0 * MOST + 1.0 {
        return vec![pass(width, 1, (width / 2.0).ceil() as u32)];
    }
    let step = 2 * (width / (4.0 * MOST)).ceil() as u32 + 1;
    let s = f64::from(step);
    vec![
        pass(s, 1, step / 2),
        pass(width, step, ((width + s) / (2.0 * s)).ceil() as u32),
    ]
}

pub(super) fn box_ways(across: f64, down: f64, count: u32) -> Vec<(Pass, bool)> {
    let mut ways = Vec::new();
    for _ in 0..count {
        ways.extend(box_passes(across).into_iter().map(|p| (p, false)));
        ways.extend(box_passes(down).into_iter().map(|p| (p, true)));
    }
    ways
}

pub(super) fn box_steps<'a>(
    pipeline: &'a wgpu::RenderPipeline,
    boxing: &Boxing,
    effect: &Working,
) -> Vec<Step<'a>> {
    let mut ways = box_ways(boxing.across, boxing.down, boxing.count);
    if ways.is_empty() {
        let still = Pass {
            spread: [0.0; 4],
            step: 1,
            taps: 0,
        };
        ways.push((still, false));
    }
    let count = ways.len();
    let channels = boxing.channels.map(flag);
    ways.iter()
        .enumerate()
        .map(|(j, (pass, down))| {
            let more = [
                effect.blend,
                flag(effect.use_alpha),
                flag(j + 1 == count),
                flag(j == 0),
            ];
            Step {
                pipeline,
                params: pass_bytes(pass, *down, boxing.border.code(), more, channels),
            }
        })
        .collect()
}

fn soft_steps(pipes: &Pipes, soft: Option<Softening>) -> Vec<(&wgpu::RenderPipeline, Vec<u8>)> {
    let plain = [0.0; 4];
    match soft {
        None => Vec::new(),
        Some(Softening::Gaussian(sigma)) => gaussian_ways(sigma)
            .into_iter()
            .map(|(pass, down)| {
                let bytes = pass_bytes(&pass, down, BORDER_CLAMP, plain, plain);
                (&pipes.blur, bytes)
            })
            .collect(),
        Some(Softening::Boxes { width, count }) => box_ways(width, width, count)
            .into_iter()
            .map(|(pass, down)| {
                let bytes = pass_bytes(&pass, down, BORDER_CLAMP, plain, [1.0; 4]);
                (&pipes.boxes, bytes)
            })
            .collect(),
    }
}

fn shape_bytes(shape: &Shaping, figure: &Figure, joined: bool) -> Vec<u8> {
    let (kind, half, turn, corner, count, winding) = match &figure.outline {
        Outline::Ellipse { half, turn } => (0.0, *half, *turn, 0.0, 0, false),
        Outline::Rectangle { half, turn, corner } => (1.0, *half, *turn, *corner, 0, false),
        Outline::Polygon { points, winding } => (2.0, [0.0; 2], 0.0, 0.0, points.len(), *winding),
    };
    let [mx, my] = figure.middle;
    float_bytes(&[
        mx,
        my,
        turn,
        kind,
        half[0],
        half[1],
        corner,
        count as f64,
        shape.border,
        flag(shape.solid),
        flag(winding),
        flag(joined),
        JoinStyle::ALL
            .iter()
            .position(|j| *j == shape.join)
            .unwrap_or_default() as f64,
        0.0,
        0.0,
        0.0,
    ])
}

fn shape_points(gpu: &Gpu, storage: &mut StoragePool, figure: &Figure) -> wgpu::Buffer {
    let mut floats: Vec<f64> = match &figure.outline {
        Outline::Polygon { points, .. } => points.iter().flatten().copied().collect(),
        _ => Vec::new(),
    };
    if floats.is_empty() {
        floats = vec![0.0; 2];
    }
    cells_buffer(gpu, storage, &floats)
}

pub(super) fn mask_room<'a>(
    gpu: &Gpu,
    masks: &'a mut Option<[Texture; 2]>,
    size: wgpu::Extent3d,
) -> &'a [Texture; 2] {
    if masks.as_ref().is_some_and(|m| m[0].texture.size() != size) {
        *masks = None;
    }
    let room = (size.width, size.height);
    masks.get_or_insert_with(|| [Texture::new(gpu, room), Texture::new(gpu, room)])
}

fn across_room<'a>(gpu: &Gpu, room: &'a mut Option<Texture>, (w, h): (u32, u32)) -> &'a Texture {
    if room.as_ref().is_some_and(|t| {
        let size = t.texture.size();
        size.width < w || size.height != h
    }) {
        *room = None;
    }
    room.get_or_insert_with(|| Texture::new(gpu, (w, h)))
}

fn down_room<'a>(gpu: &Gpu, room: &'a mut Option<Texture>, (w, h): (u32, u32)) -> &'a Texture {
    if room.as_ref().is_some_and(|t| {
        let size = t.texture.size();
        size.width != w || size.height != h
    }) {
        *room = None;
    }
    room.get_or_insert_with(|| Texture::new(gpu, (w, h)))
}

fn axis_aligned([a, b, _, c, d, _]: [f64; 6]) -> bool {
    let scale = a.abs() + d.abs();
    b.abs() <= 1e-9 * scale && c.abs() <= 1e-9 * scale
}

pub(super) fn merge_columns(m: &Merging, (w, h): (u32, u32)) -> Option<(i32, u32)> {
    let Some(Lookup::Plane([[a, b, _], [c, d, _], [g, k, i]])) = m.step_map() else {
        return None;
    };
    let scale = a.abs() + d.abs();
    if scale <= 1e-12 || i.abs() <= 1e-12 {
        return None;
    }
    let flat = |v: f64| v.abs() <= 1e-9 * scale;
    if !(flat(b) && flat(c) && flat(g) && flat(k)) {
        return None;
    }
    let widens = m.widens && ((a / i).abs() > 1.0 || (d / i).abs() > 1.0);
    let separable = match m.filter {
        FilterMethod::NearestNeighbor => false,
        FilterMethod::Box | FilterMethod::Linear => widens,
        _ => true,
    };
    if !separable {
        return None;
    }
    if let Some(fold) = m.fold_map() {
        let aligned = axis_aligned(fold.after) && fold.steps.iter().all(|s| axis_aligned(s.place));
        if !aligned {
            return None;
        }
    }
    let (w, h) = (f64::from(w), f64::from(h));
    let Some([p, q, x, ..]) = m.turn else {
        return Some((0, w as u32));
    };
    let ends = [0.5, w - 0.5].map(|cx| [0.5, h - 0.5].map(|cy| p * cx + q * cy + x - 0.5));
    let ends = ends.as_flattened();
    let low = ends.iter().copied().fold(f64::INFINITY, f64::min).floor() - 1.0;
    let high = ends
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max)
        .floor()
        + 2.0;
    Some((low as i32, (high - low + 1.0) as u32))
}

pub(super) fn merge_rows(m: &Merging, (w, h): (u32, u32)) -> Option<(i32, u32)> {
    let [_, _, _, r, s, y] = m.turn?;
    let (w, h) = (f64::from(w), f64::from(h));
    let ends = [0.5, w - 0.5].map(|cx| [0.5, h - 0.5].map(|cy| r * cx + s * cy + y - 0.5));
    let ends = ends.as_flattened();
    let low = ends.iter().copied().fold(f64::INFINITY, f64::min).floor() - 1.0;
    let high = ends
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max)
        .floor()
        + 2.0;
    Some((low as i32, (high - low + 1.0) as u32))
}

pub(super) fn merge_bytes(
    m: &Merging,
    masked: bool,
    separable: Option<(i32, Option<i32>)>,
) -> Vec<u8> {
    let flat = |[a, b, e, c, d, f]: [f64; 6]| [[a, b, e], [c, d, f], [0.0, 0.0, 1.0]];
    let (rows, kind, corners) = match m.step_map() {
        None => ([[0.0; 3]; 3], 0.0, [[0.0; 2]; 4]),
        Some(Lookup::Plane(rows)) => (rows, 0.0, [[0.0; 2]; 4]),
        Some(Lookup::Bilinear {
            corners,
            affine,
            inverse,
        }) => (flat(affine), if inverse { 2.0 } else { 1.0 }, corners),
    };
    let [[a, b, tx], [c, d, ty], [g, h, i]] = rows;
    let [u0, u1, u2, u3, u4, u5] = m.turn.unwrap_or_default();
    let [k0, k1, k2, k3, k4, k5] = m.mask_map.unwrap_or_default();
    let place = |k: Option<usize>| k.unwrap_or_default() as f64;
    let edges = place(MergeEdges::ALL.iter().position(|e| *e == m.edges));
    let mode = place(ApplyMode::ALL.iter().position(|e| *e == m.mode));
    let op = place(MergeOperator::ALL.iter().position(|e| *e == m.operator));
    let mut floats = vec![
        a,
        b,
        tx,
        flag(m.back.is_some()),
        c,
        d,
        ty,
        edges,
        mode,
        op,
        flag(masked),
        flag(m.replaces),
        m.additive,
        m.gain,
        m.burn,
        m.blend,
        flag(m.clamp),
        place(FilterMethod::ALL.iter().position(|f| *f == m.filter)),
        place(WindowMethod::ALL.iter().position(|w| *w == m.window)),
        kind,
        u0,
        u1,
        u2,
        flag(m.turn.is_some()),
        u3,
        u4,
        u5,
        match separable {
            None => 0.0,
            Some((_, None)) => 1.0,
            Some((_, Some(_))) => 2.0,
        },
        k0,
        k1,
        k2,
        flag(m.mask_map.is_some()),
        k3,
        k4,
        k5,
        f64::from(separable.map_or(0, |s| s.0)),
        g,
        h,
        i,
        flag(m.widens),
    ];
    floats.extend(corners.iter().flatten());
    let (fold_count, [fw, fh], [q0, q1, q2, q3, q4, q5], steps) = match m.fold_map() {
        Some(f) => (
            f.steps.len().min(MAX_FOLDS) as f64,
            f.frame,
            f.after,
            f.steps,
        ),
        None => (0.0, [0.0, 0.0], [0.0; 6], Vec::new()),
    };
    let row_origin = f64::from(separable.and_then(|s| s.1).unwrap_or_default());
    floats.extend([
        fold_count, fw, fh, row_origin, q0, q1, q2, 0.0, q3, q4, q5, 0.0,
    ]);
    for i in 0..MAX_FOLDS {
        match steps.get(i) {
            Some(s) => {
                let [p0, p1, p2, p3, p4, p5] = s.place;
                let edges = place(MergeEdges::ALL.iter().position(|x| *x == s.edges));
                floats.extend([p0, p1, p2, edges, p3, p4, p5, 0.0]);
            }
            None => floats.extend([0.0; 8]),
        }
    }
    float_bytes(&floats)
}

fn place_of<T: PartialEq>(all: &[T], v: &T) -> f64 {
    all.iter().position(|a| a == v).unwrap_or_default() as f64
}

fn paint_bytes(p: &Painting, (w, h): (u32, u32)) -> Vec<u8> {
    let [[sx, sy], [ex, ey]] = p.line;
    let mut floats: Vec<f64> = p.corners.iter().flatten().copied().collect();
    floats.extend([
        sx,
        sy,
        ex,
        ey,
        place_of(&BackgroundFill::ALL, &p.fill),
        place_of(&GradientType::ALL, &p.form),
        place_of(&GradientRepeat::ALL, &p.repeat),
        p.stops.len() as f64,
        p.offset,
        f64::from(w),
        f64::from(h),
        f64::from(p.samples),
        place_of(&InterpolationSpace::ALL, &p.space),
        p.aspect,
        0.0,
        0.0,
    ]);
    float_bytes(&floats)
}

fn noise_bytes(n: &Noising) -> Vec<u8> {
    let flags = [n.discontinuous, n.inverted, n.maps[0], n.maps[1]]
        .iter()
        .enumerate()
        .map(|(i, on)| if *on { f64::from(1u32 << i) } else { 0.0 })
        .sum();
    let mut floats: Vec<f64> = n.colors.iter().flatten().copied().collect();
    floats.extend([
        n.middle[0],
        n.middle[1],
        n.cells[0],
        n.cells[1],
        n.turn,
        n.detail,
        n.depth,
        n.brightness,
        n.contrast,
        flags,
        place_of(&NoiseColoring::ALL, &n.coloring),
        n.stops.len() as f64,
        n.offset,
        place_of(&GradientRepeat::ALL, &n.repeat),
        f64::from(n.samples),
        place_of(&InterpolationSpace::ALL, &n.space),
        n.aspect,
        0.0,
        0.0,
        0.0,
    ]);
    float_bytes(&floats)
}

fn ripple_bytes(r: &Rippling) -> Vec<u8> {
    let mut floats: Vec<f64> = (r.rings.iter())
        .flat_map(|g| {
            let [x, y] = g.middle;
            [x, y, g.size, place_of(&CircleShape::ALL, &g.shape)]
        })
        .collect();
    floats.extend(r.phases);
    floats.extend([
        place_of(&PlasmaOperation::ALL, &r.operation),
        r.aspect,
        0.0,
        0.0,
    ]);
    float_bytes(&floats)
}

fn sky_bytes(s: &Skying, (w, h): (u32, u32)) -> Vec<u8> {
    let mut floats: Vec<f64> = Vec::new();
    for (row, zenith) in s.perez.iter().zip(s.zenith) {
        floats.extend(row);
        floats.extend([zenith, 0.0, 0.0]);
    }
    floats.extend([
        s.sun[0],
        s.sun[1],
        s.exposure.unwrap_or(0.0),
        0.0,
        f64::from(w),
        f64::from(h),
        0.0,
        0.0,
    ]);
    float_bytes(&floats)
}

fn escape_bytes(e: &Escaping) -> Vec<u8> {
    let [mx, my] = e.middle;
    let [px, py] = e.place;
    let mut floats = vec![
        mx,
        my,
        px,
        py,
        e.unit,
        e.turn,
        e.limit,
        e.steps,
        place_of(&MandelbrotGradient::ALL, &e.method),
        e.curve,
        e.aspect,
        0.0,
    ];
    floats.extend(e.repeats);
    floats.extend(e.phases);
    float_bytes(&floats)
}

fn post_bytes(post: GeneratorPost) -> Vec<u8> {
    let depth = match post.depth {
        ImageDepth::Int8 => 1.0,
        ImageDepth::Int16 => 2.0,
        ImageDepth::Float16 => 3.0,
        ImageDepth::Default | ImageDepth::Float32 => 0.0,
    };
    let curve = match post.remove_curve && post.space.has_curve() {
        true => place_of(&ImageColorSpace::ALL, &post.space),
        false => 0.0,
    };
    float_bytes(&[depth, curve, 0.0, 0.0])
}

fn bitmap_bytes(b: &Bitmaping, has_input: bool, pad: [u32; 2], target: (u32, u32)) -> Vec<u8> {
    let channel = MaskChannel::ALL.iter().position(|c| *c == b.channel);
    float_bytes(&[
        channel.unwrap_or_default() as f64,
        flag(b.clip[0]),
        flag(b.clip[1]),
        flag(has_input),
        b.range[0],
        b.range[1],
        0.0,
        0.0,
        f64::from(pad[0]),
        f64::from(pad[1]),
        f64::from(target.0),
        f64::from(target.1),
    ])
}

fn frame_bind(
    gpu: &Gpu,
    kind: u8,
    pipeline: &wgpu::ComputePipeline,
    (frame, buffer): (Option<&Texture>, &wgpu::Buffer),
) -> wgpu::BindGroup {
    let pipes = gpu.blur();
    let key = (kind, frame.map(|t| t.view.clone()), buffer.clone());
    let mut cache = pipes
        .compute_binds
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(bind) = cache.get(&key) {
        return bind.clone();
    }
    let first = wgpu::BindGroupEntry {
        binding: 4,
        resource: buffer.as_entire_binding(),
    };
    let bind = match frame {
        Some(t) => {
            let entries = [
                first,
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&t.view),
                },
            ];
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vidcut frame sum"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            })
        }
        None => gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut frame sum"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[first],
        }),
    };
    cache.insert(key, bind.clone());
    bind
}

fn frame_groups(frame: &Texture) -> (u32, u32) {
    let size = frame.texture.size();
    (size.width.div_ceil(16), size.height.div_ceil(16))
}

fn escape_span(
    gpu: &Gpu,
    slot: &mut Option<wgpu::Buffer>,
    levels: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) -> wgpu::Buffer {
    let span = slot.get_or_insert_with(|| {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut escape span"),
            size: 8,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    });
    let pipes = gpu.blur();
    encoder.copy_buffer_to_buffer(&pipes.escape_init, 0, span, 0, 8);
    let pipeline = &pipes.escape_span;
    let bind = frame_bind(gpu, 0, pipeline, (Some(levels), span));
    let (across, down) = frame_groups(levels);
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("vidcut escape span"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind, &[]);
    pass.dispatch_workgroups(across, down, 1);
    span.clone()
}

fn sky_light(
    gpu: &Gpu,
    slot: &mut Option<(wgpu::Buffer, usize)>,
    sky: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) -> wgpu::Buffer {
    let (across, down) = frame_groups(sky);
    let need = 4 * (1 + across as usize * down as usize);
    if slot.as_ref().is_none_or(|(_, cap)| *cap < need) {
        let cap = need.next_power_of_two();
        *slot = Some((
            vidcut_media::compute::buffer(
                &gpu.device,
                "vidcut sky light",
                cap,
                wgpu::BufferUsages::STORAGE,
            ),
            cap,
        ));
    }
    let light = &slot.as_ref().expect("made above").0;
    let pipes = gpu.blur();
    let each = frame_bind(gpu, 1, &pipes.sky_light, (Some(sky), light));
    let all = frame_bind(gpu, 2, &pipes.sky_light_sum, (None, light));
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("vidcut sky light"),
        timestamp_writes: None,
    });
    pass.set_pipeline(&pipes.sky_light);
    pass.set_bind_group(0, &each, &[]);
    pass.dispatch_workgroups(across, down, 1);
    pass.set_pipeline(&pipes.sky_light_sum);
    pass.set_bind_group(0, &all, &[]);
    pass.dispatch_workgroups(1, 1, 1);
    light.clone()
}

fn stops_buffer(gpu: &Gpu, storage: &mut StoragePool, stops: &[GradientStop]) -> wgpu::Buffer {
    let floats: Vec<f64> = (stops.iter())
        .flat_map(|s| std::iter::once(s.position).chain(s.color))
        .collect();
    cells_buffer(gpu, storage, &floats)
}

fn made_into(
    gpu: &Gpu,
    worked: &mut Worked,
    (making, post, to, pair, maps): (&Making, GeneratorPost, &Texture, &[Texture; 2], &[&Texture]),
    encoder: &mut wgpu::CommandEncoder,
) {
    let dest = if post.needed() { &pair[1] } else { to };
    let spare = &pair[0];
    let size = dest.texture.size();
    match making {
        Making::Background(p) => {
            let stops = stops_buffer(gpu, &mut worked.storage, &p.stops);
            let views = Views {
                cells: Some(&stops),
                ..Views::same(&spare.view)
            };
            let bytes = paint_bytes(p, (size.width, size.height));
            draw_step(
                gpu,
                (&gpu.blur().background, &bytes),
                views,
                &dest.view,
                encoder,
            );
        }
        Making::DaySky(s) => {
            let bytes = sky_bytes(s, (size.width, size.height));
            let sky = (&gpu.blur().day_sky, &bytes[..]);
            if s.exposure.is_none() {
                draw_step(gpu, sky, Views::same(&spare.view), &dest.view, encoder);
            } else {
                draw_step(gpu, sky, Views::same(&dest.view), &spare.view, encoder);
                let light = sky_light(gpu, &mut worked.sky_light, spare, encoder);
                let views = Views {
                    cells: Some(&light),
                    ..Views::same(&spare.view)
                };
                draw_step(
                    gpu,
                    (&gpu.blur().sky_tone, &bytes),
                    views,
                    &dest.view,
                    encoder,
                );
            }
        }
        Making::Mandelbrot(e) => {
            let bytes = escape_bytes(e);
            let level = (&gpu.blur().mandelbrot_level, &bytes[..]);
            draw_step(gpu, level, Views::same(&dest.view), &spare.view, encoder);
            let span = escape_span(gpu, &mut worked.escape_span, spare, encoder);
            let views = Views {
                cells: Some(&span),
                ..Views::same(&spare.view)
            };
            draw_step(
                gpu,
                (&gpu.blur().mandelbrot, &bytes),
                views,
                &dest.view,
                encoder,
            );
        }
        Making::Plasma(r) => {
            draw_step(
                gpu,
                (&gpu.blur().plasma, &ripple_bytes(r)),
                Views::same(&spare.view),
                &dest.view,
                encoder,
            );
        }
        Making::Noise(n) => {
            let stops = stops_buffer(gpu, &mut worked.storage, &n.stops);
            let mut given = maps.iter();
            let [detail, level] = n.maps.map(|on| match on {
                true => given.next().map_or(&spare.view, |t| &t.view),
                false => &spare.view,
            });
            let views = Views {
                second: detail,
                mask: level,
                cells: Some(&stops),
                ..Views::same(&spare.view)
            };
            draw_step(
                gpu,
                (&gpu.blur().noise, &noise_bytes(n)),
                views,
                &dest.view,
                encoder,
            );
        }
    }
    if post.needed() {
        draw_step(
            gpu,
            (&gpu.blur().generator_post, &post_bytes(post)),
            Views::same(&dest.view),
            &to.view,
            encoder,
        );
    }
}

fn soft_reach(soft: Option<Softening>) -> [u32; 2] {
    let ways = match soft {
        None => Vec::new(),
        Some(Softening::Gaussian(sigma)) => gaussian_ways(sigma),
        Some(Softening::Boxes { width, count }) => box_ways(width, width, count),
    };
    let mut reach = [0, 0];
    for (pass, down) in ways {
        reach[usize::from(down)] += (pass.taps + 1) * pass.step;
    }
    reach
}

fn mask_pads(shape: &Shaping, (w, h): (u32, u32), most: u32) -> [u32; 4] {
    let reach = soft_reach(shape.soft);
    if !shape.beyond || reach == [0, 0] {
        return [0; 4];
    }
    let size = [w, h];
    let room = size.map(|s| most.saturating_sub(s) / 2);
    if shape.bitmap.is_some() {
        let px = reach[0].min(room[0]);
        let py = reach[1].min(room[1]);
        return [px, py, px, py];
    }
    let points: Vec<[f64; 2]> = shape.figures.iter().flat_map(Figure::line).collect();
    if points.is_empty() {
        return [0; 4];
    }
    let corner = match shape.join {
        JoinStyle::Sharp => std::f64::consts::SQRT_2,
        _ => 1.0,
    };
    let near = shape.border.abs() * corner + MASK_NEAR;
    let low = |k: usize| points.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min) - near;
    let high = |k: usize| {
        points
            .iter()
            .map(|p| p[k])
            .fold(f64::NEG_INFINITY, f64::max)
            + near
    };
    let pad = |k: usize, reaches: bool| match reaches {
        true => reach[k].min(room[k]),
        false => 0,
    };
    [
        pad(0, low(0) < f64::from(reach[0])),
        pad(1, low(1) < f64::from(reach[1])),
        pad(0, high(0) > f64::from(size[0]) - f64::from(reach[0])),
        pad(1, high(1) > f64::from(size[1]) - f64::from(reach[1])),
    ]
}

fn padded_room<'a>(
    gpu: &Gpu,
    padded: &'a mut Option<[Texture; 2]>,
    (w, h): (u32, u32),
) -> &'a [Texture; 2] {
    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    if padded.as_ref().is_some_and(|m| m[0].texture.size() != size) {
        *padded = None;
    }
    padded.get_or_insert_with(|| [Texture::new(gpu, (w, h)), Texture::new(gpu, (w, h))])
}

fn moved(figure: &Figure, [dx, dy]: [f64; 2]) -> Figure {
    let outline = match &figure.outline {
        Outline::Polygon { points, winding } => Outline::Polygon {
            points: points.iter().map(|[x, y]| [x + dx, y + dy]).collect(),
            winding: *winding,
        },
        other => other.clone(),
    };
    Figure {
        outline,
        middle: [figure.middle[0] + dx, figure.middle[1] + dy],
    }
}

fn picture_bytes(p: &Picturing) -> Vec<u8> {
    let channel = MaskChannel::ALL.iter().position(|c| *c == p.channel);
    float_bytes(&[
        channel.unwrap_or_default() as f64,
        flag(p.clip[1]),
        0.0,
        0.0,
        p.range[0],
        p.range[1],
        0.0,
        0.0,
    ])
}

pub(super) fn mask_made<'a, 'b>(
    gpu: &Gpu,
    (scratch, room, padded, storage): (
        &[Texture; 2],
        &'a [Texture; 2],
        &mut Option<[Texture; 2]>,
        &mut StoragePool,
    ),
    (masks, resolve): (&Masks, &dyn Fn(usize) -> Option<&'b Texture>),
    encoder: &mut wgpu::CommandEncoder,
) -> &'a wgpu::TextureView {
    let size = scratch[0].texture.size();
    let most = gpu.device.limits().max_texture_dimension_2d;
    let mut kept: Option<usize> = None;
    let picture = masks
        .picture
        .as_ref()
        .and_then(|p| resolve(p.from))
        .map(|t| &t.view);
    if let (Some(p), Some(view)) = (&masks.picture, picture) {
        let picked = (&gpu.blur().picture_mask, &picture_bytes(p)[..]);
        draw_step(gpu, picked, Views::same(view), &room[0].view, encoder);
        kept = Some(0);
    }
    let none = [Figure::NONE];
    for shape in &masks.shapes {
        let [left, top, right, bottom] = mask_pads(shape, (size.width, size.height), most);
        let work = match left + top + right + bottom {
            0 => scratch,
            _ => {
                let wide = (size.width + left + right, size.height + top + bottom);
                padded_room(gpu, padded, wide)
            }
        };
        let by = [f64::from(left), f64::from(top)];
        let mut from = 1;
        if let Some(bm) = &shape.bitmap {
            let src = bm.from.and_then(resolve);
            let view = src.map_or(&work[from].view, |t| &t.view);
            let bytes = bitmap_bytes(bm, src.is_some(), [left, top], (size.width, size.height));
            draw_step(
                gpu,
                (&gpu.blur().bitmap_mask, &bytes),
                Views::same(view),
                &work[1 - from].view,
                encoder,
            );
            from = 1 - from;
        } else {
            let figures = match shape.figures.is_empty() {
                true => &none[..],
                false => &shape.figures[..],
            };
            for (i, figure) in figures.iter().enumerate() {
                let figure = moved(figure, by);
                let points = shape_points(gpu, storage, &figure);
                let views = Views {
                    cells: Some(&points),
                    ..Views::same(&work[from].view)
                };
                let drawn = (&gpu.blur().shape, &shape_bytes(shape, &figure, i > 0)[..]);
                draw_step(gpu, drawn, views, &work[1 - from].view, encoder);
                from = 1 - from;
            }
        }
        for (pipeline, bytes) in soft_steps(gpu.blur(), shape.soft) {
            let views = Views::same(&work[from].view);
            draw_step(
                gpu,
                (pipeline, &bytes[..]),
                views,
                &work[1 - from].view,
                encoder,
            );
            from = 1 - from;
        }
        let to = kept.map_or(0, |k| 1 - k);
        let start = kept.map_or(&room[1].view, |k| &room[k].view);
        let paint = match kept {
            Some(_) => shape.paint,
            None => PaintMode::Copy,
        };
        let mode = PaintMode::ALL.iter().position(|m| *m == paint);
        let how = [
            shape.level,
            flag(shape.invert),
            flag(kept.is_none()),
            mode.unwrap_or_default() as f64,
            by[0],
            by[1],
            0.0,
            0.0,
        ];
        let joined = (&gpu.blur().mask_join, &float_bytes(&how)[..]);
        let views = Views::with(&work[from].view, start);
        draw_step(gpu, joined, views, &room[to].view, encoder);
        kept = Some(to);
    }
    &room[kept.unwrap_or(0)].view
}

fn scratch_for<'a>(
    gpu: &Gpu,
    base: &'a [Texture; 2],
    sized: &'a mut Option<[Texture; 2]>,
    want: wgpu::Extent3d,
) -> &'a [Texture; 2] {
    if base[0].texture.size() == want {
        return base;
    }
    mask_room(gpu, sized, want)
}

#[derive(Default)]
pub(in super::super) struct Composer {
    canvas: Option<Texture>,
    scratch: Option<[Texture; 2]>,
    sized_scratch: Option<[Texture; 2]>,
    registers: Vec<Texture>,
    worked: Worked,
}

impl Composer {
    pub(in super::super) fn canvas(&mut self, gpu: &Gpu, size: (u32, u32)) -> &wgpu::TextureView {
        let sized = |c: &Texture| (c.texture.width(), c.texture.height()) == size;
        if !self.canvas.as_ref().is_some_and(sized) {
            *self = Self {
                canvas: Some(Texture::new(gpu, size)),
                ..Self::default()
            };
            self.worked.shrink = [1.0, 1.0];
            self.worked.frame = [f64::from(size.0), f64::from(size.1)];
        }
        &self.canvas.as_ref().expect("made above").view
    }

    pub(in super::super) fn compose(
        &mut self,
        gpu: &Gpu,
        program: &Program,
        fonts: &FontSet,
        gpu_decoding: bool,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        self.worked.set_fonts(fonts);
        self.worked.set_gpu_decoding(gpu_decoding);
        let Some(canvas) = self.canvas.as_ref() else {
            return;
        };
        let size = (canvas.texture.width(), canvas.texture.height());
        let scratch = self
            .scratch
            .get_or_insert_with(|| [Texture::new(gpu, size), Texture::new(gpu, size)]);
        let on = (canvas, &mut self.registers);
        let room = (&*scratch, &mut self.sized_scratch, &mut self.worked);
        run(gpu, on, room, program, encoder);
    }

    pub(in super::super) fn submitted(&mut self) {
        self.worked.storage.reset();
        self.worked.soft.reset();
    }
}

pub(super) fn run(
    gpu: &Gpu,
    (canvas, registers): (&Texture, &mut Vec<Texture>),
    (scratch, sized, worked): (&[Texture; 2], &mut Option<[Texture; 2]>, &mut Worked),
    program: &Program,
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = canvas.texture.size();
    let wanted = program.register_sizes((size.width, size.height));
    let mut dropped = registers.len() > wanted.len();
    registers.truncate(wanted.len());
    for (i, &want) in wanted.iter().enumerate() {
        match registers.get(i) {
            Some(t) if (t.texture.width(), t.texture.height()) == want => {}
            Some(_) => {
                registers[i] = Texture::new(gpu, want);
                dropped = true;
            }
            None => registers.push(Texture::new(gpu, want)),
        }
    }
    if dropped {
        gpu.blur().clear_binds();
    }
    let registers: &[Texture] = registers;
    let at = |k: usize| match k {
        0 => canvas,
        k => &registers[k - 1],
    };
    let resolve = |k: usize| Some(at(k));
    for stage in &program.stages {
        let to = at(stage.to);
        let to_extent = to.texture.size();
        match &stage.op {
            Op::Clear => drop(begin(encoder, &to.view, Some(wgpu::Color::TRANSPARENT))),
            Op::Work(working) => {
                if let Some(&from) = stage.from.first().filter(|f| **f != stage.to) {
                    encoder.copy_texture_to_texture(
                        at(from).texture.as_image_copy(),
                        to.texture.as_image_copy(),
                        to_extent,
                    );
                }
                let one = std::slice::from_ref(working);
                let pair = scratch_for(gpu, scratch, sized, to_extent);
                effects_into(gpu, (to, &resolve), (pair, worked), one, encoder);
            }
            Op::Merge(merging) => {
                let (back, fore) = (at(stage.from[0]), at(stage.from[1]));
                let on = match merging.masks.is_empty() {
                    true => None,
                    false => {
                        let pair = scratch_for(gpu, scratch, sized, to_extent);
                        let room = mask_room(gpu, &mut worked.masks, to_extent);
                        let made = (pair, room, &mut worked.padded, &mut worked.storage);
                        Some(mask_made(gpu, made, (&merging.masks, &resolve), encoder))
                    }
                };
                let most = gpu.device.limits().max_texture_dimension_2d;
                let to_size = (to.texture.width(), to.texture.height());
                let columns = merge_columns(merging, to_size).filter(|&(_, count)| count <= most);
                let rows = columns
                    .and_then(|_| merge_rows(merging, to_size))
                    .filter(|&(_, count)| count <= most);
                let bytes = merge_bytes(
                    merging,
                    on.is_some(),
                    columns.map(|c| (c.0, rows.map(|r| r.0))),
                );
                let mut second = &fore.view;
                if let Some((_, count)) = columns {
                    let room = across_room(gpu, &mut worked.across, (count, fore.texture.height()));
                    let views = Views {
                        second: &fore.view,
                        ..Views::same(&back.view)
                    };
                    let step = (&gpu.blur().merge_across, &bytes[..]);
                    draw_step(gpu, step, views, &room.view, encoder);
                    second = &room.view;
                    if let Some((_, rcount)) = rows {
                        let down = down_room(gpu, &mut worked.down, (count, rcount));
                        let views = Views {
                            second: &room.view,
                            ..Views::same(&back.view)
                        };
                        let step = (&gpu.blur().merge_down, &bytes[..]);
                        draw_step(gpu, step, views, &down.view, encoder);
                        second = &down.view;
                    }
                }
                let views = Views {
                    second,
                    mask: on.unwrap_or(&back.view),
                    ..Views::same(&back.view)
                };
                draw_step(gpu, (&gpu.blur().merge, &bytes), views, &to.view, encoder);
            }
            Op::Text(text) => {
                let mut from = stage.from.iter();
                let pictures: Vec<Option<&Texture>> = (text.images.iter())
                    .map(|&i| i.then(|| from.next().map(|&k| at(k))).flatten())
                    .collect();
                let inking = (&**text, to, &pictures[..]);
                letters_into(gpu, worked, inking, encoder);
            }
            Op::Make(making, post) => {
                let maps: Vec<&Texture> = stage.from.iter().map(|&k| at(k)).collect();
                let pair = scratch_for(gpu, scratch, sized, to_extent);
                made_into(gpu, worked, (making, *post, to, pair, &maps), encoder);
            }
        }
    }
    if program.out != 0 {
        encoder.copy_texture_to_texture(
            at(program.out).texture.as_image_copy(),
            canvas.texture.as_image_copy(),
            size,
        );
    }
}
