use std::sync::Arc;

use super::{offscreen_test_lock, placed_with_grade, read_rgba};
use crate::screen::drawing;
use vidcut_media::card::offscreen;

fn planar_rgba_frame(
    w: u32,
    h: u32,
    pixel: impl Fn(usize, usize) -> [f32; 4],
) -> vidcut_media::ffmpeg::frame::Video {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::TimelineSpace;

    let mut f = vidcut_media::ffmpeg::frame::Video::new(Pixel::GBRAPF32LE, w, h);
    vidcut_media::card::held::tag(&mut f, TimelineSpace::Sdr);
    for (plane, ch) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
        let stride = f.stride(plane);
        let data = f.data_mut(plane);
        for y in 0..h as usize {
            let row = &mut data[y * stride..y * stride + w as usize * 4];
            for x in 0..w as usize {
                let bytes = pixel(x, y)[ch].to_le_bytes();
                row[x * 4..(x + 1) * 4].copy_from_slice(&bytes);
            }
        }
    }
    f
}

fn render_export_filter(
    gpu: &super::super::Gpu,
    frame: vidcut_media::ffmpeg::frame::Video,
    item: vidcut_plan::render::Placed,
    filter: vidcut_project::model::ResizeFilter,
    (w, h): (u32, u32),
) -> vidcut_media::ffmpeg::frame::Video {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, TimelineSpace};

    let pic = Arc::new(
        crate::screen::Picture::new(frame, 0, None, None).with_alpha_mode(AlphaMode::Straight),
    );
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.set_resize_filter(filter);
    screen.draw(
        gpu,
        Some(&pic),
        &[],
        (&[vec![item]], &[], TimelineSpace::Sdr),
        w,
        h,
    );
    screen
        .encoded(
            gpu,
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded")
}

#[test]
#[ignore]
fn gpu_sizing_filter_input_sizing_homography_and_order() {
    use vidcut_project::model::{InputSizing, ResizeFilter, Sizing};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let uv = |w: u32, h: u32| {
        planar_rgba_frame(w, h, move |x, y| {
            [
                (x as f32 + 0.5) / w as f32,
                (y as f32 + 0.5) / h as f32,
                0.0,
                1.0,
            ]
        })
    };
    let check = |sizing: Sizing, probes: &[((usize, usize), [f32; 2])]| {
        let mut item = placed_with_grade(None);
        item.picture.input_sizing = Some(InputSizing {
            values: sizing,
            keys: Vec::new(),
        });
        let out = render_export_filter(
            drawing(&on),
            uv(160, 90),
            item,
            ResizeFilter::Bilinear,
            (160, 90),
        );
        for &((x, y), [wu, wv]) in probes {
            let got = read_rgba(&out, x, y);
            assert!(
                (got[0] - wu).abs() < 1e-3 && (got[1] - wv).abs() < 1e-3,
                "({x},{y}) got=({}, {}) want=({wu}, {wv})",
                got[0],
                got[1]
            );
        }
    };
    check(
        Sizing {
            pitch: 0.5,
            yaw: 0.3,
            ..Default::default()
        },
        &[
            ((120, 67), [0.730_507, 0.727_661]),
            ((40, 22), [0.225_122, 0.221_642]),
        ],
    );
    check(
        Sizing {
            pan: 10.0 / 160.0,
            tilt: -5.0 / 90.0,
            zoom: 2.0,
            width: 1.0,
            height: 0.5,
            rotate: 30.0,
            pitch: 0.5,
            yaw: 0.3,
            flip_horizontal: true,
            flip_vertical: false,
        },
        &[
            ((90, 50), [0.497_867, 0.502_032]),
            ((120, 67), [0.382_224, 0.498_874]),
            ((50, 25), [0.635_582, 0.484_771]),
        ],
    );
}

#[test]
#[ignore]
fn gpu_sizing_filter_step_overshoot_across_all_ten_modes() {
    use vidcut_project::model::{ClipResizeFilter, ResizeFilter as F};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let step = || {
        planar_rgba_frame(32, 8, |x, _| {
            let v = if x < 16 { 0.0 } else { 1.0 };
            [v, v, v, 1.0]
        })
    };
    let cases: [(F, f32, [f32; 4]); 10] = [
        (
            F::Sharper,
            1.097_706,
            [0.125_036, 0.375_036, 0.624_964, 0.874_964],
        ),
        (
            F::Smoother,
            1.035_265,
            [0.134_766, 0.366_102, 0.633_898, 0.865_234],
        ),
        (
            F::Mitchell,
            1.035_265,
            [0.134_766, 0.366_102, 0.633_898, 0.865_234],
        ),
        (
            F::Bicubic,
            1.073_242,
            [0.083_984, 0.345_703, 0.654_297, 0.916_016],
        ),
        (
            F::Lanczos,
            1.117_538,
            [0.091_891, 0.349_532, 0.650_468, 0.908_109],
        ),
        (
            F::Sinc,
            1.118_242,
            [0.095_367, 0.352_929, 0.647_071, 0.904_633],
        ),
        (
            F::Quadratic,
            1.0,
            [0.195_312, 0.382_812, 0.617_188, 0.804_688],
        ),
        (F::Bilinear, 1.0, [0.125, 0.375, 0.625, 0.875]),
        (F::Box, 1.0, [0.0, 0.0, 1.0, 1.0]),
        (F::NearestNeighbor, 1.0, [0.0, 0.0, 1.0, 1.0]),
    ];
    for (filter, want_peak, want_mid) in cases {
        let out = render_export_filter(
            drawing(&on),
            step(),
            placed_with_grade(None),
            filter,
            (128, 32),
        );
        let row: Vec<f32> = (0..128).map(|x| read_rgba(&out, x, 16)[0]).collect();
        let peak = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(
            (peak - want_peak).abs() < 2e-4,
            "{filter:?} peak={peak} want={want_peak}"
        );
        for (i, &w) in want_mid.iter().enumerate() {
            let got = row[62 + i];
            assert!(
                (got - w).abs() < 2e-4,
                "{filter:?}[{}] got={got} want={w}",
                62 + i
            );
        }
    }
    let mut clip_override = placed_with_grade(None);
    clip_override.picture.resize_filter = ClipResizeFilter::NearestNeighbor;
    let out = render_export_filter(drawing(&on), step(), clip_override, F::Sharper, (128, 32));
    for (i, want) in [0.0f32, 0.0, 1.0, 1.0].into_iter().enumerate() {
        assert!((read_rgba(&out, 62 + i, 16)[0] - want).abs() < 1e-4);
    }
}

#[test]
#[ignore]
fn gpu_sizing_filter_downscale_impulse_weights() {
    use vidcut_project::model::ResizeFilter as F;

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let impulse = || {
        planar_rgba_frame(32, 8, |x, _| {
            let v = if x == 16 { 1.0 } else { 0.0 };
            [v, v, v, 1.0]
        })
    };
    for (filter, want_8, want_7) in [
        (F::Box, 0.5f32, 0.0f32),
        (F::Bilinear, 0.375, 0.125),
        (F::Sharper, 0.445_115, 0.137_187),
    ] {
        let out = render_export_filter(
            drawing(&on),
            impulse(),
            placed_with_grade(None),
            filter,
            (16, 4),
        );
        let g8 = read_rgba(&out, 8, 2)[0];
        let g7 = read_rgba(&out, 7, 2)[0];
        assert!(
            (g8 - want_8).abs() < 2e-4,
            "{filter:?} x=8 got={g8} want={want_8}"
        );
        assert!(
            (g7 - want_7).abs() < 2e-4,
            "{filter:?} x=7 got={g7} want={want_7}"
        );
    }
}

#[test]
#[ignore]
fn gpu_sizing_filter_rotated_inline_kernels() {
    use vidcut_project::model::ResizeFilter as F;

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let step_sq = || {
        planar_rgba_frame(32, 32, |x, _| {
            let v = if x < 16 { 0.0 } else { 1.0 };
            [v, v, v, 1.0]
        })
    };
    let rot_row = |filter: F| -> Vec<f32> {
        let mut item = placed_with_grade(None);
        item.picture.rotation = Some(15.0);
        let out = render_export_filter(drawing(&on), step_sq(), item, filter, (128, 128));
        (32..96).map(|x| read_rgba(&out, x, 64)[0]).collect()
    };
    let box_row = rot_row(F::Box);
    assert!(
        box_row
            .iter()
            .all(|&v| v.abs() < 1e-4 || (v - 1.0).abs() < 1e-4)
    );
    let bil_row = rot_row(F::Bilinear);
    assert!(bil_row.iter().all(|&v| (-1e-4..=1.0001).contains(&v)));
    assert!(bil_row.iter().any(|&v| (0.1..0.9).contains(&v)));
    let sinc_peak = rot_row(F::Sinc)
        .into_iter()
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(sinc_peak > 1.10, "rotated Sinc peak={sinc_peak}");
}

#[test]
#[ignore]
fn gpu_sizing_filter_compound_canvas_honors_non_sharper_filter() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaMode, NextIds, ResizeFilter as F, TimelineSpace};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let step_128 = || {
        planar_rgba_frame(128, 128, |x, _| {
            let v = if x < 64 { 0.0 } else { 1.0 };
            [v, v, v, 1.0]
        })
    };
    let run = |filter: F| -> Vec<f32> {
        let pic = Arc::new(
            crate::screen::Picture::new(step_128(), 0, None, None)
                .with_alpha_mode(AlphaMode::Straight),
        );
        let mut ids = NextIds::first();
        let mut inner = placed_with_grade(None);
        inner.clip = Some(ids.alloc_clip());
        let mut outer = placed_with_grade(None);
        outer.clip = Some(ids.alloc_clip());
        outer.picture.zoom = Some([4.0, 4.0]);
        outer.picture.rotation = Some(15.0);
        let mut screen = super::super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.set_resize_filter(filter);
        screen.draw(
            drawing(&on),
            Some(&pic),
            &[],
            (&[vec![inner, outer]], &[], TimelineSpace::Sdr),
            128,
            128,
        );
        let out = screen
            .encoded(
                drawing(&on),
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::super::Sink::Memory,
            )
            .expect("encoded");
        (32..96).map(|x| read_rgba(&out, x, 64)[0]).collect()
    };
    let box_row = run(F::Box);
    assert!(
        box_row
            .iter()
            .all(|&v| v.abs() < 1e-4 || (v - 1.0).abs() < 1e-4)
    );
    let bil_row = run(F::Bilinear);
    assert!(bil_row.iter().all(|&v| (-1e-4..=1.0001).contains(&v)));
    assert!(bil_row.iter().any(|&v| (0.1..0.9).contains(&v)));
    let sinc_peak = run(F::Sinc).into_iter().fold(f32::NEG_INFINITY, f32::max);
    assert!(sinc_peak > 1.10, "compound Sinc peak={sinc_peak}");
}

fn read_wide_texture(gpu: &super::super::Gpu, tex: &wgpu::Texture, (w, h): (u32, u32)) -> Vec<f32> {
    let row_bytes = w * 16;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = row_bytes.next_multiple_of(align);
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut parity readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        tex.size(),
    );
    let idx = gpu.submit([encoder.finish()]);
    let slice = staging.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    let _ = gpu.device.poll(wgpu::PollType::Wait {
        submission_index: Some(idx),
        timeout: None,
    });
    let mapped = slice.get_mapped_range().expect("mapped");
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h as usize {
        let row = &mapped[y * padded as usize..y * padded as usize + row_bytes as usize];
        for &c in row.as_chunks::<4>().0 {
            out.push(f32::from_le_bytes(c));
        }
    }
    drop(mapped);
    staging.unmap();
    out
}

fn make_pattern_texture(
    gpu: &super::super::Gpu,
    (w, h): (u32, u32),
) -> super::super::blur::Texture {
    let tex = super::super::blur::Texture::new(gpu, (w, h));
    let mut raw = Vec::with_capacity((w * h * 16) as usize);
    for y in 0..h {
        for x in 0..w {
            let fx = (x as f32 + 0.5) / w as f32;
            let fy = (y as f32 + 0.5) / h as f32;
            let rgba = [
                0.5 + 0.4 * (fx * 23.0 + fy * 11.0).sin(),
                0.5 + 0.4 * (fx * 17.0 - fy * 29.0).cos(),
                (fx * 0.6 + fy * 0.4).clamp(0.0, 1.0),
                1.0,
            ];
            for v in rgba {
                raw.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    gpu.queue.write_texture(
        tex.texture.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 16),
            rows_per_image: Some(h),
        },
        tex.texture.size(),
    );
    tex
}

fn render_resample_pair(
    gpu: &super::super::Gpu,
    scratch: &mut super::super::blur::ResampleScratch,
    src: &super::super::blur::Texture,
    (src_sz, dst_sz): ((u32, u32), (u32, u32)),
    level: vidcut_project::place::Level,
    filter: vidcut_project::model::ResizeFilter,
) -> (Vec<f32>, Vec<f32>) {
    let max_tex = gpu.device.limits().max_texture_dimension_2d;
    let kernel = super::super::filter_kernel(filter) | super::super::WIDENS;
    let bounds = [0, 0, dst_sz.0 as i32, dst_sz.1 as i32];
    let spec = super::super::blur::ResampleSpec::of_level(
        &level,
        src_sz,
        bounds,
        (kernel, 0, 0, false),
        max_tex,
    )
    .expect("separable spec");
    let dst_1d = super::super::blur::Texture::new(gpu, dst_sz);
    let dst_2d = super::super::blur::Texture::new(gpu, dst_sz);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let pre = scratch.resample(gpu, &src.view, &spec, &mut enc);
    let b1 = super::super::blur::whole_bind_at(
        gpu,
        &pre.view,
        src_sz,
        level,
        kernel | super::super::PRE_RESAMPLED,
        spec.origin,
    );
    let b2 = super::super::blur::whole_bind_at(gpu, &src.view, src_sz, level, kernel, [0, 0]);
    for (to, bind) in [(&dst_1d.view, &b1), (&dst_2d.view, &b2)] {
        let mut pass = super::super::mix::begin(&mut enc, to, Some(wgpu::Color::BLACK));
        pass.set_pipeline(&gpu.wide_drawing.placed);
        bind.set(&mut pass);
        pass.draw(0..3, 0..1);
    }
    gpu.submit([enc.finish()]);
    (
        read_wide_texture(gpu, &dst_1d.texture, dst_sz),
        read_wide_texture(gpu, &dst_2d.texture, dst_sz),
    )
}

#[test]
#[ignore]
fn gpu_separable_resample_matches_2d_reference_across_filters_and_quarter_turns() {
    use vidcut_project::model::ResizeFilter as F;
    use vidcut_project::place::Level;

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let mut stretch_x = Level::centered((48, 32), (64, 32));
    stretch_x.back = [1.0 / 64.0, 0.0, 0.0, 0.0, 1.0 / 32.0, 0.0, 0.0, 0.0];
    let mut y_first = Level::centered((32, 64), (64, 32));
    y_first.back = [1.0 / 64.0, 0.0, 0.0, 0.0, 1.0 / 32.0, 0.0, 0.0, 0.0];
    let mut rot90 = Level::centered((32, 24), (48, 64));
    rot90.back = [0.0, 1.0 / 64.0, 0.0, -1.0 / 48.0, 0.0, 1.0, 0.0, 0.0];
    let mut rot270 = Level::centered((32, 24), (48, 64));
    rot270.back = [0.0, -1.0 / 64.0, 1.0, 1.0 / 48.0, 0.0, 0.0, 0.0, 0.0];
    let cases = [
        (
            (32, 24),
            (96, 72),
            Level::centered((32, 24), (96, 72)),
            F::Sharper,
        ),
        (
            (32, 24),
            (96, 72),
            Level::centered((32, 24), (96, 72)),
            F::Sinc,
        ),
        (
            (32, 24),
            (96, 72),
            Level::centered((32, 24), (96, 72)),
            F::Smoother,
        ),
        (
            (32, 24),
            (96, 72),
            Level::centered((32, 24), (96, 72)),
            F::Box,
        ),
        ((48, 32), (64, 32), stretch_x, F::Sharper),
        ((32, 64), (64, 32), y_first, F::Lanczos),
        ((32, 24), (48, 64), rot90, F::Sharper),
        ((32, 24), (48, 64), rot270, F::Sinc),
    ];
    let mut scratch = super::super::blur::ResampleScratch::default();
    for (src_sz, dst_sz, level, filter) in cases {
        let src = make_pattern_texture(drawing(&on), src_sz);
        let (a, b) = render_resample_pair(
            drawing(&on),
            &mut scratch,
            &src,
            (src_sz, dst_sz),
            level,
            filter,
        );
        let max_diff = a
            .iter()
            .zip(&b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 5e-5,
            "{filter:?} {src_sz:?}->{dst_sz:?} max_diff={max_diff:.2e}"
        );
    }
}

fn make_mip_texture(gpu: &super::super::Gpu, (sw, sh): (u32, u32)) -> wgpu::Texture {
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vidcut odd mip test"),
        size: wgpu::Extent3d {
            width: sw,
            height: sh,
            depth_or_array_layers: 1,
        },
        mip_level_count: 2,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: super::super::MIXING,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let raw: Vec<u8> = (0..sh)
        .flat_map(|y| {
            (0..sw).flat_map(move |x| {
                let fx = (x as f32 + 0.5) / sw as f32;
                let fy = (y as f32 + 0.5) / sh as f32;
                [
                    0.5 + 0.4 * (fx * 29.0 + fy * 13.0).sin(),
                    0.5 + 0.4 * (fx * 17.0 - fy * 23.0).cos(),
                    (fx * 0.7 + fy * 0.3).clamp(0.0, 1.0),
                    1.0,
                ]
                .into_iter()
                .flat_map(f32::to_le_bytes)
            })
        })
        .collect();
    gpu.queue.write_texture(
        tex.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(sw * 16),
            rows_per_image: Some(sh),
        },
        wgpu::Extent3d {
            width: sw,
            height: sh,
            depth_or_array_layers: 1,
        },
    );
    tex
}

#[test]
#[ignore]
fn gpu_separable_resample_odd_mip_matches_2d_across_all_turns() {
    use vidcut_project::model::ResizeFilter as F;
    use vidcut_project::place::Level;

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let (uw, uh) = (97u32, 55u32);
    let dst_sz = (11u32, 6u32);
    let level = Level::centered((uw, uh), dst_sz);
    let max_tex = on.card.device.limits().max_texture_dimension_2d;
    let mut scratch = super::super::blur::ResampleScratch::default();
    for turns in 0u32..4 {
        let (sw, sh) = if turns % 2 == 1 { (uh, uw) } else { (uw, uh) };
        let tex = make_mip_texture(drawing(&on), (sw, sh));
        let mip0 = tex.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let mip1 = tex.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 1,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let full_view = tex.create_view(&Default::default());
        let bind_for = |view: &wgpu::TextureView, kernel: u32, origin: [i32; 2]| {
            let mut levels = super::super::level_floats(Some(&level));
            let tail = levels.len() - 4;
            levels[tail + 1] = f64::from(origin[0]);
            levels[tail + 2] = f64::from(origin[1]);
            let mut floats = vec![0.0_f64; super::super::PARAMS / 4 - levels.len()];
            floats[4..6].copy_from_slice(&[f64::from(uw), f64::from(uh)]);
            floats[40..42].copy_from_slice(&[1.0, 1.0]);
            floats[56] = 1.0;
            floats.extend(levels);
            let mut bytes: Vec<u8> = floats
                .into_iter()
                .flat_map(|v| (v as f32).to_le_bytes())
                .collect();
            bytes[33 * 4..34 * 4].copy_from_slice(&turns.to_le_bytes());
            bytes[35 * 4..36 * 4].copy_from_slice(&kernel.to_le_bytes());
            drawing(&on).picture_bind(&bytes, (view, view))
        };
        let mut enc = on.card.device.create_command_encoder(&Default::default());
        let halve_bind = bind_for(&mip0, 0, [0, 0]);
        {
            let mut pass =
                super::super::mix::begin(&mut enc, &mip1, Some(wgpu::Color::TRANSPARENT));
            pass.set_pipeline(&drawing(&on).halving);
            halve_bind.set(&mut pass);
            pass.draw(0..3, 0..1);
        }
        for filter in [F::Sharper, F::Sinc] {
            let kernel = super::super::filter_kernel(filter) | super::super::WIDENS;
            let bounds = [0, 0, dst_sz.0 as i32, dst_sz.1 as i32];
            let spec = super::super::blur::ResampleSpec::of_level(
                &level,
                (uw, uh),
                bounds,
                (kernel, 1, turns, false),
                max_tex,
            )
            .expect("odd mip spec");
            let dst_1d = super::super::blur::Texture::new(drawing(&on), dst_sz);
            let dst_2d = super::super::blur::Texture::new(drawing(&on), dst_sz);
            let pre = scratch.resample(drawing(&on), &full_view, &spec, &mut enc);
            let b1 = bind_for(&pre.view, kernel | super::super::PRE_RESAMPLED, spec.origin);
            let b2 = bind_for(&full_view, kernel, [0, 0]);
            for (to, bind) in [(&dst_1d.view, &b1), (&dst_2d.view, &b2)] {
                let mut pass = super::super::mix::begin(&mut enc, to, Some(wgpu::Color::BLACK));
                pass.set_pipeline(&drawing(&on).wide_drawing.placed);
                bind.set(&mut pass);
                pass.draw(0..3, 0..1);
            }
            drawing(&on).submit([enc.finish()]);
            enc = on.card.device.create_command_encoder(&Default::default());
            let a = read_wide_texture(drawing(&on), &dst_1d.texture, dst_sz);
            let b = read_wide_texture(drawing(&on), &dst_2d.texture, dst_sz);
            let max_diff = a
                .iter()
                .zip(&b)
                .map(|(x, y)| (x - y).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 5e-5,
                "{filter:?} turns={turns} max_diff={max_diff:.2e}"
            );
        }
    }
}

#[test]
#[ignore]
fn gpu_separable_resample_anisotropic_quarter_turns_match_2d_and_filters() {
    use vidcut_project::model::ResizeFilter as F;
    use vidcut_project::place::Level;

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let mut scratch = super::super::blur::ResampleScratch::default();
    let mut rot90 = Level::centered((64, 16), (16, 16));
    rot90.back = [0.0, 1.0 / 16.0, 0.0, -1.0 / 16.0, 0.0, 1.0, 0.0, 0.0];
    let mut rot270 = Level::centered((64, 32), (16, 16));
    rot270.back = [0.0, -1.0 / 16.0, 1.0, 1.0 / 16.0, 0.0, 0.0, 0.0, 0.0];
    let cases = [
        ((64, 16), (16, 16), rot90, F::Sharper),
        ((64, 16), (16, 16), rot90, F::Bicubic),
        ((64, 16), (16, 16), rot90, F::Sinc),
        ((64, 32), (16, 16), rot270, F::Lanczos),
    ];
    for (src_sz, dst_sz, level, filter) in cases {
        let src = make_pattern_texture(drawing(&on), src_sz);
        let (a, b) = render_resample_pair(
            drawing(&on),
            &mut scratch,
            &src,
            (src_sz, dst_sz),
            level,
            filter,
        );
        let max_diff = a
            .iter()
            .zip(&b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert!(max_diff < 5e-5, "{filter:?} max_diff={max_diff:.2e}");
    }
    let imp = super::super::blur::Texture::new(drawing(&on), (64, 16));
    let raw: Vec<u8> = (0..16u32)
        .flat_map(|y| {
            (0..64u32).flat_map(move |x| {
                let r = if x == 16 { 1.0f32 } else { 0.0 };
                let g = if y == 8 { 1.0f32 } else { 0.0 };
                [r, g, 0.0, 1.0].into_iter().flat_map(f32::to_le_bytes)
            })
        })
        .collect();
    on.card.queue.write_texture(
        imp.texture.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(64 * 16),
            rows_per_image: Some(16),
        },
        imp.texture.size(),
    );
    let (out_1d, out_2d) = render_resample_pair(
        drawing(&on),
        &mut scratch,
        &imp,
        ((64, 16), (16, 16)),
        rot90,
        F::Box,
    );
    for out in [out_1d, out_2d] {
        let px = |x: usize, y: usize| [out[(y * 16 + x) * 4], out[(y * 16 + x) * 4 + 1]];
        assert_eq!(
            (px(7, 4), px(6, 4), px(8, 4)),
            ([0.25, 1.0], [0.25, 0.0], [0.25, 0.0])
        );
    }
}
