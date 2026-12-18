use vidcut_project::model::Tool;

#[test]
fn comp_set_toggles_softness_on_fill_on_shading_element() {
    use serde_json::json;
    let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
    let clip = f.append("m1", 0, 24);
    let added = f.ok(json!({
        "method": "comp.add",
        "params": {"clip": clip, "tool": "text_plus"}
    }));
    let name = added.result["node"].as_str().unwrap().to_string();
    f.ok(json!({
        "method": "comp.set",
        "params": {"clip": clip, "node": name, "element": 1, "softness_on_fill": true}
    }));
    let node = |f: &crate::test_support::Fixture| {
        let p = f.editor.project();
        let comp = p
            .clip(&p.open_sheet(), clip)
            .unwrap()
            .clip
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
            panic!("not text+");
        };
        (**t).clone()
    };
    assert!(node(&f).element(1).softness_on_fill);
    assert_eq!(node(&f).shading.len(), 1);
    f.ok(json!({
        "method": "comp.set",
        "params": {"clip": clip, "node": name, "element": 1, "softness_on_fill": false}
    }));
    assert!(!node(&f).element(1).softness_on_fill);
    assert!(node(&f).shading.is_empty());
}

#[test]
fn comp_cst_node_supports_pre_divide_post_multiply_and_auto_ootf() {
    use serde_json::json;
    use vidcut_project::model::EffectKind;

    let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
    let clip = f.append("m1", 0, 24);
    let added = f.ok(json!({
        "method": "comp.add",
        "params": {"clip": clip, "tool": "color_space_transform"}
    }));
    let name = added.result["node"].as_str().unwrap().to_string();
    let read = |f: &crate::test_support::Fixture| {
        let comp = f
            .editor
            .project()
            .clip(&f.sheet(), clip)
            .unwrap()
            .clip
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let n = comp.node(&name).unwrap();
        let Tool::Effect(EffectKind::ColorSpaceTransform(t)) = &n.tool else {
            panic!("not cst node");
        };
        (n.pre_divide_post_multiply, t.forward(), t.inverse())
    };
    assert_eq!(read(&f), (true, false, false));
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": name,
            "input_gamma": "sony_s_log3",
            "output_gamma": "dci",
            "pre_divide_post_multiply": false
        }
    }));
    assert_eq!(read(&f), (false, true, false));
    f.ok(json!({
        "method": "comp.reset",
        "params": {"clip": clip, "node": name}
    }));
    assert_eq!(read(&f), (true, false, false));
}

#[test]
fn comp_bitmap_mask_supports_reverse_range_keys_and_map_inputs() {
    use serde_json::json;
    use vidcut_project::effect_keys::Keyed;
    use vidcut_project::model::{EffectValue, MaskChannel};

    let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
    let clip = f.append("m1", 0, 24);
    let bg = f
        .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "background"}}))
        .result["node"]
        .as_str()
        .unwrap()
        .to_string();
    let bm = f
        .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "bitmap"}}))
        .result["node"]
        .as_str()
        .unwrap()
        .to_string();
    let fn_node = f
        .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "fast_noise"}}))
        .result["node"]
        .as_str()
        .unwrap()
        .to_string();
    f.ok(json!({"method": "comp.connect", "params": {"clip": clip, "node": bm, "input": "input", "from": bg}}));
    f.ok(json!({"method": "comp.connect", "params": {"clip": clip, "node": fn_node, "input": "detail_map", "from": bm}}));
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": bm,
            "mask_channel": "luminance",
            "mask_range": [0.8, 0.2],
            "mask_clip": [true, false],
            "invert": true,
            "level": 0.5
        }
    }));
    f.ok(json!({"method": "comp.key", "params": {"clip": clip, "node": bm, "value": "low", "frame": 0}}));
    f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": bm, "mask_range": [0.4, 0.2], "frame": 10}}));
    let comp = f
        .editor
        .project()
        .clip(&f.sheet(), clip)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    let node = comp.node(&bm).unwrap();
    let Tool::Bitmap(b) = &node.tool else {
        panic!("not bitmap");
    };
    assert_eq!(b.channel(), MaskChannel::Luminance);
    assert_eq!(b.range(), [0.8, 0.2]);
    assert_eq!(b.clip(), [true, false]);
    assert!(b.invert);
    assert_eq!(b.level(), 0.5);
    assert_eq!(node.keys_of(EffectValue::Low).len(), 2);
    let mid = node.sampled(5.0);
    let Tool::Bitmap(mid_b) = &mid.tool else {
        panic!("not bitmap");
    };
    assert!((mid_b.range()[0] - 0.6).abs() < 1e-9);
}

#[test]
fn comp_background_gradient_stop_keyframes_pad_mismatched_counts() {
    use serde_json::json;
    use vidcut_project::effect_keys::Keyed;

    let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
    let clip = f.append("m1", 0, 24);
    let bg = f
        .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "background"}}))
        .result["node"]
        .as_str()
        .unwrap()
        .to_string();
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": bg,
            "fill": "gradient",
            "stops": [
                {"position": 0.0, "color": [0.0, 0.0, 0.0, 1.0]},
                {"position": 1.0, "color": [1.0, 1.0, 1.0, 1.0]}
            ]
        }
    }));
    f.ok(json!({"method": "comp.key", "params": {"clip": clip, "node": bg, "value": "gradient", "frame": 0}}));
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": bg,
            "frame": 10,
            "stops": [
                {"position": 0.0, "color": [0.0, 0.0, 0.0, 1.0]},
                {"position": 0.5, "color": [1.0, 0.0, 0.0, 1.0]},
                {"position": 1.0, "color": [1.0, 1.0, 1.0, 1.0]}
            ]
        }
    }));
    let comp = f
        .editor
        .project()
        .clip(&f.sheet(), clip)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    let mid = comp.node(&bg).unwrap().sampled(5.0);
    let Tool::Background(b) = &mid.tool else {
        panic!("not bg");
    };
    assert_eq!(b.stops.len(), 3);
    assert!((b.stops[1].position - 0.75).abs() < 1e-9);
    assert_eq!(b.stops[1].color, [1.0, 0.5, 0.5, 1.0]);
}

#[test]
fn comp_generator_image_tab_sets_and_validates_fields() {
    use serde_json::json;
    use vidcut_project::model::{ImageColorSpace, ImageDepth, ProcessMode};

    let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
    let clip = f.append("m1", 0, 24);
    let bg = f
        .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "background"}}))
        .result["node"]
        .as_str()
        .unwrap()
        .to_string();
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": bg,
            "image": {
                "auto_resolution": false,
                "width": 320,
                "height": 240,
                "pixel_aspect": [2.0, 1.0],
                "process_mode": "ntsc_fields",
                "depth": "float16",
                "global_in": 5,
                "global_out": 10,
                "color_space": "srgb",
                "remove_curve": true
            }
        }
    }));
    let comp = f
        .editor
        .project()
        .clip(&f.sheet(), clip)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    let Tool::Background(b) = &comp.node(&bg).unwrap().tool else {
        panic!("not bg");
    };
    assert_eq!(b.image.custom_size((1920.0, 1080.0)), Some((320, 240)));
    assert_eq!(b.image.aspect(), [2.0, 1.0]);
    assert_eq!(b.image.process(), ProcessMode::NtscFields);
    assert_eq!(b.image.depth(), ImageDepth::Float16);
    assert_eq!(b.image.space(), ImageColorSpace::Srgb);
    assert!(b.image.remove_curve);
    assert!(
        !b.image.active_at(4)
            && b.image.active_at(5)
            && b.image.active_at(10)
            && !b.image.active_at(11)
    );
    assert!(
        f.err(json!({"method": "comp.set", "params": {"clip": clip, "node": bg, "image": {"global_in": 12}}}))
            .message
            .contains("global_in")
    );
    f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": bg, "image": {"global_in": null}}}));
    let comp = f
        .editor
        .project()
        .clip(&f.sheet(), clip)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    let Tool::Background(b) = &comp.node(&bg).unwrap().tool else {
        panic!("not bg");
    };
    assert_eq!(b.image.global_in, None);
}

#[test]
fn comp_gradient_reset_clears_stop_keys_and_stops_for_background_and_fast_noise() {
    use serde_json::json;

    let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
    let clip = f.append("m1", 0, 24);
    let bg = f
        .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "background"}}))
        .result["node"]
        .as_str()
        .unwrap()
        .to_string();
    let noise = f
        .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "fast_noise"}}))
        .result["node"]
        .as_str()
        .unwrap()
        .to_string();
    let custom = json!([
        {"position": 0.0, "color": [1.0, 0.0, 0.0, 1.0]},
        {"position": 1.0, "color": [0.0, 0.0, 1.0, 1.0]}
    ]);
    for (node, kind_key, kind_val) in [(&bg, "fill", "gradient"), (&noise, "coloring", "gradient")]
    {
        f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": node, kind_key: kind_val, "stops": custom}}));
        f.ok(json!({"method": "comp.key", "params": {"clip": clip, "node": node, "frame": 0, "value": "gradient"}}));
        f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": node, "frame": 10, "stops": [
            {"position": 0.0, "color": [0.0, 1.0, 0.0, 1.0]},
            {"position": 1.0, "color": [1.0, 1.0, 0.0, 1.0]}
        ]}}));
        f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": node, "frame": 10, "stops": []}}));
    }
    let comp = f
        .editor
        .project()
        .clip(&f.sheet(), clip)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    let Tool::Background(b) = &comp.node(&bg).unwrap().tool else {
        panic!("not bg");
    };
    assert!(b.stops.is_empty());
    assert!(b.stop_keys.is_empty());
    let Tool::FastNoise(n) = &comp.node(&noise).unwrap().tool else {
        panic!("not fast noise");
    };
    assert!(n.stops.is_empty());
    assert!(n.stop_keys.is_empty());
}

#[test]
fn comp_set_stores_validates_and_roundtrips_text_plus_tab_stops() {
    use serde_json::json;
    use vidcut_project::model::{TabAlignment, TabStop};

    let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
    let clip = f.append("m1", 0, 24);
    let added = f.ok(json!({
        "method": "comp.add",
        "params": {"clip": clip, "tool": "text_plus"}
    }));
    let name = added.result["node"].as_str().unwrap().to_string();
    let stops = vec![
        TabStop {
            position: -0.25,
            alignment: TabAlignment::Left,
        },
        TabStop {
            position: 0.25,
            alignment: TabAlignment::Right,
        },
    ];
    f.ok(json!({
        "method": "comp.set",
        "params": {"clip": clip, "node": name, "tabs": stops}
    }));
    let read_tabs = |p: &vidcut_project::model::Project| {
        let comp = p
            .clip(&p.open_sheet(), clip)
            .unwrap()
            .clip
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
            panic!("not text+");
        };
        t.tabs.clone()
    };
    assert_eq!(read_tabs(f.editor.project()), stops);
    let otio = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let imported = vidcut_interop::otio::import(&otio, None).unwrap();
    let imp_comp = imported.clips[0]
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    let Tool::TextPlus(imp_t) = &imp_comp.node(&name).unwrap().tool else {
        panic!("not text+");
    };
    assert_eq!(imp_t.tabs, stops);
    let too_many: Vec<TabStop> = (0..9).map(|_| TabStop::default()).collect();
    f.err(json!({
        "method": "comp.set",
        "params": {"clip": clip, "node": name, "tabs": too_many}
    }));
    f.ok(json!({
        "method": "comp.set",
        "params": {"clip": clip, "node": name, "tabs": []}
    }));
    assert!(read_tabs(f.editor.project()).is_empty());
}

#[test]
fn comp_set_stores_and_normalizes_clip_and_brush_image_sources() {
    use serde_json::json;
    use vidcut_project::model::{BrushImage, ClipExtend, ColorType, ImageSource};

    let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
    let clip = f.append("m1", 0, 24);
    let added = f.ok(json!({
        "method": "comp.add",
        "params": {"clip": clip, "tool": "text_plus"}
    }));
    let name = added.result["node"].as_str().unwrap().to_string();
    let read = |f: &crate::test_support::Fixture| {
        let comp = f
            .editor
            .project()
            .clip(&f.sheet(), clip)
            .unwrap()
            .clip
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
            panic!("not text+");
        };
        (**t).clone()
    };
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": name,
            "element": 1,
            "color_type": "image",
            "image_source": "clip",
            "image_file": "tex.png",
            "clip_offset": 5,
            "clip_extend": "loop"
        }
    }));
    let s = read(&f).element(1);
    assert_eq!(s.coloring(), ColorType::Image);
    assert_eq!(s.source(), ImageSource::Clip);
    assert!(!s.uses_tool_image());
    assert_eq!(s.file(), Some("tex.png"));
    assert_eq!(s.offset_frame(), 5);
    assert_eq!(s.extend(), ClipExtend::Loop);
    f.err(json!({
        "method": "comp.set",
        "params": {"clip": clip, "node": name, "element": 1, "clip_offset": 2_000_000}
    }));
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": name,
            "element": 1,
            "image_source": "brush",
            "brush": "checker",
            "image_file": "",
            "clip_offset": 0,
            "clip_extend": "hold"
        }
    }));
    let s = read(&f).element(1);
    assert_eq!(s.source(), ImageSource::Brush);
    assert_eq!(s.brush_image(), BrushImage::Checker);
    assert_eq!(s.file(), None);
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": name,
            "element": 1,
            "color_type": "solid",
            "image_source": "tool",
            "brush": "soft_circle"
        }
    }));
    assert!(read(&f).shading.is_empty());
}

#[test]
fn text_plus_clip_image_moves_by_itself_and_tags_timeline_colors() {
    use vidcut_plan::render::{VideoPiece, flatten_video_in_colors};
    use vidcut_project::model::{
        ColorType, Composition, ImageSource, Node, ShadingElement, TextPlus, TimelineSpace,
    };

    let mut e1 = ShadingElement::new(1);
    e1.color_type = Some(ColorType::Image);
    e1.image_source = Some(ImageSource::Clip);
    e1.image_file = Some("clip.mp4".into());
    let mut text = Node::new(
        "Text1",
        Tool::TextPlus(Box::new(TextPlus {
            text: "Hi".into(),
            shading: vec![e1],
            ..TextPlus::default()
        })),
        [1.0, 0.0],
    );
    let mut out = Node::new("MediaOut", Tool::MediaOut, [2.0, 0.0]);
    out.input = Some("Text1".into());
    let comp = Composition {
        nodes: vec![text.clone(), out.clone()],
        ..Composition::default()
    };
    assert!(comp.moves_by_itself());

    text.pass_through = true;
    assert!(
        !Composition {
            nodes: vec![text, out],
            ..Composition::default()
        }
        .moves_by_itself()
    );

    let mut f = crate::test_support::Fixture::new(&[(5.0, true)]);
    let id = f.append("m1", 0, 24);
    let mut p = f.editor.project().clone();
    let (ti, ci) = p.find_clip(&p.open_sheet(), id).unwrap();
    p.tracks_mut(&p.open_sheet()).clip_mut(ti, ci).picture = Some(
        vidcut_project::shared::Shared::new(vidcut_project::model::Picture {
            composition: Some(comp),
            ..vidcut_project::model::Picture::default()
        }),
    );
    let plan = flatten_video_in_colors(&p, &p.open_sheet(), 0, 10, TimelineSpace::Pq).unwrap();
    let placed = match &plan.video[0] {
        VideoPiece::Source { placed, .. } | VideoPiece::Generated { placed, .. } => placed,
        VideoPiece::Mix { over, .. } => match &over[0].piece {
            VideoPiece::Source { placed, .. } | VideoPiece::Generated { placed, .. } => placed,
            other => panic!("unexpected over piece: {other:?}"),
        },
        other => panic!("unexpected piece: {other:?}"),
    };
    let comp = placed[0].picture.composition.as_ref().unwrap();
    let Tool::TextPlus(t) = &comp.nodes[0].tool else {
        panic!("expected text_plus");
    };
    assert_eq!(t.shading[0].timeline_colors, TimelineSpace::Pq);
}

#[test]
fn comp_set_and_key_updates_text_modifiers() {
    use serde_json::json;

    let mut f = crate::test_support::Fixture::new(&[(5.0, false)]);
    let clip = f.append("m1", 0, 48);
    let added = f.ok(json!({
        "method": "comp.add",
        "params": { "clip": clip, "tool": "text_plus" }
    }));
    let name = added.result["node"].as_str().unwrap().to_string();

    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": name,
            "text": "HELLO",
            "modifiers": [
                { "kind": "time_code", "fps": 24.0 },
                { "kind": "text_scramble", "randomness": 0.5 },
                { "kind": "follower", "delay": 5.0 },
                { "kind": "character_level_styling" }
            ]
        }
    }));
    f.ok(json!({
        "method": "comp.key",
        "params": { "clip": clip, "node": name, "modifier": 2, "frame": 0, "value": "randomness" }
    }));
    f.ok(json!({
        "method": "comp.set",
        "params": { "clip": clip, "node": name, "modifier": 2, "frame": 10, "randomness": 0.0 }
    }));
    f.ok(json!({
        "method": "comp.key",
        "params": { "clip": clip, "node": name, "modifier": 3, "element": 1, "frame": 0, "value": "opacity" }
    }));
    f.ok(json!({
        "method": "comp.set",
        "params": { "clip": clip, "node": name, "modifier": 3, "element": 1, "frame": 10, "opacity": 0.25 }
    }));
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": name,
            "modifier": 4,
            "char_range": [0, 3],
            "size": 0.12,
            "underline": true,
            "color": [1.0, 0.0, 0.0]
        }
    }));
    f.ok(json!({
        "method": "comp.key",
        "params": { "clip": clip, "node": name, "modifier": 4, "frame": 0 }
    }));
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": name,
            "modifier": 4,
            "frame": 12,
            "char_range": [0, 2],
            "clear_char_styling": true
        }
    }));

    let comp = f
        .editor
        .project()
        .clip(&f.sheet(), clip)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    assert!(comp.moves_by_itself());
    let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
        panic!("expected text_plus");
    };
    assert_eq!(t.modifiers.len(), 4);
}

#[test]
fn text_modifiers_roundtrip_through_otio() {
    use serde_json::json;

    let mut f = crate::test_support::Fixture::new(&[(5.0, false)]);
    let clip = f.append("m1", 0, 48);
    let added = f.ok(json!({
        "method": "comp.add",
        "params": { "clip": clip, "tool": "text_plus" }
    }));
    let name = added.result["node"].as_str().unwrap().to_string();
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": name,
            "text": "HELLO",
            "modifiers": [
                { "kind": "comp_name" },
                { "kind": "text_timer", "mode": "count_down" },
                { "kind": "follower", "delay": 3.0 },
                { "kind": "character_level_styling" }
            ]
        }
    }));
    f.ok(json!({
        "method": "comp.set",
        "params": {
            "clip": clip,
            "node": name,
            "modifier": 4,
            "char_range": [1, 4],
            "size": 0.14,
            "strikeout": true
        }
    }));
    let comp = f
        .editor
        .project()
        .clip(&f.sheet(), clip)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
        panic!("expected text_plus");
    };
    let exported = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let imported = vidcut_interop::otio::import(&exported, None).unwrap();
    let imp_comp = imported.clips[0]
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    let Tool::TextPlus(imp_t) = &imp_comp.node(&name).unwrap().tool else {
        panic!("expected text_plus");
    };
    assert_eq!(imp_t.modifiers, t.modifiers);
}

#[test]
fn place_composed_keeps_brush_and_advances_clip_frame_without_tool_input() {
    use vidcut_plan::place::{Op, composed};
    use vidcut_project::model::{
        BrushImage, ColorType, Composition, ImageSource, Node, ShadingElement, TextPlus,
    };

    let mut e1 = ShadingElement::new(1);
    e1.color_type = Some(ColorType::Image);
    e1.image_source = Some(ImageSource::Brush);
    e1.brush = Some(BrushImage::Rings);
    let mut e2 = ShadingElement::new(2);
    e2.enabled = Some(true);
    e2.color_type = Some(ColorType::Image);
    e2.image_source = Some(ImageSource::Clip);
    e2.image_file = Some("clip.mp4".into());
    e2.clip_offset = Some(10);
    let mut e3 = ShadingElement::new(3);
    e3.enabled = Some(true);
    e3.color_type = Some(ColorType::Image);
    let text = Node::new(
        "Text1",
        Tool::TextPlus(Box::new(TextPlus {
            text: "Hi".into(),
            shading: vec![e1, e2, e3],
            ..TextPlus::default()
        })),
        [1.0, 0.0],
    );
    let mut out = Node::new("MediaOut", Tool::MediaOut, [2.0, 0.0]);
    out.input = Some("Text1".into());
    let comp = Composition {
        nodes: vec![text, out],
        ..Composition::default()
    };
    let prog = composed(&comp, (1920.0, 1080.0), (7, 7.0), &[]);
    let inkings: Vec<_> = prog
        .stages
        .iter()
        .filter_map(|s| match &s.op {
            Op::Text(ink) => Some((&s.from, &ink.elements[0], &ink.images)),
            _ => None,
        })
        .collect();
    assert_eq!(inkings.len(), 3);
    let by = |k: u8| inkings.iter().find(|(_, e, _)| e.element == k).unwrap();
    assert_eq!(by(1).1.coloring(), ColorType::Image);
    assert_eq!(by(1).1.source(), ImageSource::Brush);
    assert!(by(1).0.is_empty());
    assert_eq!(by(1).2.as_slice(), &[false]);
    assert_eq!(by(2).1.coloring(), ColorType::Image);
    assert_eq!(by(2).1.clip_offset, Some(17));
    assert!(by(2).0.is_empty());
    assert_eq!(by(3).1.coloring(), ColorType::Solid);
}
