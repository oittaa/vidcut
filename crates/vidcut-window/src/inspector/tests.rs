#[cfg(test)]
mod suite {
    use serde_json::json;
    use vidcut_project::model::EffectType;
    use vidcut_project::model::EffectValue;

    use vidcut_project::model::Picture;

    use super::super::fields::{Field, Shape, effect_change, effect_put, effect_usual};

    #[test]
    fn effect_put_clamps_glow_spread_to_slider_range() {
        let glow = EffectType::Glow.made();
        let after = effect_put(&glow, (EffectValue::Spread, 0), 5.0);
        let mut expected = vidcut_commands::EffectChange::default();
        expected.values.spread = Some(3.0);
        assert_eq!(effect_change(&after, EffectValue::Spread), expected);
    }

    #[test]
    fn effect_param_packs_channel_array_after_single_channel_edit() {
        let blur = EffectType::GaussianBlur.made();
        let after = effect_put(&blur, (EffectValue::HorizontalGreen, 0), 1.5);
        let mut expected = vidcut_commands::EffectChange::default();
        expected.values.horizontal_channels = Some(vec![1.0, 1.5, 1.0, 1.0]);
        assert_eq!(
            effect_change(&after, EffectValue::HorizontalGreen),
            expected
        );
    }

    #[test]
    fn effect_put_updates_one_axis_of_pair_without_losing_other() {
        let vignette = EffectType::Vignette.made();
        let after = effect_put(&vignette, (EffectValue::Center, 1), 0.25);
        let mut expected = vidcut_commands::EffectChange::default();
        expected.values.center = Some(vec![0.5, 0.25]);
        assert_eq!(effect_change(&after, EffectValue::Center), expected);
    }

    #[test]
    fn effect_usual_distinguishes_shared_values_across_effects() {
        let glow = EffectType::Glow.made();
        let grain = EffectType::FilmGrain.made();
        assert_eq!(effect_usual(&glow, EffectValue::Opacity, 0), 1.0);
        assert_eq!(effect_usual(&grain, EffectValue::Opacity, 0), 0.5);
        assert_eq!(effect_usual(&glow, EffectValue::Saturation, 0), 1.0);
        assert_eq!(effect_usual(&grain, EffectValue::Saturation, 0), 0.0);
    }

    #[test]
    fn transform_tool_fields_update_zoom_link_position_rotation_pitch_yaw() {
        let shape = Shape {
            frame: [1920.0, 1080.0],
            mapped: [1920.0, 1080.0],
            crop: [1920.0, 1080.0],
        };
        let p = Field::Zoom.put_at(&Picture::default(), &shape, 1.5, Some(0));
        assert_eq!(p.zoom, Some([1.5, 1.5]));
        let p = Field::LinkedZoomY.put_at(&p, &shape, 2.0, Some(0));
        assert_eq!(p.zoom, Some([2.0, 2.0]));
        let p = Picture {
            zoom_link: Some(false),
            ..p
        };
        let p = Field::ZoomX.put_at(&p, &shape, 1.25, Some(0));
        let p = Field::ZoomY.put_at(&p, &shape, 0.75, Some(0));
        assert_eq!(p.zoom, Some([1.25, 0.75]));
        let p = Field::X.put_at(&p, &shape, 240.0, Some(0));
        let p = Field::Y.put_at(&p, &shape, -135.0, Some(0));
        assert_eq!(p.position, Some([0.625, 0.625]));
        let p = Field::Rotation.put_at(&p, &shape, 45.0, Some(0));
        let p = Field::Pitch.put_at(&p, &shape, 0.25, Some(0));
        let p = Field::Yaw.put_at(&p, &shape, -0.5, Some(0));
        assert_eq!(p.rotation, Some(45.0));
        assert_eq!(p.pitch, Some(0.25));
        assert_eq!(p.yaw, Some(-0.5));
        assert_eq!(Field::X.read(&p, &shape, Some(0)), 240.0);
        assert_eq!(Field::Y.read(&p, &shape, Some(0)), -135.0);
        assert_eq!(Field::Rotation.read(&p, &shape, Some(0)), 45.0);
        assert_eq!(Field::Pitch.read(&p, &shape, Some(0)), 0.25);
        assert_eq!(Field::Yaw.read(&p, &shape, Some(0)), -0.5);
    }

    #[test]
    fn image_frame_default_and_clamp_respect_opposite_bound() {
        use super::super::nodes::{image_frame_clamped, image_frame_default};

        assert_eq!(image_frame_default(None, false), 0);
        assert_eq!(image_frame_default(None, true), 0);
        assert_eq!(image_frame_default(Some(10), true), 10);
        assert_eq!(image_frame_default(Some(-10), true), 0);
        assert_eq!(image_frame_default(Some(-5), false), -5);
        assert_eq!(image_frame_default(Some(20), false), 0);
        assert_eq!(image_frame_clamped(5, Some(10), true), 10);
        assert_eq!(image_frame_clamped(15, Some(10), true), 15);
        assert_eq!(image_frame_clamped(5, Some(-5), false), -5);
        assert_eq!(image_frame_clamped(-8, Some(-5), false), -8);
    }

    #[test]
    fn mixer_reclick_reopens_track_mode_after_clip_switch() {
        use super::super::sections::next_audio_track;
        use vidcut_project::model::{FIRST_BUS, NextIds, Strip};

        let mut ids = NextIds::first();
        let a1_id = ids.alloc_track();
        let a2_id = ids.alloc_track();
        let a1 = Strip::Track(a1_id);
        let a2 = Strip::Track(a2_id);
        let b1 = Strip::Bus(FIRST_BUS);
        let is_audio = |id| id == a1_id || id == a2_id;
        let mut seen = Vec::new();
        assert_eq!(
            next_audio_track(Some(a1_id), std::slice::from_ref(&a1), &mut seen, is_audio),
            Some(a1_id)
        );
        assert_eq!(seen, vec![a1]);
        assert_eq!(
            next_audio_track(None, std::slice::from_ref(&a1), &mut seen, is_audio),
            None
        );
        assert_eq!(
            next_audio_track(Some(a1_id), std::slice::from_ref(&a1), &mut seen, is_audio),
            Some(a1_id)
        );
        assert_eq!(
            next_audio_track(None, std::slice::from_ref(&b1), &mut seen, is_audio),
            None
        );
        assert_eq!(seen, vec![b1]);
        assert_eq!(
            next_audio_track(None, &[a1, a2], &mut seen, is_audio),
            Some(a2_id)
        );
        assert_eq!(
            next_audio_track(None, &[a1], &mut seen, is_audio),
            Some(a1_id)
        );
    }

    #[test]
    fn node_effect_preview_and_tint_coalescing() {
        use super::super::controls::Inspector;
        use super::super::effects::{NodeEffectAct, apply_node_tint, settle_node_tint};
        use super::super::fields::preview_effect_value;
        use vidcut_project::effect_keys::Keyed as _;
        use vidcut_project::model::EffectKind;

        let blur = EffectType::GaussianBlur.made();
        let unkeyed = preview_effect_value(&blur, 10, (EffectValue::Strength, 0), 0.75).unwrap();
        assert!(unkeyed.keys.is_empty());
        assert!(matches!(
            unkeyed.kind,
            EffectKind::GaussianBlur(ref b) if b.strength == Some(0.75)
        ));
        let mut keyed_blur = blur.clone();
        keyed_blur.put_point(EffectValue::Strength, 0, [0.2, 0.0]);
        let keyed = preview_effect_value(&keyed_blur, 10, (EffectValue::Strength, 0), 0.9).unwrap();
        assert_eq!(keyed.keys_of(EffectValue::Strength).len(), 2);
        assert!((keyed.point_at(EffectValue::Strength, 10.0)[0] - 0.9).abs() < 1e-9);

        let stored = EffectType::Vignette.made();
        let mut inspector = Inspector::default();
        let mut acts = Vec::new();
        apply_node_tint(
            &mut inspector,
            (Some(&stored), &stored),
            [0, 0, 0],
            [100, 0, 0],
            &mut acts,
        );
        settle_node_tint(&mut inspector, Some(&stored), true, &mut acts);
        apply_node_tint(
            &mut inspector,
            (Some(&stored), &stored),
            [100, 0, 0],
            [255, 0, 0],
            &mut acts,
        );
        settle_node_tint(&mut inspector, Some(&stored), true, &mut acts);
        assert_eq!(acts.len(), 2);
        assert!(acts.iter().all(|a| matches!(a, NodeEffectAct::Preview(_))));

        acts.clear();
        settle_node_tint(&mut inspector, Some(&stored), false, &mut acts);
        let mut expected = vidcut_commands::EffectChange::default();
        expected.values.color = Some(vec![1.0, 0.0, 0.0]);
        assert_eq!(acts, vec![NodeEffectAct::Land(Box::new(expected))]);

        inspector.tinted = None;
        acts.clear();
        apply_node_tint(
            &mut inspector,
            (Some(&stored), &stored),
            [0, 0, 0],
            [50, 0, 0],
            &mut acts,
        );
        apply_node_tint(
            &mut inspector,
            (Some(&stored), &stored),
            [50, 0, 0],
            [0, 0, 0],
            &mut acts,
        );
        acts.clear();
        settle_node_tint(&mut inspector, Some(&stored), false, &mut acts);
        assert_eq!(acts, vec![NodeEffectAct::CancelPreview]);
    }

    #[test]
    fn audio_group_mark_combines_volume_and_pan_keys() {
        use super::super::controls::{Sound, audio_group_mark};
        use vidcut_project::model::{Project, Settings, Track, TrackKind};

        let mut p = Project::new(Settings::default());
        let id = p.alloc_track_id();
        let mut track = Track::new(id, TrackKind::Audio);
        let cid = p.alloc_clip_id();
        let c: vidcut_project::model::Timed = serde_json::from_value(json!({
            "id": cid,
            "media": "m1",
            "start": 0,
            "duration": 100,
            "source_in": 0,
            "video": false,
            "enabled": true,
            "audio": {
                "stream": 0,
                "gain_db": 0.0,
                "muted": false,
                "gain_keys": [{ "frame": 10, "value": -3.0 }],
                "pan_keys": [{ "frame": 30, "value": 0.5 }]
            }
        }))
        .unwrap();
        track.clips.push(c);
        p.tracks_mut(&p.open_sheet()).push(track);
        let sound = Sound {
            id: cid,
            stored: 0.0,
            gain: 0.0,
            muted: false,
            keyed: true,
            pan: 0.0,
            pan_on: true,
            pan_keyed: true,
        };
        let at10 = audio_group_mark(&p, &p.open_sheet(), 10, std::slice::from_ref(&sound)).unwrap();
        assert!((at10.on, at10.prev, at10.next) == (true, false, true));
        let at20 = audio_group_mark(&p, &p.open_sheet(), 20, std::slice::from_ref(&sound)).unwrap();
        assert!((at20.on, at20.prev, at20.next) == (false, true, true));
        let at30 = audio_group_mark(&p, &p.open_sheet(), 30, std::slice::from_ref(&sound)).unwrap();
        assert!((at30.on, at30.prev, at30.next) == (true, true, false));
        assert!(audio_group_mark(&p, &p.open_sheet(), 20, &[sound.clone(), sound]).is_none());
    }

    #[test]
    fn text_modifier_inspector_renders_all_modifiers_and_builds_key_params() {
        use eframe::egui;
        use vidcut_project::model::{
            CharacterLevelStyling, CharacterStyleKey, EffectKeys, FollowerModifier, Keyframe, Node,
            TextModifier, TextPlus, TextScrambleModifier, TextTimerModifier, TimeCodeModifier,
            Tool,
        };

        use super::super::controls::{Act, Inspector};
        use super::super::fields::{Key, Part};
        use super::super::nodes::{Sight, node_slot, part_key};
        use super::super::text_modifiers::{modifier_marks, modifier_section};

        let kf = Keyframe {
            frame: 5,
            value: 0.5,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        };
        let tp = TextPlus {
            text: "Hello".into(),
            modifiers: vec![
                TextModifier::CharacterLevelStyling(Box::new(CharacterLevelStyling {
                    styles: Vec::new(),
                    style_keys: vec![CharacterStyleKey {
                        frame: 5,
                        styles: Vec::new(),
                    }],
                })),
                TextModifier::CompName,
                TextModifier::Follower(Box::new(FollowerModifier {
                    keys: vec![EffectKeys {
                        value: EffectValue::CharacterAngle,
                        keys: vec![kf],
                        y: Vec::new(),
                    }],
                    ..FollowerModifier::default()
                })),
                TextModifier::TextScramble(TextScrambleModifier {
                    keys: vec![EffectKeys {
                        value: EffectValue::Randomness,
                        keys: vec![kf],
                        y: Vec::new(),
                    }],
                    ..TextScrambleModifier::default()
                }),
                TextModifier::TextTimer(TextTimerModifier::default()),
                TextModifier::TimeCode(TimeCodeModifier::default()),
            ],
            ..TextPlus::default()
        };
        let mut marks = Vec::new();
        modifier_marks(&mut marks, node_slot(0), &tp, 5);
        assert!(marks.iter().any(|(_, p, v, m)| {
            *p == Some(Part::Modifier(1)) && *v == EffectValue::Gradient && m.on
        }));
        assert!(marks.iter().any(|(_, p, v, m)| {
            *p == Some(Part::Modifier(3)) && *v == EffectValue::CharacterAngle && m.on
        }));
        assert!(marks.iter().any(|(_, p, v, m)| {
            *p == Some(Part::Modifier(4)) && *v == EffectValue::Randomness && m.on
        }));
        let k = Key::Part(0, Part::ModifierElement(3, 1), EffectValue::Opacity, 0);
        let cmd = part_key(
            k,
            vidcut_commands::CompKey::new(
                vidcut_commands::ClipRef::Id(vidcut_project::model::NextIds::first().alloc_clip()),
                "Text1",
            ),
        );
        assert_eq!((cmd.modifier, cmd.element), (Some(3), Some(1)));
        let node = Node::new("Text1", Tool::TextPlus(Box::new(tp.clone())), [0.0, 0.0]);
        let inspector = Inspector::default();
        let sight = Sight {
            trackers: Vec::new(),
            pixels: [1920.0, 1080.0],
            frame: 5,
            text_selection: Some((1, 4)),
        };
        let ctx = egui::Context::default();
        let mut acts: Vec<Act> = Vec::new();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                modifier_section(
                    &vidcut_project::model::SheetId::Draft,
                    ui,
                    &inspector,
                    (node_slot(0), &node, &tp, &tp),
                    &sight,
                    &mut acts,
                );
            });
        });
        out.textures_delta.clear();
        assert!(acts.is_empty());
    }

    #[test]
    fn follower_node_preview_and_modifier_edits_preserve_keyframes() {
        use vidcut_project::effect_keys::Keyed;
        use vidcut_project::model::{
            EffectKeys, FollowerDelayType, FollowerModifier, Keyframe, Node, ShadingElement,
            TextModifier, TextPlus, Tool,
        };
        use vidcut_project::text_modifiers::evaluate_modifiers;

        use super::super::controls::Act;
        use super::super::fields::{Key, Part};
        use super::super::node_panel::apply_node_preview;
        use super::super::nodes::node_slot;
        use super::super::text_modifiers::replace_modifier;

        let kf = |frame: i64, value: f64| Keyframe {
            frame,
            value,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        };
        let mut el1 = ShadingElement::new(1);
        el1.keys.push(EffectKeys {
            value: EffectValue::Opacity,
            keys: vec![kf(0, 0.0), kf(10, 1.0)],
            y: Vec::new(),
        });
        let stored_fl = FollowerModifier {
            delay_type: Some(FollowerDelayType::BetweenEach),
            delay: Some(5.0),
            keys: vec![EffectKeys {
                value: EffectValue::CharacterAngle,
                keys: vec![kf(0, 0.0), kf(10, 90.0)],
                y: Vec::new(),
            }],
            shading: vec![el1],
            ..FollowerModifier::default()
        };
        let stored_tp = TextPlus {
            text: "AB".into(),
            comp_name: Some("AB".into()),
            modifiers: vec![
                TextModifier::Follower(Box::new(stored_fl.clone())),
                TextModifier::CompName,
            ],
            ..TextPlus::default()
        };
        let mut node = Node::new(
            "Text1",
            Tool::TextPlus(Box::new(stored_tp.clone())),
            [0.0, 0.0],
        );
        apply_node_preview(
            &mut node,
            Key::Part(0, Part::Modifier(1), EffectValue::CharacterAngle, 0),
            60.0,
            5.0,
        );
        apply_node_preview(
            &mut node,
            Key::Part(0, Part::ModifierElement(1, 1), EffectValue::Opacity, 0),
            0.25,
            5.0,
        );
        let Tool::TextPlus(mut preview_tp) = node.tool.clone() else {
            panic!("expected text_plus");
        };
        let TextModifier::Follower(fl) = &preview_tp.modifiers[0] else {
            panic!("expected follower");
        };
        assert_eq!(fl.keys_of(EffectValue::CharacterAngle).len(), 3);
        assert_eq!(fl.element(1).keys_of(EffectValue::Opacity).len(), 3);
        evaluate_modifiers(&mut preview_tp, 5.0);
        assert_eq!(preview_tp.resolved_chars[0].character.angle, Some(60.0));
        assert_eq!(preview_tp.resolved_chars[1].character.angle, Some(0.0));
        assert_eq!(preview_tp.resolved_chars[0].shading[0].opacity, Some(0.25));
        assert_eq!(preview_tp.resolved_chars[1].shading[0].opacity, Some(0.0));

        let mut next_fl = stored_fl;
        next_fl.delay = Some(12.0);
        let mut acts = Vec::new();
        replace_modifier(
            node_slot(0),
            &stored_tp,
            0,
            TextModifier::Follower(Box::new(next_fl)),
            &mut acts,
        );
        let Act::NodeSet(_, change) = &acts[0] else {
            panic!("expected node set");
        };
        let after = change.modifiers.as_deref().unwrap();
        let TextModifier::Follower(saved) = &after[0] else {
            panic!("expected follower");
        };
        assert_eq!(saved.delay, Some(12.0));
        assert_eq!(saved.keys_of(EffectValue::CharacterAngle).len(), 2);
        assert_eq!(saved.element(1).keys_of(EffectValue::Opacity).len(), 2);
    }

    #[test]
    fn still_clip_excluded_from_paced_speed_controls() {
        use super::super::actions::paced_clip;
        use vidcut_project::model::{Media, Project, Settings, Track, TrackKind};

        let mut p = Project::new(Settings::default());
        for (id, codec, still) in [("m1", "h264", false), ("m2", "png", true)] {
            let m: Media = serde_json::from_value(json!({
                "id": id,
                "path": format!("{id}.mov"),
                "name": format!("{id}.mov"),
                "size": 100,
                "mtime_ns": 0,
                "info": {
                    "format": codec,
                    "duration": 4.0,
                    "start_time": 0.0,
                    "video": {
                        "codec": codec,
                        "width": 1920,
                        "height": 1080,
                        "sar": [1, 1],
                        "pix_fmt": "yuv420p",
                        "fps": "24/1",
                        "vfr": false,
                        "first_pts": 0.0,
                        "duration": 4.0,
                        "rotation": 0,
                        "fields": null,
                        "hdr": null,
                        "still": still
                    },
                    "audio": []
                }
            }))
            .unwrap();
            p.media.push(m);
        }
        let id = p.alloc_track_id();
        let mut t = Track::new(id, TrackKind::Video);
        let (c1, c2) = (p.alloc_clip_id(), p.alloc_clip_id());
        for (id, media) in [(c1, "m1"), (c2, "m2")] {
            let c: vidcut_project::model::Timed = serde_json::from_value(json!({
                "id": id,
                "media": media,
                "start": 0,
                "duration": 24,
                "source_in": 0,
                "video": true,
                "enabled": true
            }))
            .unwrap();
            t.clips.push(c);
        }
        p.tracks_mut(&p.open_sheet()).push(t);
        assert!(paced_clip(&p, &p.open_sheet(), c1).is_some());
        assert!(paced_clip(&p, &p.open_sheet(), c2).is_none());
    }
}
