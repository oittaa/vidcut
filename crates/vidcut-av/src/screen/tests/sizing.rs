use std::sync::Arc;

use super::{offscreen_test_lock, placed_with_grade, read_rgba};

fn planar_rgba_frame(
    w: u32,
    h: u32,
    pixel: impl Fn(usize, usize) -> [f32; 4],
) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    use vidcut_core::model::TimelineSpace;

    let mut f = crate::ffmpeg::frame::Video::new(Pixel::GBRAPF32LE, w, h);
    crate::screen::held::tag(&mut f, TimelineSpace::Sdr);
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
    frame: crate::ffmpeg::frame::Video,
    item: vidcut_core::render::Placed,
    filter: vidcut_core::model::ResizeFilter,
    (w, h): (u32, u32),
) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    use vidcut_core::model::{AlphaMode, TimelineSpace};

    let pic = Arc::new(
        crate::player::Picture::new(frame, 0, None, None).with_alpha_mode(AlphaMode::Straight),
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
    use vidcut_core::model::{InputSizing, ResizeFilter, Sizing};

    let _guard = offscreen_test_lock();
    let on = super::super::offscreen().expect("offscreen GPU");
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
            &on.gpu,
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
    use vidcut_core::model::{ClipResizeFilter, ResizeFilter as F};

    let _guard = offscreen_test_lock();
    let on = super::super::offscreen().expect("offscreen GPU");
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
        let out = render_export_filter(&on.gpu, step(), placed_with_grade(None), filter, (128, 32));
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
    let out = render_export_filter(&on.gpu, step(), clip_override, F::Sharper, (128, 32));
    for (i, want) in [0.0f32, 0.0, 1.0, 1.0].into_iter().enumerate() {
        assert!((read_rgba(&out, 62 + i, 16)[0] - want).abs() < 1e-4);
    }
}

#[test]
#[ignore]
fn gpu_sizing_filter_downscale_impulse_weights() {
    use vidcut_core::model::ResizeFilter as F;

    let _guard = offscreen_test_lock();
    let on = super::super::offscreen().expect("offscreen GPU");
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
        let out =
            render_export_filter(&on.gpu, impulse(), placed_with_grade(None), filter, (16, 4));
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
    use vidcut_core::model::ResizeFilter as F;

    let _guard = offscreen_test_lock();
    let on = super::super::offscreen().expect("offscreen GPU");
    let step_sq = || {
        planar_rgba_frame(32, 32, |x, _| {
            let v = if x < 16 { 0.0 } else { 1.0 };
            [v, v, v, 1.0]
        })
    };
    let rot_row = |filter: F| -> Vec<f32> {
        let mut item = placed_with_grade(None);
        item.picture.rotation = Some(15.0);
        let out = render_export_filter(&on.gpu, step_sq(), item, filter, (128, 128));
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
    use crate::ffmpeg::format::Pixel;
    use vidcut_core::model::{AlphaMode, ResizeFilter as F, TimelineSpace};

    let _guard = offscreen_test_lock();
    let on = super::super::offscreen().expect("offscreen GPU");
    let step_128 = || {
        planar_rgba_frame(128, 128, |x, _| {
            let v = if x < 64 { 0.0 } else { 1.0 };
            [v, v, v, 1.0]
        })
    };
    let run = |filter: F| -> Vec<f32> {
        let pic = Arc::new(
            crate::player::Picture::new(step_128(), 0, None, None)
                .with_alpha_mode(AlphaMode::Straight),
        );
        let inner = placed_with_grade(None);
        let mut outer = placed_with_grade(None);
        outer.clip = "comp1".into();
        outer.picture.zoom = Some([4.0, 4.0]);
        outer.picture.rotation = Some(15.0);
        let mut screen = super::super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.set_resize_filter(filter);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&[vec![inner, outer]], &[], TimelineSpace::Sdr),
            128,
            128,
        );
        let out = screen
            .encoded(
                &on.gpu,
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
