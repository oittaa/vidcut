use std::sync::Arc;

use super::{offscreen_test_lock, placed_with_grade, read_rgba, uv_ramp};
use crate::screen::drawing;
use vidcut_media::card::{Offscreen, offscreen};

fn render_lens(
    on: &Offscreen,
    w: u32,
    h: u32,
    distortion: f64,
    off: bool,
) -> vidcut_media::ffmpeg::frame::Video {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::TimelineSpace;

    let pic = Arc::new(crate::screen::Picture::new(uv_ramp(w, h), 0, None, None));
    let mut item = placed_with_grade(None);
    item.picture.distortion = Some(distortion);
    item.picture.lens_correction_off = off;
    let placed = [vec![item]];
    let mut screen = super::super::Screen::for_export();
    screen.draw(
        drawing(on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        w,
        h,
    );
    screen
        .encoded(
            drawing(on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded")
}

#[test]
#[ignore]
fn lens_correction_off_matches_identity() {
    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    let out = render_lens(&on, w, h, 0.5, true);
    for (x, y) in [(32, 18), (4, 4), (59, 31)] {
        let got = read_rgba(&out, x, y);
        let want = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
        assert!((got[0] - want[0]).abs() < 1e-4, "x={x} y={y}: {got:?}");
        assert!((got[1] - want[1]).abs() < 1e-4, "x={x} y={y}: {got:?}");
    }
}

#[test]
#[ignore]
fn lens_correction_positive_matches_fitzgibbon_uv() {
    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    let out = render_lens(&on, w, h, 0.5, false);
    for (x, y) in [(32, 18), (32, 2), (4, 4), (59, 31)] {
        let uv = [(x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64];
        let want = vidcut_project::lens::source_uv(uv, [w as f64, h as f64], 0.5);
        let got = read_rgba(&out, x, y);
        assert!(
            (f64::from(got[0]) - want[0]).abs() < 2e-3,
            "u at ({x},{y}): got {} want {}",
            got[0],
            want[0]
        );
        assert!(
            (f64::from(got[1]) - want[1]).abs() < 2e-3,
            "v at ({x},{y}): got {} want {}",
            got[1],
            want[1]
        );
    }
}

#[test]
#[ignore]
fn lens_correction_negative_matches_fitzgibbon_uv() {
    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    for d in [-0.5, -1.0] {
        let out = render_lens(&on, w, h, d, false);
        for (x, y) in [(32, 18), (4, 4), (59, 31)] {
            let uv = [(x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64];
            let want = vidcut_project::lens::source_uv(uv, [w as f64, h as f64], d);
            let got = read_rgba(&out, x, y);
            assert!(
                (f64::from(got[0]) - want[0]).abs() < 2e-3,
                "d={d} u at ({x},{y}): got {} want {}",
                got[0],
                want[0]
            );
            assert!(
                (f64::from(got[1]) - want[1]).abs() < 2e-3,
                "d={d} v at ({x},{y}): got {} want {}",
                got[1],
                want[1]
            );
        }
    }
}

#[test]
#[ignore]
fn lens_correction_compound_clip_matches_fitzgibbon_uv() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{NextIds, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    let pic = Arc::new(crate::screen::Picture::new(uv_ramp(w, h), 0, None, None));
    let mut ids = NextIds::first();
    let mut inner = placed_with_grade(None);
    inner.clip = Some(ids.alloc_clip());
    let mut outer = placed_with_grade(None);
    outer.clip = Some(ids.alloc_clip());
    outer.picture.distortion = Some(0.5);
    let placed = [vec![inner, outer]];
    let mut screen = super::super::Screen::for_export();
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        w,
        h,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    for (x, y) in [(32, 18), (32, 2), (4, 4), (59, 31)] {
        let uv = [(x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64];
        let want = vidcut_project::lens::source_uv(uv, [w as f64, h as f64], 0.5);
        let got = read_rgba(&out, x, y);
        assert!(
            (f64::from(got[0]) - want[0]).abs() < 3e-3,
            "compound u at ({x},{y}): got {} want {}",
            got[0],
            want[0]
        );
        assert!(
            (f64::from(got[1]) - want[1]).abs() < 3e-3,
            "compound v at ({x},{y}): got {} want {}",
            got[1],
            want[1]
        );
    }
}

#[test]
#[ignore]
fn lens_correction_non_square_par_uses_display_aspect() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::TimelineSpace;

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let mut f = uv_ramp(32, 36);
    // SAFETY: setting SAR on a uniquely owned frame before wrapping in Picture.
    unsafe {
        (*f.as_mut_ptr()).sample_aspect_ratio =
            vidcut_media::ffmpeg::ffi::AVRational { num: 2, den: 1 };
    }
    let pic = Arc::new(crate::screen::Picture::new(f, 0, None, None));
    let mut item = placed_with_grade(None);
    item.picture.distortion = Some(0.5);
    let placed = [vec![item]];
    let mut screen = super::super::Screen::for_export();
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        64,
        36,
    );
    let out = screen
        .encoded(
            drawing(&on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    for (x, y) in [(32, 18), (32, 2), (6, 4), (57, 31)] {
        let uv = [(x as f64 + 0.5) / 64.0, (y as f64 + 0.5) / 36.0];
        let want = vidcut_project::lens::source_uv(uv, [64.0, 36.0], 0.5);
        let got = read_rgba(&out, x, y);
        assert!(
            (f64::from(got[0]) - want[0]).abs() < 4e-3,
            "par u at ({x},{y}): got {} want {}",
            got[0],
            want[0]
        );
        assert!(
            (f64::from(got[1]) - want[1]).abs() < 4e-3,
            "par v at ({x},{y}): got {} want {}",
            got[1],
            want[1]
        );
    }
}

fn solid_rgba(w: u32, h: u32, color: [f32; 4]) -> vidcut_media::ffmpeg::frame::Video {
    use vidcut_media::ffmpeg::format::Pixel;

    let mut f = vidcut_media::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, w, h);
    let stride = f.stride(0);
    let data = f.data_mut(0);
    for y in 0..h as usize {
        let row = &mut data[y * stride..y * stride + w as usize * 16];
        for x in 0..w as usize {
            for (c, v) in color.iter().enumerate() {
                let at = x * 16 + c * 4;
                row[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    f
}

fn render_effect(
    on: &Offscreen,
    frame: vidcut_media::ffmpeg::frame::Video,
    effect: vidcut_project::model::Effect,
    zoom: f64,
    (w, h): (u32, u32),
) -> vidcut_media::ffmpeg::frame::Video {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::TimelineSpace;

    let pic = Arc::new(crate::screen::Picture::new(frame, 0, None, None));
    let mut item = placed_with_grade(None);
    item.picture.zoom = Some([zoom, zoom]);
    item.picture.effects.push(effect);
    let placed = [vec![item]];
    let mut screen = super::super::Screen::for_export();
    screen.draw(
        drawing(on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        w,
        h,
    );
    screen
        .encoded(
            drawing(on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded")
}

fn grain_effect(grain: vidcut_project::model::FilmGrain) -> vidcut_project::model::Effect {
    use vidcut_project::model::{Effect, EffectKind};

    Effect {
        on: true,
        kind: EffectKind::FilmGrain(Box::new(grain)),
        blend: None,
        use_alpha: true,
        render_cache: false,
        mask: None,
        keys: Vec::new(),
    }
}

#[test]
#[ignore]
fn film_grain_saturation_blends_linearly_after_curve_and_symmetry() {
    use vidcut_project::model::FilmGrain;

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (128, 128);
    let run = |sym: f64, sat: f64, strength: f64| {
        let grain = FilmGrain {
            grain_only: true,
            grain_strength: Some(strength),
            offset: Some(0.5),
            symmetry: Some(sym),
            softness: Some(0.0),
            saturation: Some(sat),
            ..FilmGrain::default()
        };
        render_effect(
            &on,
            solid_rgba(w, h, [0.5, 0.5, 0.5, 1.0]),
            grain_effect(grain),
            1.0,
            (w, h),
        )
    };
    for sym in [0.5, 0.2] {
        let (g0, g5, g1) = (run(sym, 0.0, 1.0), run(sym, 0.5, 1.0), run(sym, 1.0, 1.0));
        for y in (0..h as usize).step_by(4) {
            for x in (0..w as usize).step_by(4) {
                let (p0, p5, p1) = (
                    read_rgba(&g0, x, y),
                    read_rgba(&g5, x, y),
                    read_rgba(&g1, x, y),
                );
                let luma = 0.2126 * p1[0] + 0.7152 * p1[1] + 0.0722 * p1[2];
                for c in 0..3 {
                    assert!((p0[c] - luma).abs() < 1e-5, "sym={sym} c={c}");
                    assert!(
                        (p5[c] - 0.5 * (p0[c] + p1[c])).abs() < 1e-5,
                        "sym={sym} c={c}"
                    );
                }
                if sym == 0.2 {
                    for v in &p1[..3] {
                        let step = *v * 255.0;
                        assert!((step - step.round()).abs() < 1e-4, "quantized: {v}");
                        assert!((0.0..=1.0).contains(v), "clamped: {v}");
                    }
                }
            }
        }
    }
    let (q, full) = (run(0.5, 1.0, 0.25), run(0.5, 1.0, 1.0));
    let mut above_knee = 0u32;
    for y in 0..h as usize {
        for x in 0..w as usize {
            let (pq, pf) = (read_rgba(&q, x, y), read_rgba(&full, x, y));
            for c in 0..3 {
                let a = 4.0 * (pq[c] - 0.5);
                if a.abs() > 0.55 {
                    above_knee += 1;
                    let want = a.signum() * (0.5 + 0.5 * (a.abs() - 0.5));
                    assert!(((pf[c] - 0.5) - want).abs() < 1e-4, "knee at a={a}");
                }
            }
        }
    }
    assert!(above_knee > 100, "expected pixels past 0.55 knee");
}

#[test]
#[ignore]
fn film_grain_colored_offset_shift_and_unclamped_layer() {
    use vidcut_project::model::{FilmGrain, GrainComposite};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (128, 128);
    let color = [0.8_f32, 0.3, 0.1, 1.0];
    let run = |offset: f64, strength: f64, mode: GrainComposite, only: bool, tone: f64| {
        let grain = FilmGrain {
            grain_composite: Some(mode),
            opacity: Some(1.0),
            grain_only: only,
            grain_strength: Some(strength),
            offset: Some(offset),
            symmetry: Some(0.5),
            softness: Some(0.0),
            saturation: Some(1.0),
            shadows: Some(tone),
            midtones: Some(tone),
            highlights: Some(tone),
            ..FilmGrain::default()
        };
        render_effect(
            &on,
            solid_rgba(w, h, color),
            grain_effect(grain),
            1.0,
            (w, h),
        )
    };
    let low_ll = read_rgba(
        &run(0.25, 0.0, GrainComposite::LinearLight, false, 0.5),
        16,
        16,
    );
    let high_ll = read_rgba(
        &run(0.75, 0.0, GrainComposite::LinearLight, false, 0.5),
        16,
        16,
    );
    let low_ov = read_rgba(&run(0.25, 0.0, GrainComposite::Overlay, false, 0.5), 16, 16);
    for (got, want) in [
        (low_ll, [0.7980392_f32, 0.2980392, 0.0980392]),
        (high_ll, [0.8019608, 0.3019608, 0.1019608]),
        (low_ov, [0.7996078, 0.2994118, 0.0998039]),
    ] {
        for c in 0..3 {
            assert!(
                (got[c] - want[c]).abs() < 1e-5,
                "c={c}: {got:?} vs {want:?}"
            );
        }
    }
    let only = run(0.25, 1.0, GrainComposite::LinearLight, true, 1.0);
    let comp = run(0.25, 1.0, GrainComposite::LinearLight, false, 1.0);
    let (mut unclamped_high, mut clipped_low) = (0u32, 0u32);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let (po, pc) = (read_rgba(&only, x, y), read_rgba(&comp, x, y));
            let n = po[0] - 0.25;
            if n > 0.35 {
                unclamped_high += 1;
                assert!(pc[0] > 2.2, "L must stay unclamped: n={n} out={}", pc[0]);
            }
            if n < -0.35 {
                clipped_low += 1;
                assert!(
                    (pc[0] - (-0.2)).abs() < 1e-4,
                    "dn clips at -0.25: {}",
                    pc[0]
                );
            }
        }
    }
    assert!(unclamped_high > 50 && clipped_low > 50);
}

#[test]
#[ignore]
fn glow_reflect_in_camera_wraps_periodically() {
    use vidcut_project::model::{Effect, EffectKind, Glow, GlowFraming, GlowOutput};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (256, 144);
    let effect = Effect {
        on: true,
        kind: EffectKind::Glow(Box::new(Glow {
            output: Some(GlowOutput::GlowAlone),
            threshold: Some(0.0),
            spread: Some(10.0),
            gain: Some(0.25),
            framing: Some(GlowFraming::ReflectInCamera),
            ..Glow::default()
        })),
        blend: None,
        use_alpha: true,
        render_cache: false,
        mask: None,
        keys: Vec::new(),
    };
    let out = render_effect(&on, uv_ramp(w, h), effect, 1.0, (w, h));
    for (x, want) in [
        (0usize, 0.4849271_f32),
        (64, 0.4852668),
        (128, 0.4860152),
        (192, 0.4867337),
        (255, 0.4870019),
    ] {
        let got = read_rgba(&out, x, 72)[0];
        assert!((got - want).abs() < 2e-4, "x={x}: got {got} want {want}");
    }
}

#[test]
#[ignore]
fn glow_zoomed_stripes_stay_flat_across_grid_step() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{Effect, EffectKind, Glow, GlowFraming, GlowOutput};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (1920, 1080);
    let stripes = || {
        let mut f = vidcut_media::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, w, h);
        let stride = f.stride(0);
        let data = f.data_mut(0);
        for y in 0..h as usize {
            let row = &mut data[y * stride..y * stride + w as usize * 16];
            for x in 0..w as usize {
                let v = if x % 2 == 0 { 1.0_f32 } else { 0.0_f32 };
                for (c, val) in [v, v, v, 1.0_f32].iter().enumerate() {
                    row[x * 16 + c * 4..x * 16 + c * 4 + 4].copy_from_slice(&val.to_le_bytes());
                }
            }
        }
        f
    };
    let mean_at = |spread: f64| {
        let effect = Effect {
            on: true,
            kind: EffectKind::Glow(Box::new(Glow {
                output: Some(GlowOutput::GlowAlone),
                threshold: Some(0.0),
                spread: Some(spread),
                gain: Some(0.5),
                framing: Some(GlowFraming::ReflectInCamera),
                ..Glow::default()
            })),
            blend: None,
            use_alpha: true,
            render_cache: false,
            mask: None,
            keys: Vec::new(),
        };
        let out = render_effect(&on, stripes(), effect, 2.0, (w, h));
        read_rgba(&out, 960, 540)[0]
    };
    let (at_16, at_32) = (mean_at(2.5), mean_at(3.0));
    assert!((at_16 - 0.999).abs() < 0.01, "g=16 mean={at_16}");
    assert!((at_32 - 0.999).abs() < 0.01, "g=32 mean={at_32}");
    assert!(
        (at_32 - at_16).abs() < 0.005,
        "no 1.26x jump: {at_16} vs {at_32}"
    );
}

fn enabled_effect(kind: vidcut_project::model::EffectKind) -> vidcut_project::model::Effect {
    vidcut_project::model::Effect {
        on: true,
        kind,
        blend: None,
        use_alpha: true,
        render_cache: false,
        mask: None,
        keys: Vec::new(),
    }
}

#[test]
#[ignore]
fn gpu_dynamic_uniform_ring_renders_sharpen_vignette_and_titles_across_wraps() {
    use crate::screen::{Picture, TitleOver, TitlePicture};
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{EffectKind, Sharpen, TimelineSpace, Vignette};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (32u32, 32u32);
    let mut f = vidcut_media::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, w, h);
    let stride = f.stride(0);
    for y in 0..h as usize {
        let row = &mut f.data_mut(0)[y * stride..y * stride + w as usize * 16];
        for x in 0..w as usize {
            let v = if x < 16 { 0.2f32 } else { 0.8f32 };
            let g = if y < 16 { 0.3f32 } else { 0.7f32 };
            for (c, val) in [v, g, 0.5f32, 1.0f32].iter().enumerate() {
                row[x * 16 + c * 4..x * 16 + c * 4 + 4].copy_from_slice(&val.to_le_bytes());
            }
        }
    }
    let pic = Arc::new(Picture::new(f, 0, None, None));
    let title = TitleOver {
        picture: Arc::new(TitlePicture {
            left: 8,
            top: 8,
            width: 8,
            height: 8,
            lift: 0.0,
            travel: 0.0,
            frame: (w, h),
            float: false,
            rgba: [255, 0, 0, 128].repeat(64),
        }),
        dx: 0,
        dy: 0,
        turn: [0.0, 0.0, 1.0, 0.0],
        alpha: 1.0,
        placed: Vec::new(),
        nth: 0,
    };
    let mut item = placed_with_grade(None);
    item.picture
        .effects
        .push(enabled_effect(EffectKind::Sharpen(Sharpen {
            sharpen_amount: Some(2.5),
            sharpen_chroma: Some(2.0),
            ..Default::default()
        })));
    item.picture
        .effects
        .push(enabled_effect(EffectKind::Vignette(Vignette {
            size: Some(0.6),
            softness: Some(0.5),
            ..Default::default()
        })));
    let mut screen = super::super::Screen::for_export();
    let render = |screen: &mut super::super::Screen, it: &vidcut_plan::render::Placed| {
        screen.draw(
            drawing(&on),
            Some(&pic),
            std::slice::from_ref(&title),
            (&[vec![it.clone()]], &[], TimelineSpace::Sdr),
            w,
            h,
        );
        screen
            .encoded(
                drawing(&on),
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::super::Sink::Memory,
            )
            .expect("encoded")
    };
    let first = render(&mut screen, &item);
    let dummy = vec![0u8; super::super::PARAMS];
    for _ in 0..800 {
        let _ = drawing(&on).picture_bind(&dummy, (&drawing(&on).blank, &drawing(&on).blank));
        drawing(&on).flush_uniforms();
    }
    let mut moved = item.clone();
    moved.picture.opacity = Some(0.99);
    let _ = render(&mut screen, &moved);
    let second = render(&mut screen, &item);
    for (x, y) in [(12, 12), (16, 16), (2, 2)] {
        assert_eq!(read_rgba(&first, x, y), read_rgba(&second, x, y));
    }
    assert!(read_rgba(&first, 12, 12)[0] > read_rgba(&first, 2, 2)[0] + 0.2);
}
