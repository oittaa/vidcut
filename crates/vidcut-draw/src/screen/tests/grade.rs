use std::sync::Arc;
use vidcut_project::model::NextIds;

use super::{offscreen_test_lock, placed_with_grade, read_rgba};
use crate::screen::drawing;
use vidcut_media::card::{Offscreen, offscreen};

fn rgba32_frame(
    w: u32,
    h: u32,
    pixel: impl Fn(u32, u32) -> [f32; 4],
) -> vidcut_media::ffmpeg::frame::Video {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_media::ffmpeg::util::color;

    let mut f = vidcut_media::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, w, h);
    f.set_color_primaries(color::Primaries::BT709);
    f.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
    f.set_color_space(color::Space::RGB);
    f.set_color_range(color::Range::JPEG);
    let stride = f.stride(0);
    let data = f.data_mut(0);
    for y in 0..h {
        let row = &mut data[y as usize * stride..y as usize * stride + w as usize * 16];
        for x in 0..w {
            let c = pixel(x, y);
            for (ch, v) in c.into_iter().enumerate() {
                let off = x as usize * 16 + ch * 4;
                row[off..off + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    f
}

fn render_matte(
    on: &Offscreen,
    (w, h): (u32, u32),
    matte: vidcut_project::model::MatteNode,
    matte_frame: Option<vidcut_media::ffmpeg::frame::Video>,
    edit_pan_px: f64,
    direct_rgb: bool,
) -> vidcut_media::ffmpeg::frame::Video {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{
        AlphaOutput, Grade, GradeLink, GradeNode, GradeTool, TimelineSpace,
    };

    let mut g = Grade::usual([f64::from(w), f64::from(h)]);
    let media = matte
        .media
        .unwrap_or_else(|| NextIds::first().alloc_media());
    let timing = matte.timing;
    let alpha = !matte.lum;
    g.nodes.push(GradeNode::mixer(
        GradeTool::Matte(matte),
        Vec::new(),
        [0.0, 1.0],
    ));
    if direct_rgb {
        g.output = Some(GradeLink::picture(2));
    } else {
        g.alpha = Some(AlphaOutput {
            link: Some(GradeLink::key(2)),
        });
    }
    let mut item = placed_with_grade(Some(g));
    item.picture.position = (edit_pan_px != 0.0).then_some([0.5 + edit_pan_px / f64::from(w), 0.5]);
    let placed = [vec![item]];
    let mattes: Vec<crate::screen::Matted> = matte_frame
        .into_iter()
        .map(|frame| crate::screen::Matted {
            media,
            timing,
            alpha,
            picture: Arc::new(crate::screen::Picture::new(frame, 0, None, None)),
        })
        .collect();
    let src = crate::screen::Picture::new(
        rgba32_frame(w, h, |_, _| [1.0, 1.0, 1.0, 1.0]),
        0,
        None,
        None,
    )
    .with_mattes(mattes);
    let pic = Arc::new(src);
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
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
fn matte_key_lock_on_follows_edit_and_off_ignores_edit_transform() {
    use vidcut_project::model::{MatteNode, MatteTransform};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    let box_frame = || {
        rgba32_frame(w, h, |x, y| {
            let v = if (20..36).contains(&x) && (12..24).contains(&y) {
                1.0
            } else {
                0.0
            };
            [v, v, v, 1.0]
        })
    };
    let media = NextIds::first().alloc_media();
    let mut locked = MatteNode::new(media, true);
    locked.lock = true;
    locked.transform = MatteTransform {
        pan: 1024.0,
        zoom: 2.0,
        ..MatteTransform::default()
    };
    let out_locked = render_matte(&on, (w, h), locked, Some(box_frame()), 10.0, false);
    assert_eq!(read_rgba(&out_locked, 29, 18)[3], 0.0);
    assert_eq!(read_rgba(&out_locked, 30, 18)[3], 1.0);
    assert_eq!(read_rgba(&out_locked, 45, 18)[3], 1.0);
    assert_eq!(read_rgba(&out_locked, 46, 18)[3], 0.0);

    let mut unlocked = MatteNode::new(media, true);
    unlocked.lock = false;
    let out_free = render_matte(&on, (w, h), unlocked, Some(box_frame()), 10.0, false);
    assert_eq!(read_rgba(&out_free, 19, 18)[3], 0.0);
    assert_eq!(read_rgba(&out_free, 20, 18)[3], 1.0);
    assert_eq!(read_rgba(&out_free, 35, 18)[3], 1.0);
    assert_eq!(read_rgba(&out_free, 36, 18)[3], 0.0);
}

#[test]
#[ignore]
fn matte_key_unlocked_pan_tilt_zoom_and_clockwise_rotate() {
    use vidcut_project::model::{MatteNode, MatteTransform};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    let box_frame = || {
        rgba32_frame(w, h, |x, y| {
            let v = if (20..36).contains(&x) && (12..24).contains(&y) {
                1.0
            } else {
                0.0
            };
            [v, v, v, 1.0]
        })
    };
    let media = NextIds::first().alloc_media();
    let mut shifted = MatteNode::new(media, true);
    shifted.lock = false;
    shifted.transform = MatteTransform {
        pan: 1024.0,
        tilt: 1024.0,
        ..MatteTransform::default()
    };
    let out_shift = render_matte(&on, (w, h), shifted, Some(box_frame()), 0.0, false);
    assert_eq!(read_rgba(&out_shift, 35, 9)[3], 0.0);
    assert_eq!(read_rgba(&out_shift, 36, 9)[3], 1.0);
    assert_eq!(read_rgba(&out_shift, 51, 9)[3], 1.0);
    assert_eq!(read_rgba(&out_shift, 52, 9)[3], 0.0);
    assert_eq!(read_rgba(&out_shift, 44, 2)[3], 0.0);
    assert_eq!(read_rgba(&out_shift, 44, 3)[3], 1.0);
    assert_eq!(read_rgba(&out_shift, 44, 14)[3], 1.0);
    assert_eq!(read_rgba(&out_shift, 44, 15)[3], 0.0);

    let mut zoomed = MatteNode::new(media, true);
    zoomed.lock = false;
    zoomed.transform = MatteTransform {
        zoom: 2.0,
        ..MatteTransform::default()
    };
    let out_zoom = render_matte(&on, (w, h), zoomed, Some(box_frame()), 0.0, false);
    assert!(read_rgba(&out_zoom, 10, 18)[3] > 0.9);
    assert!(read_rgba(&out_zoom, 38, 18)[3] > 0.9);
    assert!(read_rgba(&out_zoom, 4, 18)[3] < 0.05);

    let ramp = rgba32_frame(36, 36, |x, _| {
        let v = (x as f32 + 0.5) / 36.0;
        [v, v, v, 1.0]
    });
    let mut rotated = MatteNode::new(media, true);
    rotated.lock = false;
    rotated.transform = MatteTransform {
        rotate: 90.0,
        ..MatteTransform::default()
    };
    let out_rot = render_matte(&on, (36, 36), rotated, Some(ramp), 0.0, false);
    assert!((read_rgba(&out_rot, 18, 4)[3] - 4.5 / 36.0).abs() < 0.03);
    assert!((read_rgba(&out_rot, 18, 31)[3] - 31.5 / 36.0).abs() < 0.03);
}

#[test]
#[ignore]
fn matte_key_fractional_pan_resamples_with_ringing() {
    use vidcut_project::model::{MatteNode, MatteTransform};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    let box_frame = rgba32_frame(w, h, |x, y| {
        let v = if (20..36).contains(&x) && (12..24).contains(&y) {
            1.0
        } else {
            0.0
        };
        [v, v, v, 1.0]
    });
    let mut frac = MatteNode::new(NextIds::first().alloc_media(), true);
    frac.lock = false;
    frac.transform = MatteTransform {
        pan: 32.0,
        ..MatteTransform::default()
    };
    let out = render_matte(&on, (w, h), frac, Some(box_frame), 0.0, true);
    let outside: Vec<f32> = (14..20).map(|x| read_rgba(&out, x, 18)[0]).collect();
    let inside: Vec<f32> = (21..26).map(|x| read_rgba(&out, x, 18)[0]).collect();
    assert!(
        outside.iter().any(|&v| v < -0.01),
        "no undershoot: {outside:?}"
    );
    assert!(inside.iter().any(|&v| v > 1.01), "no overshoot: {inside:?}");
}

fn read_atlas_pixel(gpu: &super::super::Gpu, texture: &wgpu::Texture, x: u32, y: u32) -> [f32; 4] {
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let bpr = 256u32;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(bpr),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr),
                rows_per_image: Some(1),
            },
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..16);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let out: [f32; 4] =
        std::array::from_fn(|i| f32::from_le_bytes(data[i * 4..(i + 1) * 4].try_into().unwrap()));
    drop(data);
    buf.unmap();
    out
}

#[test]
#[ignore]
fn matte_key_tapped_renders_grayscale_alpha_and_black_when_missing() {
    use vidcut_project::model::{Grade, GradeNode, GradeTool, MatteNode, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    let mut ids = NextIds::first();
    let [m1, m2, m3] = std::array::from_fn(|_| ids.alloc_media());
    let mut g = Grade::usual([f64::from(w), f64::from(h)]);
    for (id, lum, col) in [(m1, true, 0.0), (m2, false, 1.0), (m3, true, 2.0)] {
        g.nodes.push(GradeNode::mixer(
            GradeTool::Matte(MatteNode::new(id, lum)),
            Vec::new(),
            [col, 1.0],
        ));
    }
    let graded = vidcut_project::grade::Graded::tapped(&g).unwrap();
    let own = super::super::blur::Texture::new(drawing(&on), (w, h));
    let scratch = [
        super::super::blur::Texture::new(drawing(&on), (w, h)),
        super::super::blur::Texture::new(drawing(&on), (w, h)),
    ];
    let mut worked = super::super::blur::Worked::default();
    worked.set_frame([1.0, 1.0], [f64::from(w), f64::from(h)]);
    let mut blurred = super::super::blur::Blurred::default();
    blurred.sized(drawing(&on), (w, h), (w, h), 1, &Default::default());
    let timing = vidcut_project::model::MatteTiming::default();
    let mk = |c: [f32; 4]| {
        Arc::new(crate::screen::Picture::new(
            rgba32_frame(w, h, move |_, _| c),
            0,
            None,
            None,
        ))
    };
    let mattes = [
        crate::screen::Matted {
            media: m1,
            timing,
            alpha: false,
            picture: mk([1.0, 0.0, 0.0, 1.0]),
        },
        crate::screen::Matted {
            media: m2,
            timing,
            alpha: true,
            picture: mk([1.0, 0.0, 0.0, 0.6]),
        },
    ];
    let atlas = super::super::Wide::new(drawing(&on), (w * 4, h), TimelineSpace::Sdr);
    let places = [(0, 0), (w, 0), (w * 2, 0), (w * 3, 0)];
    let back = vidcut_project::place::frame_back((f64::from(w), f64::from(h)));
    let on_frame = vidcut_project::place::OnFrame::plain((f64::from(w), f64::from(h)), 0);
    let mut enc = on.card.device.create_command_encoder(&Default::default());
    blurred.mattes(drawing(&on), 0, &mattes, &mut enc);
    let room = (&scratch, &mut worked, blurred.layer_mattes(0));
    let how = (
        &graded,
        &back,
        back,
        [f64::from(w), f64::from(h)],
        &on_frame,
    );
    super::super::blur::tapped_into(
        drawing(&on),
        &own,
        room,
        how,
        Some((&atlas.texture, &places)),
        None,
        &mut enc,
    );
    drawing(&on).submit([enc.finish()]);
    let read = |cell: u32| read_atlas_pixel(drawing(&on), &atlas.texture, cell * w + w / 2, h / 2);
    let lum = read(1);
    assert!(
        (lum[0] - 0.2126).abs() < 1e-3
            && (lum[0] - lum[1]).abs() < 1e-5
            && (lum[0] - lum[2]).abs() < 1e-5
            && (lum[3] - 1.0).abs() < 1e-5,
        "{lum:?}"
    );
    let alp = read(2);
    assert!(
        (alp[0] - 0.6).abs() < 1e-3
            && (alp[0] - alp[1]).abs() < 1e-5
            && (alp[0] - alp[2]).abs() < 1e-5
            && (alp[3] - 1.0).abs() < 1e-5,
        "{alp:?}"
    );
    assert_eq!(read(3), [0.0, 0.0, 0.0, 1.0]);
}

#[test]
#[ignore]
fn matte_key_unlinked_matte_thumbnail_renders_via_screen_draw() {
    use vidcut_project::model::{
        Grade, GradeNode, GradeTool, MatteNode, MatteTiming, TimelineSpace,
    };

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (64, 36);
    let mut ids = NextIds::first();
    let (media, clip) = (ids.alloc_media(), ids.alloc_clip());
    let mut g = Grade::usual([f64::from(w), f64::from(h)]);
    g.nodes.push(GradeNode::mixer(
        GradeTool::Matte(MatteNode::new(media, true)),
        Vec::new(),
        [0.0, 1.0],
    ));
    let mut item = placed_with_grade(Some(g));
    item.clip = Some(clip);
    let placed = [vec![item]];
    let mattes = vec![crate::screen::Matted {
        media,
        timing: MatteTiming::default(),
        alpha: false,
        picture: Arc::new(crate::screen::Picture::new(
            rgba32_frame(w, h, |_, _| [1.0, 0.0, 0.0, 1.0]),
            0,
            None,
            None,
        )),
    }];
    let pic = Arc::new(
        crate::screen::Picture::new(
            rgba32_frame(w, h, |_, _| [0.0, 0.0, 1.0, 1.0]),
            0,
            None,
            None,
        )
        .with_mattes(mattes),
    );
    let mut screen = super::super::Screen::new();
    screen.set_shots(Some(vidcut_project::scopes::ShotsWanted {
        of: vidcut_project::scopes::ShotsOf::Clip(clip),
        height: h,
        refresh: true,
    }));
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        w,
        h,
    );
    let shown = screen.shots().expect("shots");
    let (_, [x, y, cw, ch]) = shown
        .cells
        .iter()
        .copied()
        .find(|(n, _)| *n == 2)
        .expect("matte cell");
    let wide = screen.shots.wide_texture().expect("wide atlas");
    let px = read_atlas_pixel(drawing(&on), wide, x + cw / 2, y + ch / 2);
    assert!(
        (px[0] - 0.2126).abs() < 1e-3
            && (px[0] - px[1]).abs() < 1e-5
            && (px[0] - px[2]).abs() < 1e-5
            && (px[3] - 1.0).abs() < 1e-5,
        "{px:?}"
    );
}

fn run_cst_gpu(
    gpu: &super::super::Gpu,
    pixels: &[[f32; 4]],
    alpha: vidcut_project::model::AlphaMode,
    item: vidcut_plan::render::Placed,
) -> Vec<[f32; 4]> {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::TimelineSpace;

    let tile = 4usize;
    let w = (pixels.len() * tile) as u32;
    let h = tile as u32;
    let mut f = vidcut_media::ffmpeg::frame::Video::new(Pixel::GBRAPF32LE, w, h);
    vidcut_media::card::held::tag(&mut f, TimelineSpace::Sdr);
    for (plane, ch) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
        let stride = f.stride(plane);
        let data = f.data_mut(plane);
        for y in 0..tile {
            let row = &mut data[y * stride..y * stride + w as usize * 4];
            for (i, px) in pixels.iter().enumerate() {
                let bytes = px[ch].to_le_bytes();
                for dx in 0..tile {
                    let x = i * tile + dx;
                    row[x * 4..(x + 1) * 4].copy_from_slice(&bytes);
                }
            }
        }
    }
    let pic = Arc::new(crate::screen::Picture::new(f, 0, None, None).with_alpha_mode(alpha));
    let placed = [vec![item]];
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        gpu,
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        w,
        h,
    );
    let out = screen
        .encoded(
            gpu,
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    (0..pixels.len())
        .map(|i| read_rgba(&out, i * tile + 2, 2))
        .collect()
}

fn cst_effect_item(
    t: vidcut_project::model::ColorSpaceTransform,
    use_alpha: bool,
) -> vidcut_plan::render::Placed {
    let mut item = placed_with_grade(None);
    let mut e = vidcut_project::model::EffectType::ColorSpaceTransform.made();
    e.kind = vidcut_project::model::EffectKind::ColorSpaceTransform(t);
    e.use_alpha = use_alpha;
    item.picture.effects.push(e);
    item
}

fn run_cst_gray(
    gpu: &super::super::Gpu,
    t: vidcut_project::model::ColorSpaceTransform,
    vals: &[f32],
) -> Vec<f32> {
    let pixels: Vec<_> = vals.iter().map(|&v| [v, v, v, 1.0]).collect();
    run_cst_gpu(
        gpu,
        &pixels,
        vidcut_project::model::AlphaMode::Straight,
        cst_effect_item(t, true),
    )
    .into_iter()
    .map(|p| p[0])
    .collect()
}

fn assert_close_slice(got: &[f32], want: &[f32], tag: &str) {
    for (i, (&g, &w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() < 1e-4, "{tag}[{i}] got={g} want={w}");
    }
}

#[test]
#[ignore]
fn gpu_cst_new_gammas_match_rec709a_cineon_redlogfilm_and_stops() {
    use vidcut_project::model::{ColorSpaceTransform, TransformGamma as G, TransformToneMapping};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let run = |in_g, out_g, vals: &[f32]| -> Vec<f32> {
        run_cst_gray(
            drawing(&on),
            ColorSpaceTransform {
                input_gamma: Some(in_g),
                output_gamma: Some(out_g),
                tone_mapping: Some(TransformToneMapping::None),
                ..Default::default()
            },
            vals,
        )
    };
    assert_close_slice(
        &run(G::Linear, G::Rec709A, &[0.18, 0.5, -0.25]),
        &[0.417_091, 0.702_250, -0.493_155],
        "709a_enc",
    );
    assert_close_slice(
        &run(G::Rec709A, G::Linear, &[0.5, -0.5]),
        &[0.256_850, -0.256_850],
        "709a_dec",
    );
    let cin_enc = run(G::Linear, G::CineonFilmLog, &[-0.02, 0.0, 0.18, 1.0]);
    let rlf_enc = run(G::Linear, G::RedLogFilm, &[-0.02, 0.0, 0.18, 1.0]);
    assert_eq!(cin_enc, rlf_enc);
    assert_close_slice(
        &cin_enc,
        &[0.0, 0.092_864, 0.457_320, 0.669_599],
        "cineon_enc",
    );
    assert_close_slice(
        &run(G::CineonFilmLog, G::Linear, &[0.0, 0.5, 1.0]),
        &[-0.005_651, 0.256_005, 13.521_695],
        "cineon_dec",
    );
    assert_close_slice(
        &run(G::Linear, G::Stops18Gray, &[0.0, 0.18, 1.0, 100.0]),
        &[0.0, 0.5, 0.635_665, 1.0],
        "stops_enc",
    );
    assert_close_slice(
        &run(G::Stops18Gray, G::Linear, &[0.0, 0.5, 1.0]),
        &[0.000_324, 0.18, 100.0],
        "stops_dec",
    );
}

#[test]
#[ignore]
fn gpu_cst_dci_decode_and_clip() {
    use vidcut_project::model::{
        ColorSpaceTransform, TransformGamma as G, TransformToneMapping as TM,
    };

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    assert_close_slice(
        &run_cst_gray(
            drawing(&on),
            ColorSpaceTransform {
                input_gamma: Some(G::Dci),
                output_gamma: Some(G::Linear),
                tone_mapping: Some(TM::None),
                ..Default::default()
            },
            &[1.0],
        ),
        &[1.091_042],
        "dci_dec",
    );
    assert_close_slice(
        &run_cst_gray(
            drawing(&on),
            ColorSpaceTransform {
                input_gamma: Some(G::Dci),
                output_gamma: Some(G::Linear),
                tone_mapping: Some(TM::Clip),
                ..Default::default()
            },
            &[1.0],
        ),
        &[1.0],
        "dci_to_lin_clip",
    );
    assert_close_slice(
        &run_cst_gray(
            drawing(&on),
            ColorSpaceTransform {
                input_gamma: Some(G::Linear),
                output_gamma: Some(G::Dci),
                tone_mapping: Some(TM::Clip),
                ..Default::default()
            },
            &[1.0, 1.5],
        ),
        &[0.967_043, 1.0],
        "lin_to_dci_clip",
    );
    for fwd in [false, true] {
        assert_close_slice(
            &run_cst_gray(
                drawing(&on),
                ColorSpaceTransform {
                    input_gamma: Some(G::SonySLog3),
                    output_gamma: Some(G::Dci),
                    tone_mapping: Some(TM::Clip),
                    custom_max_output: Some(true),
                    max_output: Some(48.0),
                    forward_ootf: Some(fwd),
                    ..Default::default()
                },
                &[1.0],
            ),
            &[0.729_199],
            "slog3_to_dci_48",
        );
    }
    assert_close_slice(
        &run_cst_gray(
            drawing(&on),
            ColorSpaceTransform {
                input_gamma: Some(G::Dci),
                output_gamma: Some(G::Rec2100St2084),
                tone_mapping: Some(TM::Clip),
                ..Default::default()
            },
            &[0.5, 1.0, 1.5, 2.0, 4.0],
        ),
        &[0.416_144, 0.589_608, 0.700_262, 0.751_609, 0.751_609],
        "dci_to_pq_clip",
    );
}

#[test]
#[ignore]
fn gpu_cst_both_ootf_matches_forward_only() {
    use vidcut_project::model::{
        ColorSpaceTransform, TransformGamma as G, TransformToneMapping as TM,
    };

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let fwd_only = ColorSpaceTransform {
        input_gamma: Some(G::Rec2100Hlg),
        output_gamma: Some(G::Rec2100St2084),
        tone_mapping: Some(TM::None),
        hdr_standard_conversion: Some(false),
        forward_ootf: Some(true),
        ..Default::default()
    };
    let both = ColorSpaceTransform {
        inverse_ootf: Some(true),
        ..fwd_only.clone()
    };
    assert_eq!(
        run_cst_gray(drawing(&on), both, &[0.2, 0.5, 0.8]),
        run_cst_gray(drawing(&on), fwd_only, &[0.2, 0.5, 0.8])
    );
}

#[test]
#[ignore]
fn gpu_cst_comp_pre_divide_post_multiply_and_clip_use_alpha() {
    use vidcut_project::model::{
        AlphaMode, ColorSpaceTransform, Composition, EffectKind, Node, Tool, TransformGamma as G,
        TransformToneMapping as TM,
    };

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let px = [[0.4f32, 0.1, 0.05, 0.5]];
    let cst = ColorSpaceTransform {
        input_gamma: Some(G::Linear),
        output_gamma: Some(G::Gamma24),
        tone_mapping: Some(TM::None),
        ..Default::default()
    };
    let run_node = |pre_div: bool| -> [f32; 4] {
        let mut comp = Composition::plain();
        let mut node = Node::new(
            "ColorSpaceTransform1",
            Tool::Effect(EffectKind::ColorSpaceTransform(cst.clone())),
            [1.0, 0.0],
        );
        node.input = Some("MediaIn1".into());
        node.pre_divide_post_multiply = pre_div;
        comp.nodes.push(node);
        comp.nodes[1].input = Some("ColorSpaceTransform1".into());
        let mut item = placed_with_grade(None);
        item.picture.composition = Some(comp);
        run_cst_gpu(drawing(&on), &px, AlphaMode::Premultiplied, item)[0]
    };
    let pre_on = run_node(true);
    let pre_off = run_node(false);
    let clip_on = run_cst_gpu(
        drawing(&on),
        &px,
        AlphaMode::Premultiplied,
        cst_effect_item(cst.clone(), true),
    )[0];
    let clip_off = run_cst_gpu(
        drawing(&on),
        &px,
        AlphaMode::Premultiplied,
        cst_effect_item(cst, false),
    )[0];
    assert_eq!(clip_on, clip_off);
    for (c, want) in [0.455_607f32, 0.255_701, 0.191_559, 0.5]
        .into_iter()
        .enumerate()
    {
        assert!(
            (pre_on[c] - want).abs() < 1e-4,
            "pre_on[{c}]={} want={want}",
            pre_on[c]
        );
        assert!(
            (clip_on[c] - want).abs() < 1e-4,
            "clip_on[{c}]={} want={want}",
            clip_on[c]
        );
    }
    for (c, want) in [0.682_640f32, 0.383_119, 0.287_015, 0.5]
        .into_iter()
        .enumerate()
    {
        assert!(
            (pre_off[c] - want).abs() < 1e-4,
            "pre_off[{c}]={} want={want}",
            pre_off[c]
        );
    }
}

fn render_qualifier_key(
    gpu: &super::super::Gpu,
    (w, h): (u32, u32),
    src: vidcut_media::ffmpeg::frame::Video,
    q: vidcut_project::model::Qualifier,
) -> vidcut_media::ffmpeg::frame::Video {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{AlphaOutput, Grade, GradeLink, TimelineSpace};

    let mut g = Grade::usual([f64::from(w), f64::from(h)]);
    g.nodes[0].qualifier = q;
    g.alpha = Some(AlphaOutput {
        link: Some(GradeLink::key(1)),
    });
    let placed = [vec![placed_with_grade(Some(g))]];
    let pic = Arc::new(crate::screen::Picture::new(src, 0, None, None));
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        gpu,
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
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
fn gpu_qualifier_hard_rgb_edges_match_f32_threshold_and_complement() {
    use vidcut_project::model::{Qualifier, QualifierMode};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let vals: [f32; 11] = [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0];
    let sliders: [f64; 11] = [
        50.0, 52.5, 55.0, 57.5, 60.0, 62.5, 65.0, 67.5, 70.0, 72.5, 75.0,
    ];
    let want_high = [0.0f32, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0];
    let strip = || {
        rgba32_frame(44, 4, |x, _| {
            let v = vals[(x as usize / 4).min(10)];
            [v, 0.5, 0.5, 1.0]
        })
    };
    for (i, &s) in sliders.iter().enumerate() {
        let q_hi = Qualifier {
            mode: QualifierMode::Rgb,
            red_high: s,
            ..Qualifier::default()
        };
        let q_lo = Qualifier {
            mode: QualifierMode::Rgb,
            red_low: s,
            ..Qualifier::default()
        };
        let hi = read_rgba(
            &render_qualifier_key(drawing(&on), (44, 4), strip(), q_hi),
            i * 4 + 2,
            2,
        )[3];
        let lo = read_rgba(
            &render_qualifier_key(drawing(&on), (44, 4), strip(), q_lo),
            i * 4 + 2,
            2,
        )[3];
        assert_eq!(hi, want_high[i], "high slider={s}");
        assert_eq!(lo, 1.0 - want_high[i], "low slider={s}");
    }
}

#[test]
#[ignore]
fn gpu_qualifier_rgb_switch_off_soft_edges_never_apply_phi() {
    use vidcut_project::model::{Qualifier, QualifierMode};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let vals: [f32; 7] = [0.1, 0.2, 0.3, 0.5, 0.7, 0.8, 0.9];
    let want: [f32; 7] = [0.15625, 0.5, 0.84375, 1.0, 0.84375, 0.5, 0.15625];
    let strip = || {
        rgba32_frame(28, 4, |x, _| {
            let v = vals[(x as usize / 4).min(6)];
            [v, 0.5, 0.5, 1.0]
        })
    };
    let mut results = Vec::new();
    for (g_on, b_on) in [(true, true), (true, false), (false, true), (false, false)] {
        let q = Qualifier {
            mode: QualifierMode::Rgb,
            red_low: 55.0,
            red_high: 70.0,
            red_low_soft: 10.0,
            red_high_soft: 10.0,
            green: g_on,
            blue: b_on,
            ..Qualifier::default()
        };
        let out = render_qualifier_key(drawing(&on), (28, 4), strip(), q);
        let row: Vec<f32> = (0..7).map(|i| read_rgba(&out, i * 4 + 2, 2)[3]).collect();
        assert_close_slice(&row, &want, "rgb_soft");
        results.push(row);
    }
    for row in &results[1..] {
        assert_eq!(row, &results[0]);
    }
    let all_off = Qualifier {
        mode: QualifierMode::Rgb,
        red: false,
        green: false,
        blue: false,
        ..Qualifier::default()
    };
    let out_off = render_qualifier_key(drawing(&on), (28, 4), strip(), all_off);
    assert_eq!(read_rgba(&out_off, 2, 2)[3], 1.0);
}

#[test]
#[ignore]
fn gpu_qualifier_blur_radius_scales_with_height_and_runs_before_phi() {
    use vidcut_project::model::{Qualifier, QualifierMode};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let step = |w, h| {
        rgba32_frame(w, h, move |x, _| {
            let v = if x < w / 2 { 0.0 } else { 1.0 };
            [v, v, v, 1.0]
        })
    };
    let rgb_q = |blur| Qualifier {
        mode: QualifierMode::Rgb,
        red_low: 62.5,
        blur_radius: blur,
        ..Qualifier::default()
    };
    let out_1080 = render_qualifier_key(drawing(&on), (128, 1080), step(128, 1080), rgb_q(20.0));
    let out_720 = render_qualifier_key(drawing(&on), (128, 720), step(128, 720), rgb_q(20.0));
    let a1080 = |x| read_rgba(&out_1080, x, 540)[3];
    let a720 = |x| read_rgba(&out_720, x, 360)[3];
    assert!((a1080(63) + a1080(64) - 1.0).abs() < 1e-4);
    assert!(
        (a1080(64) - 0.593_281).abs() < 1e-4,
        "1080 r=20 x=64 {}",
        a1080(64)
    );
    assert!(
        (a1080(66) - 0.880_989).abs() < 1e-4,
        "1080 r=20 x=66 {}",
        a1080(66)
    );
    assert!(
        (a720(64) - 0.639_921).abs() < 1e-4,
        "720 r=20 x=64 {}",
        a720(64)
    );
    let out_wide = render_qualifier_key(drawing(&on), (128, 1080), step(128, 1080), rgb_q(100.0));
    let a_wide = |x| read_rgba(&out_wide, x, 540)[3];
    assert!(
        (a_wide(64) - 0.518_657).abs() < 2e-4,
        "1080 r=100 x=64 {}",
        a_wide(64)
    );
    assert!(
        (a_wide(74) - 0.837_065).abs() < 5e-4,
        "1080 r=100 x=74 {}",
        a_wide(74)
    );
    let lum_q = Qualifier {
        mode: QualifierMode::Lum,
        lum_low: 62.5,
        blur_radius: 20.0,
        ..Qualifier::default()
    };
    let out_lum = render_qualifier_key(drawing(&on), (128, 1080), step(128, 1080), lum_q);
    let mid = 0.5 * (read_rgba(&out_lum, 63, 540)[3] + read_rgba(&out_lum, 64, 540)[3]);
    assert!((mid - 3.0 / 7.0).abs() < 0.015, "lum blurred mid={mid}");
}

#[test]
#[ignore]
fn gpu_qualifier_clean_black_and_white_post_phi_and_order() {
    use vidcut_project::model::{Qualifier, QualifierMode};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let flat_half = || rgba32_frame(64, 36, |_, _| [0.5, 0.5, 0.5, 1.0]);
    let sample = |q| {
        read_rgba(
            &render_qualifier_key(drawing(&on), (64, 36), flat_half(), q),
            32,
            18,
        )[3]
    };
    let lum_cb = sample(Qualifier {
        mode: QualifierMode::Lum,
        lum_low: 62.5,
        lum_low_soft: 20.0,
        clean_black: 20.0,
        ..Qualifier::default()
    });
    assert!(
        (lum_cb - 0.219_011).abs() < 1e-3,
        "lum post-phi cb={lum_cb}"
    );
    let rgb_cb = sample(Qualifier {
        mode: QualifierMode::Rgb,
        red_low: 62.5,
        red_low_soft: 20.0,
        clean_black: 20.0,
        ..Qualifier::default()
    });
    let rgb_cw = sample(Qualifier {
        mode: QualifierMode::Rgb,
        red_low: 62.5,
        red_low_soft: 20.0,
        clean_white: 20.0,
        ..Qualifier::default()
    });
    let rgb_both = sample(Qualifier {
        mode: QualifierMode::Rgb,
        red_low: 62.5,
        red_low_soft: 20.0,
        clean_black: 20.0,
        clean_white: 20.0,
        ..Qualifier::default()
    });
    assert!((rgb_cb - 0.316_634).abs() < 1e-3, "rgb cb={rgb_cb}");
    assert!((rgb_cw - 0.683_366).abs() < 1e-3, "rgb cw={rgb_cw}");
    assert!((rgb_both - 0.432_753).abs() < 1e-3, "cb then cw={rgb_both}");
}

#[test]
#[ignore]
fn gpu_qualifier_clean_black_and_white_speckles_and_duals() {
    use vidcut_project::model::{Qualifier, QualifierMode};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let (w, h) = (1920, 1080);
    let speckles = |invert: bool| {
        rgba32_frame(w, h, move |x, y| {
            let hit = (x == 100 && y == 100)
                || ((200..204).contains(&x) && (100..104).contains(&y))
                || ((300..305).contains(&x) && (100..105).contains(&y))
                || x >= 960;
            let v = if hit ^ invert { 1.0 } else { 0.0 };
            [v, v, v, 1.0]
        })
    };
    let cb20 = render_qualifier_key(
        drawing(&on),
        (w, h),
        speckles(false),
        Qualifier {
            mode: QualifierMode::Rgb,
            red_low: 62.5,
            clean_black: 20.0,
            ..Qualifier::default()
        },
    );
    let cw20 = render_qualifier_key(
        drawing(&on),
        (w, h),
        speckles(true),
        Qualifier {
            mode: QualifierMode::Rgb,
            red_low: 62.5,
            clean_white: 20.0,
            ..Qualifier::default()
        },
    );
    assert_eq!(read_rgba(&cb20, 100, 100)[3], 0.0);
    assert_eq!(read_rgba(&cb20, 50, 100)[3], 0.0);
    assert_eq!(read_rgba(&cw20, 100, 100)[3], 1.0);
    assert_eq!(read_rgba(&cw20, 50, 100)[3], 1.0);
    for x in [100, 202, 302, 959, 960, 964, 968, 980] {
        let a = read_rgba(&cb20, x, 100)[3];
        let b = read_rgba(&cw20, x, 100)[3];
        assert!((b - (1.0 - a)).abs() < 1e-5, "dual x={x} cb={a} cw={b}");
    }
    let cb100 = render_qualifier_key(
        drawing(&on),
        (w, h),
        speckles(false),
        Qualifier {
            mode: QualifierMode::Rgb,
            red_low: 62.5,
            clean_black: 100.0,
            ..Qualifier::default()
        },
    );
    assert_eq!(read_rgba(&cb100, 202, 102)[3], 0.0);
    assert!(read_rgba(&cb100, 302, 102)[3] > 0.0);
}

#[test]
#[ignore]
fn gpu_qualifier_morph_circular_disk_radius_and_ops() {
    use vidcut_project::model::{MorphMode, Qualifier, QualifierMode};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let (w, h) = (128, 1080);
    let disk = || {
        rgba32_frame(w, h, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 540.0;
            let inside = dx * dx + dy * dy <= 30.0 * 30.0;
            let dot = (10..13).contains(&x) && (539..542).contains(&y);
            let hole = (63..66).contains(&x) && (539..542).contains(&y);
            let v = if (inside && !hole) || dot { 1.0 } else { 0.0 };
            [v, v, v, 1.0]
        })
    };
    let run = |mode, radius| {
        render_qualifier_key(
            drawing(&on),
            (w, h),
            disk(),
            Qualifier {
                mode: QualifierMode::Rgb,
                red_low: 62.5,
                morph_mode: mode,
                morph_radius: radius,
                ..Qualifier::default()
            },
        )
    };
    let noop = run(MorphMode::Shrink, 13.0);
    assert_eq!(read_rgba(&noop, 94, 540)[3], 1.0);
    assert_eq!(read_rgba(&noop, 11, 540)[3], 1.0);
    let open = run(MorphMode::Opening, 20.0);
    assert_eq!(read_rgba(&open, 11, 540)[3], 0.0);
    assert_eq!(read_rgba(&open, 84, 540)[3], 1.0);
    let close = run(MorphMode::Closing, 20.0);
    assert_eq!(read_rgba(&close, 64, 540)[3], 1.0);
    assert_eq!(read_rgba(&close, 100, 540)[3], 0.0);
    let pure_disk = || {
        rgba32_frame(w, h, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 540.0;
            let v = if dx * dx + dy * dy <= 30.0 * 30.0 {
                1.0
            } else {
                0.0
            };
            [v, v, v, 1.0]
        })
    };
    let shrunk = render_qualifier_key(
        drawing(&on),
        (w, h),
        pure_disk(),
        Qualifier {
            mode: QualifierMode::Rgb,
            red_low: 62.5,
            morph_mode: MorphMode::Shrink,
            morph_radius: 50.0,
            ..Qualifier::default()
        },
    );
    assert_eq!(read_rgba(&shrunk, 81, 540)[3], 1.0);
    assert_eq!(read_rgba(&shrunk, 82, 540)[3], 0.0);
    assert_eq!(read_rgba(&shrunk, 76, 552)[3], 1.0);
    assert_eq!(read_rgba(&shrunk, 77, 553)[3], 0.0);
    let grown = render_qualifier_key(
        drawing(&on),
        (w, h),
        pure_disk(),
        Qualifier {
            mode: QualifierMode::Rgb,
            red_low: 62.5,
            morph_mode: MorphMode::Grow,
            morph_radius: 20.0,
            ..Qualifier::default()
        },
    );
    assert_eq!(read_rgba(&grown, 96, 540)[3], 1.0);
    assert_eq!(read_rgba(&grown, 97, 540)[3], 0.0);
}

fn run_grade_strip(
    on: &Offscreen,
    pixels: &[[f32; 4]],
    grade: vidcut_project::model::Grade,
) -> Vec<[f32; 4]> {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::TimelineSpace;

    let w = pixels.len() as u32;
    let h = 2;
    let pic = Arc::new(crate::screen::Picture::new(
        rgba32_frame(w, h, |x, _| pixels[x as usize]),
        0,
        None,
        None,
    ));
    let placed = [vec![placed_with_grade(Some(grade))]];
    let mut screen = super::super::Screen::for_export();
    screen.draw(
        drawing(on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        w,
        h,
    );
    let out = screen
        .encoded(
            drawing(on),
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded");
    let data = out.data(0);
    (0..w as usize)
        .map(|x| {
            std::array::from_fn(|c| {
                let off = x * 16 + c * 4;
                f32::from_le_bytes(data[off..off + 4].try_into().unwrap())
            })
        })
        .collect()
}

#[test]
fn bin_curve_histogram_bins_rgb_luma_hue_and_sat() {
    let mut bytes = Vec::with_capacity(4 * 16);
    for px in [
        [0.0f32, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.5, 0.5, 0.5, 1.0],
        [0.0, 0.0, 0.0, 1.0],
    ] {
        for v in px {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    let bins = super::super::shots::bin_curve_histogram(&bytes, (4, 1, 64), [1, 0, 3, 1]);
    assert_eq!(bins.rgb_y[0][127], 1.0);
    assert_eq!(bins.rgb_y[0][64], 1.0);
    assert_eq!(bins.rgb_y[0][0], 0.0);
    assert_eq!(bins.hue[0], 1.0);
    assert_eq!(bins.sat[0], 1.0);
    assert_eq!(bins.sat[127], 1.0);
}

#[test]
#[ignore]
fn gpu_soft_clip_hdr_passthrough_hermite_and_channel_independence() {
    use vidcut_project::model::{Grade, GradeTool, SoftClip};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let xs = [-0.5f32, 0.0, 0.075, 0.5, 0.925, 1.0, 1.25, 1.5];
    let strip: Vec<[f32; 4]> = xs.iter().map(|&x| [x, x, x, 1.0]).collect();

    let mut g_pass = Grade::usual([8.0, 2.0]);
    if let GradeTool::Corrector(c) = &mut g_pass.nodes[0].tool {
        c.contrast = 1.0;
    }
    let pass = run_grade_strip(&on, &strip, g_pass);
    for (i, &x) in xs.iter().enumerate() {
        assert!((pass[i][0] - x).abs() < 1e-4, "pass[{i}]={}", pass[i][0]);
    }

    let mut g_ind = Grade::usual([8.0, 2.0]);
    if let GradeTool::Corrector(c) = &mut g_ind.nodes[0].tool {
        c.soft_clip = SoftClip {
            low: [0.5, 0.5, 0.5],
            low_soft: [1.0, 0.0, 0.0],
            high: [0.5, 0.5, 0.5],
            high_soft: [1.0, 0.0, 0.0],
        };
    }
    let ind = run_grade_strip(&on, &strip, g_ind);
    let want_r = [0.0f32, 0.0625, 0.105625, 0.5, 0.894375, 0.9375, 1.0, 1.0];
    for i in 0..xs.len() {
        assert!((ind[i][0] - want_r[i]).abs() < 1e-4, "r[{i}]={}", ind[i][0]);
        assert!((ind[i][1] - xs[i]).abs() < 1e-4, "g[{i}]={}", ind[i][1]);
        assert!((ind[i][2] - xs[i]).abs() < 1e-4, "b[{i}]={}", ind[i][2]);
    }

    let mut g_clamp = Grade::usual([8.0, 2.0]);
    if let GradeTool::Corrector(c) = &mut g_clamp.nodes[0].tool {
        c.soft_clip = SoftClip {
            low: [0.8; 3],
            low_soft: [2.0; 3],
            high: [0.2; 3],
            high_soft: [2.0; 3],
        };
    }
    let clamped = run_grade_strip(&on, &strip, g_clamp);
    assert!((clamped[0][0] - 0.15).abs() < 1e-4);
    assert!((clamped[2][0] - 0.21875).abs() < 1e-4);
    assert!((clamped[3][0] - 0.5).abs() < 1e-4);
    assert!((clamped[4][0] - 0.78125).abs() < 1e-4);
    assert!((clamped[7][0] - 0.85).abs() < 1e-4);
}

#[test]
#[ignore]
fn gpu_editable_splines_and_post_primaries_soft_clip() {
    use vidcut_project::model::{Grade, GradeTool, SoftClip};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let strip = [[0.5f32, 0.5, 0.5, 1.0], [0.5, 0.5, 0.5, 1.0]];

    let mut g_spline = Grade::usual([2.0, 2.0]);
    if let GradeTool::Corrector(c) = &mut g_spline.nodes[0].tool {
        let h = vec![[[0.0, 0.0], [0.2, 0.8]], [[-0.2, -0.2], [0.0, 0.0]]];
        c.curve_handles = [h.clone(), h.clone(), h.clone(), h];
    }
    let spl = run_grade_strip(&on, &strip, g_spline);
    assert!(
        spl[0][0] > 0.65,
        "custom handle raised midtone: {}",
        spl[0][0]
    );

    let mut g_order = Grade::usual([2.0, 2.0]);
    if let GradeTool::Corrector(c) = &mut g_order.nodes[0].tool {
        c.gain = [2.0, 2.0, 2.0, 2.0];
        c.soft_clip = SoftClip {
            low: [0.5; 3],
            low_soft: [0.0; 3],
            high: [0.5; 3],
            high_soft: [1.0; 3],
        };
    }
    let ord = run_grade_strip(&on, &strip, g_order);
    assert!((ord[0][0] - 0.9375).abs() < 1e-3, "got {}", ord[0][0]);
}

#[test]
#[ignore]
fn gpu_curve_histogram_taps_node_input_and_output() {
    use vidcut_project::model::{Grade, GradeLink, GradeNode, GradeTool, TimelineSpace};

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let mut g = Grade::usual([64.0, 36.0]);
    if let GradeTool::Corrector(c) = &mut g.nodes[0].tool {
        c.gain = [2.5, 2.5, 2.5, 2.5];
    }
    let mut n2 = GradeNode::corrector(Some(GradeLink::picture(1)), [1.0, 0.0], [64.0, 36.0]);
    if let GradeTool::Corrector(c) = &mut n2.tool {
        c.gain = [1.6, 1.6, 1.6, 1.6];
    }
    g.nodes.push(n2);
    g.output = Some(GradeLink::picture(2));
    let pic = Arc::new(crate::screen::Picture::new(
        rgba32_frame(64, 36, |_, _| [0.2, 0.2, 0.2, 1.0]),
        0,
        None,
        None,
    ));
    let placed = [vec![placed_with_grade(Some(g))]];
    let mut screen = super::super::Screen::new();
    screen.set_curve_hist(Some(vidcut_project::scopes::CurveHistWanted {
        of: vidcut_project::scopes::ShotsOf::Clip(placed[0][0].clip.unwrap()),
        node: 2,
        output: false,
    }));
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        64,
        36,
    );
    let hist_in = screen.curve_histogram().expect("input histogram");
    let peak_in = hist_in.rgb_y[0]
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    assert!((60..=68).contains(&peak_in), "peak_in={peak_in}");

    screen.set_curve_hist(Some(vidcut_project::scopes::CurveHistWanted {
        of: vidcut_project::scopes::ShotsOf::Clip(placed[0][0].clip.unwrap()),
        node: 2,
        output: true,
    }));
    screen.draw(
        drawing(&on),
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        64,
        36,
    );
    let hist_out = screen.curve_histogram().expect("output histogram");
    let peak_out = hist_out.rgb_y[0]
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    assert!((98..=106).contains(&peak_out), "peak_out={peak_out}");
}

#[test]
#[ignore]
fn gpu_color_node_effect_runs_before_primaries_and_blends_once_with_key() {
    use vidcut_project::model::{
        ColorSpaceTransform, Effect, EffectKind, EffectType, Grade, GradeTool, KeyOutput,
        TransformGamma,
    };

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let strip = [[0.5f32, 0.5, 0.5, 1.0], [0.5, 0.5, 0.5, 1.0]];
    let mut g = Grade::usual([2.0, 2.0]);
    g.nodes[0].effect = Some(Effect {
        kind: EffectKind::ColorSpaceTransform(ColorSpaceTransform {
            input_gamma: Some(TransformGamma::Gamma24),
            output_gamma: Some(TransformGamma::Linear),
            ..ColorSpaceTransform::default()
        }),
        ..EffectType::ColorSpaceTransform.made()
    });
    if let GradeTool::Corrector(c) = &mut g.nodes[0].tool {
        c.gain = [2.0, 2.0, 2.0, 2.0];
    }
    g.nodes[0].key = KeyOutput {
        gain: 0.5,
        ..KeyOutput::default()
    };
    let out = run_grade_strip(&on, &strip, g);
    assert!((out[0][0] - 0.439_465).abs() < 1e-3, "got {:?}", out[0]);
}

#[test]
#[ignore]
fn gpu_color_node_effect_bypass_and_thumbnail_tap() {
    use vidcut_project::model::{
        ColorSpaceTransform, Effect, EffectKind, EffectType, GaussianBlur, Grade, GradeTool,
        TimelineSpace, TransformGamma,
    };

    let _guard = offscreen_test_lock();
    let on = offscreen().expect("offscreen GPU");
    let strip = [[0.5f32, 0.5, 0.5, 1.0], [0.5, 0.5, 0.5, 1.0]];
    let mut bypassed = Grade::usual([2.0, 2.0]);
    let mut cst = Effect {
        kind: EffectKind::ColorSpaceTransform(ColorSpaceTransform {
            input_gamma: Some(TransformGamma::Gamma24),
            output_gamma: Some(TransformGamma::Linear),
            ..ColorSpaceTransform::default()
        }),
        ..EffectType::ColorSpaceTransform.made()
    };
    cst.on = false;
    bypassed.nodes[0].effect = Some(cst);
    if let GradeTool::Corrector(c) = &mut bypassed.nodes[0].tool {
        c.gain = [2.0, 2.0, 2.0, 2.0];
    }
    let out = run_grade_strip(&on, &strip, bypassed);
    assert!((out[0][0] - 1.0).abs() < 1e-3, "got {:?}", out[0]);

    let (w, h) = (64, 36);
    let mut g = Grade::usual([f64::from(w), f64::from(h)]);
    g.nodes[0].effect = Some(Effect {
        kind: EffectKind::GaussianBlur(GaussianBlur {
            strength: Some(0.8),
            ..GaussianBlur::default()
        }),
        ..EffectType::GaussianBlur.made()
    });
    let graded = vidcut_project::grade::Graded::tapped(&g).unwrap();
    let own = super::super::blur::Texture::new(drawing(&on), (w, h));
    let src = rgba32_frame(w, h, |x, _| {
        let v = if x < w / 2 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let mut enc = on.card.device.create_command_encoder(&Default::default());
    let row = vec![0u8; (w * 16) as usize];
    let mut bytes = Vec::with_capacity((w * h * 16) as usize);
    for y in 0..h {
        let start = y as usize * src.stride(0);
        bytes.extend_from_slice(&src.data(0)[start..start + row.len()]);
    }
    on.card.queue.write_texture(
        own.texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 16),
            rows_per_image: Some(h),
        },
        own.texture.size(),
    );
    let scratch = [
        super::super::blur::Texture::new(drawing(&on), (w, h)),
        super::super::blur::Texture::new(drawing(&on), (w, h)),
    ];
    let mut worked = super::super::blur::Worked::default();
    worked.set_frame([1.0, 1.0], [f64::from(w), f64::from(h)]);
    let atlas = super::super::Wide::new(drawing(&on), (w, h), TimelineSpace::Sdr);
    let back = vidcut_project::place::frame_back((f64::from(w), f64::from(h)));
    let on_frame = vidcut_project::place::OnFrame::plain((f64::from(w), f64::from(h)), 0);
    super::super::blur::tapped_into(
        drawing(&on),
        &own,
        (&scratch, &mut worked, &[]),
        (
            &graded,
            &back,
            back,
            [f64::from(w), f64::from(h)],
            &on_frame,
        ),
        Some((&atlas.texture, &[(0, 0)])),
        None,
        &mut enc,
    );
    drawing(&on).submit([enc.finish()]);
    let seam = read_atlas_pixel(drawing(&on), &atlas.texture, w / 2 - 2, h / 2);
    assert!(seam[0] > 0.15 && seam[0] < 0.85, "seam={seam:?}");
}

#[test]
#[ignore]
fn timeline_grade_cst_use_timeline_resolves_pq_timeline_space() {
    use vidcut_project::model::{
        ColorSpaceTransform, Effect, EffectKind, EffectType, Grade, TimelineSpace, TransformGamma,
        TransformSpace,
    };

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (32, 32);
    let pic = Arc::new(crate::screen::Picture::new(
        rgba32_frame(w, h, |_, _| [0.5, 0.5, 0.5, 1.0]),
        0,
        None,
        None,
    ));
    let placed = [vec![placed_with_grade(None)]];
    let make = |out_space, out_gamma| {
        let mut g = Grade::usual([f64::from(w), f64::from(h)]);
        g.nodes[0].effect = Some(Effect {
            kind: EffectKind::ColorSpaceTransform(ColorSpaceTransform {
                input_color_space: Some(TransformSpace::Rec709),
                input_gamma: Some(TransformGamma::Rec709),
                output_color_space: Some(out_space),
                output_gamma: Some(out_gamma),
                ..ColorSpaceTransform::default()
            }),
            ..EffectType::ColorSpaceTransform.made()
        });
        g
    };
    let run = |g: &Grade| -> u8 {
        let mut screen = super::super::Screen::new();
        screen.set_timeline_grade(Some(g));
        screen.draw(
            drawing(&on),
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Pq),
            w,
            h,
        );
        let img = screen.read(drawing(&on)).expect("viewer read");
        img.rgba[((h / 2 * img.width + w / 2) * 4) as usize]
    };
    let use_tl = run(&make(
        TransformSpace::UseTimeline,
        TransformGamma::UseTimeline,
    ));
    let explicit = run(&make(
        TransformSpace::Rec2100,
        TransformGamma::Rec2100St2084,
    ));
    let identity = run(&make(TransformSpace::Rec709, TransformGamma::Rec709));
    assert!(
        use_tl.abs_diff(explicit) <= 1,
        "use_tl={use_tl} explicit={explicit}"
    );
    assert!(
        use_tl.abs_diff(identity) > 10,
        "use_tl={use_tl} should differ from identity={identity}"
    );
}

#[test]
#[ignore]
fn float_pipeline_preserves_f32_precision_through_grade_and_blur() {
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{
        Effect, EffectKind, EffectType, GaussianBlur, Grade, TimelineSpace,
    };

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (32, 32);
    let want = [2.5f32, -0.25f32, 0.500_01f32, 1.0f32];
    let pic = Arc::new(crate::screen::Picture::new(
        rgba32_frame(w, h, |_, _| want),
        0,
        None,
        None,
    ));
    let mut g = Grade::usual([f64::from(w), f64::from(h)]);
    g.nodes[0].effect = Some(Effect {
        kind: EffectKind::GaussianBlur(GaussianBlur {
            strength: Some(0.4),
            ..GaussianBlur::default()
        }),
        ..EffectType::GaussianBlur.made()
    });
    let placed = [vec![placed_with_grade(Some(g))]];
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
    let got = read_rgba(&out, w as usize / 2, h as usize / 2);
    for (ch, (g, e)) in got.into_iter().zip(want).enumerate() {
        assert!((g - e).abs() < 1e-6, "ch={ch} got={g} want={e}");
    }
}

#[test]
#[ignore]
fn float_pipeline_preserves_f32_precision_through_composite_blend() {
    use crate::screen::Over;
    use vidcut_media::ffmpeg::format::Pixel;
    use vidcut_project::model::{CompositeMode, TimelineSpace};

    let _guard = offscreen_test_lock();
    let Ok(on) = offscreen() else {
        return;
    };
    let (w, h) = (32, 32);
    let bg = crate::screen::Picture::new(
        rgba32_frame(w, h, |_, _| [1.25f32, -0.125f32, 0.250_01f32, 1.0f32]),
        0,
        None,
        None,
    );
    let fg = Arc::new(crate::screen::Picture::new(
        rgba32_frame(w, h, |_, _| [1.25f32, -0.125f32, 0.25f32, 1.0f32]),
        0,
        None,
        None,
    ));
    let base = Arc::new(bg.with_over(vec![Over {
        picture: fg,
        weight: vidcut_plan::render::WHOLE,
    }]));
    let mut top = placed_with_grade(None);
    top.picture.composite_mode = Some(CompositeMode::Add);
    let placed = [vec![placed_with_grade(None)], vec![top]];
    let mut screen = super::super::Screen::for_export();
    screen.draw(
        drawing(&on),
        Some(&base),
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
    let got = read_rgba(&out, w as usize / 2, h as usize / 2);
    let want = [2.5f32, -0.25f32, 0.500_01f32, 1.0f32];
    for (ch, (g, e)) in got.into_iter().zip(want).enumerate() {
        assert!((g - e).abs() < 1e-6, "ch={ch} got={g} want={e}");
    }
}
