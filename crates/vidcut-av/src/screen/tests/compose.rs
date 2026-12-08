use std::sync::Arc;

use super::{assert_rgba, exr_split, offscreen_test_lock, placed_with_grade, read_rgba};

fn render_comp_16(
    comp: vidcut_core::model::Composition,
    source: i64,
) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    use vidcut_core::model::{AlphaMode, Picture, TimelineSpace};

    let on = super::super::offscreen().expect("offscreen");
    let pic = Arc::new(
        crate::player::Picture::new(
            exr_split([0.8, 0.2, 0.1, 1.0], [0.2, 0.7, 0.9, 1.0]),
            0,
            None,
            None,
        )
        .with_alpha_mode(AlphaMode::Straight),
    );
    let placed = [vec![vidcut_core::render::Placed {
        clip: "c1".into(),
        picture: Picture {
            composition: Some(comp),
            ..Picture::default()
        },
        mapped: None,
        run: None,
        source,
        frame: source,
        start: 0,
        ready: true,
        ramp: None,
        crossing: false,
        moving: None,
        clock: Default::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    }]];
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        &on.gpu,
        Some(&pic),
        &[],
        (&placed, &[], TimelineSpace::Sdr),
        16,
        16,
    );
    screen
        .encoded(
            &on.gpu,
            Pixel::RGBAF32LE,
            (TimelineSpace::Sdr, TimelineSpace::Sdr),
            super::super::Sink::Memory,
        )
        .expect("encoded")
}

#[test]
#[ignore]
fn flatten_transform_merge_preserves_out_of_frame_pixels_on_gpu() {
    let _guard = offscreen_test_lock();
    if super::super::offscreen().is_err() {
        return;
    }
    let comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
            {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
            {
                "name": "Merge1",
                "tool": "merge",
                "place": [1.0, 0.0],
                "input": "Background1",
                "foreground": "MediaIn1",
                "center": [0.5 + 10.0 / 16.0, 0.5],
                "filter_method": "nearest_neighbor",
                "flatten_transform": true
            },
            {
                "name": "Merge2",
                "tool": "merge",
                "place": [2.0, 0.0],
                "input": "Background1",
                "foreground": "Merge1",
                "center": [0.5 - 10.0 / 16.0, 0.5],
                "filter_method": "nearest_neighbor"
            },
            {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
        ]
    }))
    .unwrap();
    let out = render_comp_16(comp, 0);
    assert_rgba(read_rgba(&out, 4, 8), [0.8, 0.2, 0.1, 1.0]);
    assert_rgba(read_rgba(&out, 12, 8), [0.2, 0.7, 0.9, 1.0]);
}

#[test]
#[ignore]
fn flatten_transform_tracker_preserves_out_of_frame_pixels_on_gpu() {
    let _guard = offscreen_test_lock();
    if super::super::offscreen().is_err() {
        return;
    }
    let comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
            {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
            {
                "name": "Tracker1",
                "tool": "tracker",
                "place": [1.0, 0.0],
                "input": "Background1",
                "foreground": "MediaIn1",
                "operation": "match_move",
                "merge": "fg_only",
                "filter_method": "nearest_neighbor",
                "flatten_transform": true,
                "patterns": [{
                    "name": "Pattern 1",
                    "enabled": true,
                    "path": {
                        "samples": [
                            {"frame": 0, "center": [0.5, 0.5], "size": [0.1, 0.1]},
                            {"frame": 1, "center": [0.5 + 10.0 / 16.0, 0.5], "size": [0.1, 0.1]}
                        ]
                    }
                }]
            },
            {
                "name": "Merge1",
                "tool": "merge",
                "place": [2.0, 0.0],
                "input": "Background1",
                "foreground": "Tracker1",
                "center": [0.5 - 10.0 / 16.0, 0.5],
                "filter_method": "nearest_neighbor"
            },
            {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge1"}
        ]
    }))
    .unwrap();
    let out = render_comp_16(comp, 1);
    assert_rgba(read_rgba(&out, 4, 8), [0.8, 0.2, 0.1, 1.0]);
    assert_rgba(read_rgba(&out, 12, 8), [0.2, 0.7, 0.9, 1.0]);
}

#[test]
#[ignore]
fn flatten_transform_still_breaks_concatenation_for_scale_round_trip_on_gpu() {
    let _guard = offscreen_test_lock();
    if super::super::offscreen().is_err() {
        return;
    }
    let build = |flatten: bool| {
        serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                {
                    "name": "Merge1",
                    "tool": "merge",
                    "place": [1.0, 0.0],
                    "input": "Background1",
                    "foreground": "MediaIn1",
                    "size": 0.25,
                    "flatten_transform": flatten
                },
                {
                    "name": "Merge2",
                    "tool": "merge",
                    "place": [2.0, 0.0],
                    "input": "Background1",
                    "foreground": "Merge1",
                    "size": 4.0
                },
                {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
            ]
        }))
        .unwrap()
    };
    let sharp = render_comp_16(build(false), 0);
    let soft = render_comp_16(build(true), 0);
    assert_rgba(read_rgba(&sharp, 8, 8), [0.2, 0.7, 0.9, 1.0]);
    assert!(read_rgba(&soft, 8, 8)[0] > 0.3);
}

fn split_rgba_frame(
    width: u32,
    height: u32,
    left: [f32; 4],
    right: [f32; 4],
) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    let mut f = crate::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, width, height);
    let stride = f.stride(0);
    let data = f.data_mut(0);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let px = if x < width as usize / 2 { left } else { right };
            let off = y * stride + x * 16;
            for (i, v) in px.iter().enumerate() {
                data[off + i * 4..off + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    f
}

fn render_text_plus_split(
    gpu: &super::super::Gpu,
    color_type: vidcut_core::model::ColorType,
    softness_on_fill: bool,
) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    use vidcut_core::model::{
        Appearance, Composition, ImageEdges, ImageSampling, MappingLevel, Node, Picture,
        ShadingElement, TextPlus, TimelineSpace, Tool,
    };

    let pic = Arc::new(crate::player::Picture::new(
        split_rgba_frame(128, 64, [1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]),
        0,
        None,
        None,
    ));
    let mut s = ShadingElement::new(1);
    s.appearance = Some(Appearance::BorderFill);
    s.color_type = Some(color_type);
    s.mapping_level = Some(MappingLevel::FullImage);
    s.image_sampling = Some(ImageSampling::None);
    s.image_edges = Some(ImageEdges::Duplicate);
    s.softness_x = Some(15.0);
    s.softness_y = Some(15.0);
    s.softness_on_fill = softness_on_fill;
    let mut text = Node::new(
        "Text1",
        Tool::TextPlus(Box::new(TextPlus {
            text: "HH".into(),
            size: Some(0.35),
            shading: vec![s],
            ..TextPlus::default()
        })),
        [1.0, 0.0],
    );
    text.color_images[0] = Some("MediaIn".into());
    let mut out_node = Node::new("MediaOut", Tool::MediaOut, [2.0, 0.0]);
    out_node.input = Some("Text1".into());
    let comp = Composition {
        nodes: vec![
            Node::new("MediaIn", Tool::MediaIn, [0.0, 0.0]),
            text,
            out_node,
        ],
        ..Composition::default()
    };
    let mut placed = placed_with_grade(None);
    placed.picture = Picture {
        composition: Some(comp),
        ..Default::default()
    };
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        gpu,
        Some(&pic),
        &[],
        (&[vec![placed]], &[], TimelineSpace::Sdr),
        128,
        64,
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
fn text_plus_image_fill_softness_on_fill_off_keeps_sharp_seam_with_identical_alpha() {
    use vidcut_core::model::ColorType;

    let _guard = offscreen_test_lock();
    let Ok(on) = super::super::offscreen() else {
        return;
    };
    let off_frame = render_text_plus_split(&on.gpu, ColorType::Image, false);
    let on_frame = render_text_plus_split(&on.gpu, ColorType::Image, true);
    let mut max_a_diff = 0.0_f32;
    let mut halo_checked = 0usize;
    for y in 0..64 {
        for x in 0..128 {
            let a = read_rgba(&off_frame, x, y);
            let b = read_rgba(&on_frame, x, y);
            max_a_diff = max_a_diff.max((a[3] - b[3]).abs());
            if a[3] > 0.05 && a[3] < 0.7 {
                halo_checked += 1;
                if x < 64 {
                    assert!(a[2] < 1e-5, "blue bleed in red halo at ({x},{y}): {a:?}");
                    assert!((a[0] - a[3]).abs() < 1e-4, "red halo ({x},{y}): {a:?}");
                } else {
                    assert!(a[0] < 1e-5, "red bleed in blue halo at ({x},{y}): {a:?}");
                    assert!((a[2] - a[3]).abs() < 1e-4, "blue halo ({x},{y}): {a:?}");
                }
            }
        }
    }
    assert!(max_a_diff < 1e-5, "alpha differed by {max_a_diff}");
    assert!(halo_checked > 0);
    let off_left = read_rgba(&off_frame, 63, 32);
    let off_right = read_rgba(&off_frame, 64, 32);
    let on_left = read_rgba(&on_frame, 63, 32);
    assert!(off_left[3] > 0.5 && off_left[2] < 1e-5 && (off_left[0] - off_left[3]).abs() < 1e-4);
    assert!(
        off_right[3] > 0.5 && off_right[0] < 1e-5 && (off_right[2] - off_right[3]).abs() < 1e-4
    );
    assert!(
        on_left[2] > 0.25 * on_left[3],
        "expected seam blur when on: {on_left:?}"
    );
}

#[test]
#[ignore]
fn text_plus_solid_and_gradient_are_invariant_to_softness_on_fill() {
    use vidcut_core::model::ColorType;

    let _guard = offscreen_test_lock();
    let Ok(on) = super::super::offscreen() else {
        return;
    };
    for kind in [ColorType::Solid, ColorType::Gradient] {
        let a = render_text_plus_split(&on.gpu, kind, false);
        let b = render_text_plus_split(&on.gpu, kind, true);
        let mut max_diff = 0.0_f32;
        for y in 0..64 {
            for x in 0..128 {
                let pa = read_rgba(&a, x, y);
                let pb = read_rgba(&b, x, y);
                for c in 0..4 {
                    max_diff = max_diff.max((pa[c] - pb[c]).abs());
                }
            }
        }
        assert!(max_diff < 1e-6, "{kind:?} differed by {max_diff}");
    }
}

fn render_comp_frame(
    gpu: &super::super::Gpu,
    frame: crate::ffmpeg::frame::Video,
    comp: vidcut_core::model::Composition,
    width: u32,
    height: u32,
) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    use vidcut_core::model::{AlphaMode, Picture, TimelineSpace};

    let pic = Arc::new(
        crate::player::Picture::new(frame, 0, None, None).with_alpha_mode(AlphaMode::Straight),
    );
    let mut placed = placed_with_grade(None);
    placed.picture = Picture {
        composition: Some(comp),
        ..Picture::default()
    };
    let mut screen = super::super::Screen::for_export();
    screen.keep_alpha(true);
    screen.premultiply(true);
    screen.draw(
        gpu,
        Some(&pic),
        &[],
        (&[vec![placed]], &[], TimelineSpace::Sdr),
        width,
        height,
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

fn x_ramp_frame(width: u32, height: u32) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    let mut f = crate::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, width, height);
    let stride = f.stride(0);
    let data = f.data_mut(0);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let px = [x as f32 / (width - 1) as f32, 1.0_f32, 0.0_f32, 1.0_f32];
            let off = y * stride + x * 16;
            for (i, v) in px.iter().enumerate() {
                data[off + i * 4..off + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    f
}

#[test]
#[ignore]
fn merge_two_and_three_edges_chains_match_composed_coordinates_on_gpu() {
    let _guard = offscreen_test_lock();
    let Ok(on) = super::super::offscreen() else {
        return;
    };
    let chain_comp = |edges: &[&str]| -> vidcut_core::model::Composition {
        let mut nodes = vec![
            serde_json::json!({"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]}),
            serde_json::json!({"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]}),
        ];
        let mut prev = "MediaIn1".to_string();
        for (i, &e) in edges.iter().enumerate() {
            let name = format!("Merge{}", i + 1);
            nodes.push(serde_json::json!({
                "name": name,
                "tool": "merge",
                "place": [(i + 1) as f64, 0.0],
                "input": "Background1",
                "foreground": prev,
                "center": [0.5 - 100.0 / 512.0, 0.5],
                "edges": e,
                "filter_method": "nearest_neighbor"
            }));
            prev = name;
        }
        nodes.push(serde_json::json!({"name": "MediaOut1", "tool": "media_out", "place": [5.0, 0.0], "input": prev}));
        serde_json::from_value(serde_json::json!({"nodes": nodes})).unwrap()
    };
    let check = |edges: &[&str], probes: &[(usize, Option<u32>)]| {
        let out = render_comp_frame(&on.gpu, x_ramp_frame(512, 256), chain_comp(edges), 512, 256);
        for &(x, want) in probes {
            let got = read_rgba(&out, x, 128);
            match want {
                None => assert_rgba(got, [0.0, 0.0, 0.0, 0.0]),
                Some(src) => assert_rgba(got, [src as f32 / 511.0, 1.0, 0.0, 1.0]),
            }
        }
    };
    check(
        &["canvas", "duplicate"],
        &[(100, Some(300)), (311, Some(511)), (312, None), (450, None)],
    );
    check(
        &["wrap", "duplicate"],
        &[
            (312, Some(0)),
            (411, Some(99)),
            (412, Some(99)),
            (500, Some(99)),
        ],
    );
    check(
        &["duplicate", "mirror"],
        &[(312, Some(511)), (450, Some(511))],
    );
    check(
        &["mirror", "wrap"],
        &[
            (312, Some(511)),
            (411, Some(412)),
            (412, Some(100)),
            (511, Some(199)),
        ],
    );
    check(
        &["canvas", "wrap", "duplicate"],
        &[
            (0, Some(300)),
            (211, Some(511)),
            (212, None),
            (311, None),
            (312, Some(100)),
            (411, Some(199)),
            (412, Some(199)),
            (511, Some(199)),
        ],
    );
}

fn stripe_impulse_frame(width: u32, height: u32, xs: [usize; 3]) -> crate::ffmpeg::frame::Video {
    use crate::ffmpeg::format::Pixel;
    let mut f = crate::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, width, height);
    let stride = f.stride(0);
    let data = f.data_mut(0);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let px = [
                if x == xs[0] { 1.0_f32 } else { 0.0 },
                if x == xs[1] { 1.0_f32 } else { 0.0 },
                if x == xs[2] { 1.0_f32 } else { 0.0 },
                1.0_f32,
            ];
            let off = y * stride + x * 16;
            for (i, v) in px.iter().enumerate() {
                data[off + i * 4..off + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    f
}

#[test]
#[ignore]
fn merge_sinc_size_0_05_evaluates_full_160px_kernel_across_all_edges_on_gpu() {
    let _guard = offscreen_test_lock();
    let Ok(on) = super::super::offscreen() else {
        return;
    };
    let cases: [(&str, [f32; 4]); 4] = [
        ("canvas", [0.0019958, -0.0069761, 0.0, 1.0]),
        ("wrap", [0.0020865, -0.0072933, 0.0020865, 1.0]),
        ("duplicate", [0.0020865, -0.0527605, 0.0, 1.0]),
        ("mirror", [0.0020865, -0.0149914, 0.0, 1.0]),
    ];
    for (edge, want) in cases {
        let comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                {
                    "name": "Merge1",
                    "tool": "merge",
                    "place": [1.0, 0.0],
                    "input": "Background1",
                    "foreground": "MediaIn1",
                    "size": 0.05,
                    "edges": edge,
                    "filter_method": "sinc",
                    "window_method": "hanning"
                },
                {"name": "MediaOut1", "tool": "media_out", "place": [2.0, 0.0], "input": "Merge1"}
            ]
        }))
        .unwrap();
        let src = stripe_impulse_frame(512, 256, [71, 0, 492]);
        let out = render_comp_frame(&on.gpu, src, comp, 512, 256);
        let got = read_rgba(&out, 244, 128);
        for c in 0..4 {
            assert!(
                (got[c] - want[c]).abs() < 2e-5,
                "{edge} ch {c}: got {} want {}",
                got[c],
                want[c]
            );
        }
    }
    let folded_comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
            {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
            {
                "name": "Merge1",
                "tool": "merge",
                "place": [1.0, 0.0],
                "input": "Background1",
                "foreground": "MediaIn1",
                "size": 0.05,
                "edges": "wrap",
                "filter_method": "sinc",
                "window_method": "hanning"
            },
            {
                "name": "Merge2",
                "tool": "merge",
                "place": [2.0, 0.0],
                "input": "Background1",
                "foreground": "Merge1",
                "center": [0.5 - 100.0 / 512.0, 0.5],
                "edges": "duplicate"
            },
            {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
        ]
    }))
    .unwrap();
    let out = render_comp_frame(
        &on.gpu,
        stripe_impulse_frame(512, 256, [71, 0, 492]),
        folded_comp,
        512,
        256,
    );
    let got = read_rgba(&out, 144, 128);
    let want = [0.0020865, -0.0072933, 0.0020865, 1.0];
    for c in 0..4 {
        assert!(
            (got[c] - want[c]).abs() < 2e-5,
            "folded ch {c}: got {} want {}",
            got[c],
            want[c]
        );
    }
}

#[test]
#[ignore]
fn merge_sinc_size_0_05_non_separable_2d_path_evaluates_full_160px_kernel_on_gpu() {
    let _guard = offscreen_test_lock();
    let Ok(on) = super::super::offscreen() else {
        return;
    };
    let comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
        "nodes": [
            {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
            {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
            {
                "name": "Merge1",
                "tool": "merge",
                "place": [1.0, 0.0],
                "input": "Background1",
                "foreground": "MediaIn1",
                "size": 0.05,
                "angle": 15.0,
                "edges": "wrap",
                "filter_method": "sinc",
                "window_method": "hanning"
            },
            {
                "name": "Merge2",
                "tool": "merge",
                "place": [2.0, 0.0],
                "input": "Background1",
                "foreground": "Merge1",
                "angle": -15.0,
                "edges": "wrap"
            },
            {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
        ]
    }))
    .unwrap();
    let out = render_comp_frame(
        &on.gpu,
        stripe_impulse_frame(128, 64, [79, 999, 116]),
        comp,
        128,
        64,
    );
    let got = read_rgba(&out, 62, 32);
    let want = [0.0020865, 0.0, 0.0020865, 1.0];
    for c in 0..4 {
        assert!(
            (got[c] - want[c]).abs() < 2e-5,
            "2d ch {c}: got {} want {}",
            got[c],
            want[c]
        );
    }
}

#[test]
#[ignore]
fn merge_separable_upscale_and_turned_kaiser_match_2d_reference_on_gpu() {
    let _guard = offscreen_test_lock();
    let Ok(on) = super::super::offscreen() else {
        return;
    };
    let pattern = || {
        let mut f =
            crate::ffmpeg::frame::Video::new(crate::ffmpeg::format::Pixel::GBRAPF32LE, 32, 32);
        crate::screen::held::tag(&mut f, vidcut_core::model::TimelineSpace::Sdr);
        for (plane, ch) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
            let stride = f.stride(plane);
            let data = f.data_mut(plane);
            for y in 0..32usize {
                let row = &mut data[y * stride..y * stride + 32 * 4];
                for x in 0..32usize {
                    let v = match ch {
                        0 => {
                            if x >= 16 {
                                1.0f32
                            } else {
                                0.0
                            }
                        }
                        1 => {
                            if y >= 16 {
                                1.0f32
                            } else {
                                0.0
                            }
                        }
                        2 => ((x + y) as f32) / 62.0,
                        _ => 1.0f32,
                    };
                    row[x * 4..(x + 1) * 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        f
    };
    let run_merge = |angle: f64, filter: &str, window: &str| {
        let comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                {
                    "name": "Merge1",
                    "tool": "merge",
                    "place": [1.0, 0.0],
                    "input": "Background1",
                    "foreground": "MediaIn1",
                    "size": 2.0,
                    "angle": angle,
                    "edges": "duplicate",
                    "filter_method": filter,
                    "window_method": window
                },
                {"name": "MediaOut1", "tool": "media_out", "place": [2.0, 0.0], "input": "Merge1"}
            ]
        }))
        .unwrap();
        render_comp_frame(&on.gpu, pattern(), comp, 32, 32)
    };
    let sinc = run_merge(0.0, "sinc", "hanning");
    let lanczos = run_merge(0.0, "lanczos", "hanning");
    let kaiser = run_merge(15.0, "sinc", "kaiser");
    let check = |name: &str, got: [f32; 4], want: [f32; 4]| {
        for c in 0..4 {
            assert!(
                (got[c] - want[c]).abs() < 2e-5,
                "{name} ch {c}: got {} want {}",
                got[c],
                want[c]
            );
        }
    };
    check(
        "sinc_edge",
        read_rgba(&sinc, 16, 16),
        [0.784_773_6, 0.784_773_6, 0.508_064_5, 1.0],
    );
    check(
        "sinc_ring",
        read_rgba(&sinc, 18, 16),
        [1.059_147_8, 0.784_773_6, 0.524_193_5, 1.0],
    );
    check(
        "lanczos_edge",
        read_rgba(&lanczos, 16, 16),
        [0.789_608_4, 0.789_608_4, 0.508_703_2, 1.0],
    );
    check(
        "kaiser_rot15",
        read_rgba(&kaiser, 16, 16),
        [0.702_172_1, 0.821_641_1, 0.507_747_5, 1.0],
    );
}
