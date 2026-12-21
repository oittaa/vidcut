#[cfg(test)]
mod suite {
    use eframe::egui::pos2;
    use eframe::egui::vec2;

    use serde_json::json;

    use crate::bridge::Picked;
    use crate::controls::keyframe::Shape as Frame;
    use vidcut_commands::ClipRef;
    use vidcut_commands::HolderRef;
    use vidcut_commands::KeyframeFilter;
    use vidcut_commands::KeyframesPick;
    use vidcut_commands::KeyframesSet;
    use vidcut_commands::OneOrMany;
    use vidcut_commands::PictureChange;
    use vidcut_commands::PictureCommand;
    use vidcut_commands::Request;
    use vidcut_commands::TimeRulerUnit;
    use vidcut_project::model::Ease;
    use vidcut_project::model::EffectParam;
    use vidcut_project::model::EffectValue;
    use vidcut_project::model::Handle;
    use vidcut_project::model::KeyHolder;
    use vidcut_project::model::KeyParam;
    use vidcut_project::model::KeyValue;
    use vidcut_project::model::Keyframe;
    use vidcut_project::model::NextIds;
    use vidcut_project::model::Project;
    use vidcut_project::model::Timed;
    use vidcut_project::time::TimeSpec;

    use super::super::curves::{
        curve_runs, dim_at, eval_curve, hue, line_distance, lined_up, live_marks, shift_of,
    };
    use super::super::lanes::{filter_lanes, lanes_of, param_menu, value_ends};
    use super::super::model::{
        Axis, Drag, Editor, Group, Holder, Kind, Lane, Lock, Mark, ShapeFix, Shown, Tool,
        active_tray_clip, by_request, choose, dragged, ease_parts, ease_request, fitted,
        frames_moved, group_at, handle_of, handle_request, locked, move_request, ruler_label,
        shown_value, stored_value, tick_step_frames, zoom_link_request,
    };

    fn mark(param: KeyParam, frame: i64) -> Mark {
        Mark { param, frame }
    }

    fn key(frame: i64) -> Keyframe {
        Keyframe {
            frame,
            value: 0.0,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        }
    }

    fn lane(param: KeyParam, frames: &[i64]) -> Lane {
        Lane {
            param,
            keys: frames.iter().copied().map(key).collect(),
            extra: Vec::new(),
        }
    }

    fn clip() -> Holder {
        serde_json::from_value::<Timed>(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true
        }))
        .unwrap()
        .into()
    }

    #[test]
    fn a_lined_up_handle_keeps_its_length_on_the_screen() {
        let moved = Handle {
            frames: 30.0,
            value: 0.4,
        };
        let other = Handle {
            frames: -5.0,
            value: 0.0,
        };
        let done = lined_up(moved, other, 300.0, [2.0, 200.0]);
        assert_eq!((done.frames, done.value), (-3.0, -0.04));
    }

    #[test]
    fn a_lined_up_handle_stops_at_its_neighbor() {
        let moved = Handle {
            frames: 10.0,
            value: 1.0,
        };
        let other = Handle {
            frames: -40.0,
            value: 0.0,
        };
        let done = lined_up(moved, other, 20.0, [1.0, 1.0]);
        assert_eq!((done.frames, done.value), (-20.0, -2.0));
    }

    #[test]
    fn a_handle_at_its_key_leaves_the_other_one() {
        let zero = Handle {
            frames: 0.0,
            value: 0.0,
        };
        let other = Handle {
            frames: -7.0,
            value: 2.0,
        };
        let done = lined_up(zero, other, 20.0, [1.0, 1.0]);
        assert_eq!((done.frames, done.value), (-7.0, 2.0));
    }

    #[test]
    fn a_point_beside_a_steep_line_is_near_it() {
        let line = [pos2(0.0, 0.0), pos2(3.0, 90.0)];
        assert!(line_distance(&line, pos2(1.5, 45.0)) < 0.01);
    }

    #[test]
    fn a_click_on_two_dimmed_curves_takes_the_nearer() {
        let dims = [
            (KeyParam::Opacity, vec![pos2(0.0, 10.0), pos2(90.0, 10.0)]),
            (KeyParam::Rotation, vec![pos2(0.0, 14.0), pos2(90.0, 14.0)]),
        ];
        assert_eq!(dim_at(&dims, pos2(40.0, 13.0)), Some(KeyParam::Rotation));
    }

    #[test]
    fn a_shift_drag_keeps_the_direction_it_started_in() {
        let first = locked(None, true, vec2(1.0, 8.0));
        assert_eq!(locked(first, true, vec2(40.0, 2.0)), Some(Lock::Value));
    }

    #[test]
    fn an_ease_in_also_goes_to_a_first_keyframe() {
        let lanes = [lane(KeyParam::Volume, &[0, 10, 20])];
        let marks = [mark(KeyParam::Volume, 0), mark(KeyParam::Volume, 10)];
        let mut expected = KeyframesSet::new(KeyframesPick {
            clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(NextIds::first().alloc_clip()))),
            param: KeyParam::Volume,
            frames: Some(OneOrMany::Many(vec![0, 10])),
            at: None,
        });
        expected.ease = Some(Ease::EaseIn);
        assert_eq!(
            ease_parts(&clip(), &lanes, &marks, Ease::EaseIn),
            vec![Request::Picture(PictureCommand::KeyframesSet(expected))]
        );
    }

    #[test]
    fn a_click_selects_that_keyframe() {
        let a = mark(KeyParam::Volume, 1);
        let b = mark(KeyParam::Volume, 4);
        assert_eq!(choose(&[a], b, false), vec![b]);
    }

    #[test]
    fn a_drag_moves_the_selected_keyframes_of_that_value() {
        let a = mark(KeyParam::Zoom, 1);
        let b = mark(KeyParam::Zoom, 8);
        let c = mark(KeyParam::Volume, 1);
        assert_eq!(dragged(&[a, b, c], a), vec![a, b]);
    }

    #[test]
    fn twenty_pixels_at_ten_per_frame_moves_two_frames() {
        assert_eq!(frames_moved(20.0, 10.0), 2);
    }

    #[test]
    fn a_move_stops_one_frame_before_the_next_keyframe() {
        let lanes = [lane(KeyParam::Volume, &[0, 10])];
        assert_eq!(fitted(&lanes, &[mark(KeyParam::Volume, 0)], 10), 9);
    }

    #[test]
    fn a_group_stops_at_the_first_collision() {
        let lanes = [
            lane(KeyParam::Position, &[0, 10]),
            lane(KeyParam::Zoom, &[0, 4]),
        ];
        let marks = [mark(KeyParam::Position, 0), mark(KeyParam::Zoom, 0)];
        assert_eq!(fitted(&lanes, &marks, 10), 3);
    }

    #[test]
    fn a_group_drag_takes_the_keyframes_at_that_time() {
        let items = [
            (KeyParam::Position, 5, 10),
            (KeyParam::Zoom, 7, 10),
            (KeyParam::Rotation, 9, 12),
        ];
        assert_eq!(
            group_at(&items, 10),
            vec![mark(KeyParam::Position, 5), mark(KeyParam::Zoom, 7)]
        );
    }

    #[test]
    fn a_paired_y_ignores_the_handle_value() {
        let row = Shown {
            from: 0,
            key: Keyframe {
                frame: 0,
                value: 1.0,
                in_handle: None,
                out_handle: Some(Handle {
                    frames: 10.0,
                    value: 4.0,
                }),
                step: None,
                repeat: None,
            },
            y: 2.0,
            paired: true,
        };
        assert_eq!(value_ends(&[row]), (1.0, 5.0));
    }

    #[test]
    fn an_out_handle_drag_stores_the_offset() {
        assert_eq!(
            handle_of(0, 1.0, 30, true, 10.0, 1.5),
            Handle {
                frames: 10.0,
                value: 0.5
            }
        );
    }

    #[test]
    fn an_out_handle_stops_at_the_next_keyframe() {
        assert_eq!(handle_of(0, 1.0, 30, true, 40.0, 1.0).frames, 30.0);
    }

    #[test]
    fn a_position_drag_sets_x_and_keeps_y() {
        let c1 = NextIds::first().alloc_clip();
        let mut expected = KeyframesSet::new(KeyframesPick {
            clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(c1))),
            param: KeyParam::Position,
            frames: Some(OneOrMany::Many(vec![4])),
            at: None,
        });
        expected.by = Some(KeyValue::Pair([0.25, 0.0]));
        assert_eq!(
            by_request(
                &KeyHolder::Clip(c1),
                KeyParam::Position,
                &[4],
                KeyValue::Pair([0.25, 0.0])
            ),
            Request::Picture(PictureCommand::KeyframesSet(expected))
        );
    }

    #[test]
    fn an_ease_sets_that_keyframe() {
        let c1 = NextIds::first().alloc_clip();
        let mut expected = KeyframesSet::new(KeyframesPick {
            clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(c1))),
            param: KeyParam::Volume,
            frames: Some(OneOrMany::Many(vec![3])),
            at: None,
        });
        expected.ease = Some(Ease::EaseIn);
        assert_eq!(
            ease_request(&KeyHolder::Clip(c1), KeyParam::Volume, &[3], Ease::EaseIn),
            Request::Picture(PictureCommand::KeyframesSet(expected))
        );
    }

    #[test]
    fn a_handle_request_names_the_out_handle() {
        let c1 = NextIds::first().alloc_clip();
        let handle = Handle {
            frames: 4.0,
            value: -1.0,
        };
        let mut expected = KeyframesSet::new(KeyframesPick {
            clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(c1))),
            param: KeyParam::Rotation,
            frames: Some(OneOrMany::One(2)),
            at: None,
        });
        expected.out_handle = Some(Some(handle));
        assert_eq!(
            handle_request(
                &KeyHolder::Clip(c1),
                mark(KeyParam::Rotation, 2),
                true,
                handle
            ),
            Request::Picture(PictureCommand::KeyframesSet(expected))
        );
    }

    #[test]
    fn a_move_request_names_the_source_frames() {
        let c1 = NextIds::first().alloc_clip();
        assert_eq!(
            move_request(&KeyHolder::Clip(c1), KeyParam::Volume, &[2, 5], 3),
            Request::Picture(PictureCommand::KeyframesMove {
                target: KeyframesPick {
                    clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(c1))),
                    param: KeyParam::Volume,
                    frames: Some(OneOrMany::Many(vec![2, 5])),
                    at: None,
                },
                by: Some(3),
                to: None,
            })
        );
    }

    #[test]
    fn shown_and_stored_values_are_exact_inverses() {
        let frame = Frame {
            frame: [1920.0, 1080.0],
            mapped: [1920.0, 1080.0],
            crop: [1280.0, 720.0],
        };
        let cases = [
            (KeyParam::Position, false, 0.75, 480.0),
            (KeyParam::Position, true, 0.25, 270.0),
            (KeyParam::PositionY, false, 0.25, 270.0),
            (KeyParam::Anchor, false, 0.75, 320.0),
            (KeyParam::Anchor, true, 0.25, 180.0),
            (KeyParam::ShadowOffset, false, 0.1, 192.0),
            (KeyParam::ShadowOffset, true, 0.1, -108.0),
            (KeyParam::Zoom, false, 1.5, 150.0),
            (KeyParam::CropLeft, false, 0.25, 320.0),
            (KeyParam::CropTop, false, 0.25, 180.0),
            (KeyParam::Rotation, false, 45.0, 45.0),
        ];
        for (param, y, stored, expected_shown) in cases {
            let shown = shown_value(param, stored, y, &frame);
            assert!((shown - expected_shown).abs() < 1e-9);
            let back = stored_value(param, shown, y, &frame);
            assert!((back - stored).abs() < 1e-9);
        }
        assert!(shown_value(KeyParam::ShadowOffset, 0.0, true, &frame).is_sign_positive());
        assert!(stored_value(KeyParam::ShadowOffset, 0.0, true, &frame).is_sign_positive());
    }

    #[test]
    fn filter_lanes_separates_keyed_video_and_selected() {
        let c: Holder = serde_json::from_value::<Timed>(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "audio": { "stream": 0, "gain_db": 0.0, "muted": false },
            "picture": {
                "opacity_keys": [{ "frame": 10, "value": 0.5 }],
                "effects": [{ "kind": "gaussian_blur" }]
            }
        }))
        .unwrap()
        .into();
        let keyed: Vec<KeyParam> = filter_lanes(None, &c, KeyframeFilter::Keyed, &[])
            .into_iter()
            .map(|l| l.param)
            .collect();
        assert_eq!(keyed, vec![KeyParam::Opacity]);
        let video: Vec<KeyParam> = filter_lanes(None, &c, KeyframeFilter::Video, &[])
            .into_iter()
            .map(|l| l.param)
            .collect();
        assert!(!video.contains(&KeyParam::Volume));
        assert!(!video.contains(&KeyParam::Pan));
        assert!(video.contains(&KeyParam::Opacity));
        assert!(video.contains(&KeyParam::Effect(EffectParam {
            effect: 0,
            value: EffectValue::Strength,
        })));
        let picked = [KeyParam::Opacity, KeyParam::Volume];
        let selected: Vec<KeyParam> = filter_lanes(None, &c, KeyframeFilter::Selected, &picked)
            .into_iter()
            .map(|l| l.param)
            .collect();
        assert_eq!(selected, vec![KeyParam::Opacity, KeyParam::Volume]);
    }

    #[test]
    fn param_menu_groups_video_audio_and_effects() {
        let c: Holder = serde_json::from_value::<Timed>(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "audio": { "stream": 0, "gain_db": 0.0, "muted": false },
            "picture": { "effects": [{ "kind": "gaussian_blur" }] }
        }))
        .unwrap()
        .into();
        let menu = param_menu(None, &[c]);
        assert_eq!(menu.audio, vec![KeyParam::Volume, KeyParam::Pan]);
        assert!(menu.video.iter().flatten().any(|p| *p == KeyParam::ZoomX));
        assert!(menu.video.iter().flatten().any(|p| *p == KeyParam::Opacity));
        assert_eq!(menu.effects.len(), 1);
        assert_eq!(menu.effects[0].0, "Gaussian Blur");
        assert!(menu.effects[0].1.contains(&KeyParam::Effect(EffectParam {
            effect: 0,
            value: EffectValue::Strength,
        })));
    }

    #[test]
    fn tick_step_frames_uses_clean_decimal_steps() {
        assert_eq!(tick_step_frames(100.0), 1);
        assert_eq!(tick_step_frames(10.0), 10);
        assert_eq!(tick_step_frames(2.0), 50);
        assert_eq!(tick_step_frames(0.5), 200);
    }

    #[test]
    fn ruler_label_switches_between_timecode_and_frames() {
        let p = Project::new(vidcut_project::model::Settings::default());
        assert_eq!(ruler_label(&p, 48, TimeRulerUnit::Seconds), "01:00:01:18");
        assert_eq!(ruler_label(&p, 48, TimeRulerUnit::Frames), "48");
    }

    #[test]
    fn zoom_link_body_matches_zoom_y_only_when_relinking_unequal_axes() {
        let c1 = NextIds::first().alloc_clip();
        let set_zoom = |zoom_link, zoom| {
            Some(Request::Picture(PictureCommand::PictureSet {
                clips: OneOrMany::One(ClipRef::Id(c1)),
                at: Some(TimeSpec::Frames(10)),
                change: Box::new(PictureChange {
                    zoom_link: Some(zoom_link),
                    zoom,
                    ..PictureChange::default()
                }),
            }))
        };
        let unequal: Holder = serde_json::from_value::<Timed>(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "picture": { "zoom": [1.5, 2.0], "zoom_link": false }
        }))
        .unwrap()
        .into();
        assert_eq!(
            zoom_link_request(&unequal, 10, true),
            set_zoom(true, Some(OneOrMany::Many(vec![1.5, 1.5])))
        );
        assert_eq!(
            zoom_link_request(&unequal, 10, false),
            set_zoom(false, None)
        );
        let equal: Holder = serde_json::from_value::<Timed>(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "picture": { "zoom": [1.5, 1.5], "zoom_link": false }
        }))
        .unwrap()
        .into();
        assert_eq!(zoom_link_request(&equal, 10, true), set_zoom(true, None));
    }

    #[test]
    fn reset_ui_restores_tab_and_tray_defaults() {
        let mut editor = Editor {
            tab_filter: KeyframeFilter::Video,
            tray_filter: KeyframeFilter::All,
            picked_params: vec![KeyParam::Opacity],
            ruler: TimeRulerUnit::Frames,
            graph: true,
            tray_graph: true,
            names_off: true,
            snap_off: true,
            flat_off: true,
            handles_all: true,
            tips_off: true,
            tool: Tool::Hand,
            closed: vec![Group::Transform],
            ..Editor::default()
        };
        editor.reset_ui();
        assert_eq!(editor.tab_filter, KeyframeFilter::All);
        assert_eq!(editor.tray_filter, KeyframeFilter::Keyed);
        assert!(editor.picked_params.is_empty());
        assert_eq!(editor.ruler, TimeRulerUnit::Seconds);
        assert!(!editor.graph);
        assert!(!editor.tray_graph);
        assert!(!editor.names_off);
        assert!(!editor.snap_off);
        assert!(!editor.flat_off);
        assert!(!editor.handles_all);
        assert!(!editor.tips_off);
        assert!(editor.tool == Tool::Pointer);
        assert!(editor.closed.is_empty());
    }

    #[test]
    fn active_tray_clip_keeps_later_selected_clip_until_deselected() {
        let mut ids = NextIds::first();
        let [c1, c2] = [ids.alloc_clip(), ids.alloc_clip()].map(KeyHolder::Clip);
        let picked = |ids: &[&KeyHolder]| ids.iter().copied().cloned().collect::<Picked<_>>();
        let (both, first) = (picked(&[&c1, &c2]), picked(&[&c1]));
        assert_eq!(active_tray_clip(&both, Some(&c2)).next(), Some(&c2));
        assert_eq!(active_tray_clip(&first, Some(&c2)).next(), Some(&c1));
        assert_eq!(active_tray_clip(&both, None).next(), Some(&c1));
    }

    #[test]
    fn unfiltered_lanes_preserve_selection_and_drag_delta_across_view_filters() {
        let c: Holder = serde_json::from_value::<Timed>(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "audio": {
                "stream": 0, "gain_db": 0.0, "muted": false,
                "gain_keys": [
                    { "frame": 10, "value": 0.0 },
                    { "frame": 20, "value": -6.0 }
                ]
            },
            "picture": { "opacity_keys": [{ "frame": 10, "value": 1.0 }] }
        }))
        .unwrap()
        .into();
        let mark = Mark {
            param: KeyParam::Volume,
            frame: 10,
        };
        let video_only = filter_lanes(None, &c, KeyframeFilter::Video, &[]);
        assert!(!live_marks(&video_only, None).contains(&mark));
        let all = lanes_of(None, &c, false);
        assert!(live_marks(&all, None).contains(&mark));
        let drag = Drag {
            clip: c.id,
            kind: Kind::Keys,
            origin: pos2(0.0, 50.0),
            ppf: 10.0,
            v_span: 12.0,
            v_height: 100.0,
            marks: vec![mark],
            axis: Axis::X,
            fix: None,
            shape: None,
            frozen: None,
            apart: false,
            lock: None,
            snap: None,
            speed_section: None,
        };
        let shift = shift_of(&c, &all, &drag, pos2(50.0, 25.0));
        assert_eq!((shift.dt, shift.dv), (5, 3.0));
    }

    #[test]
    fn curve_runs_splits_solid_and_dashed_loop_spans() {
        let pts = [
            (pos2(0.0, 1.0), false),
            (pos2(1.0, 2.0), false),
            (pos2(2.0, 3.0), true),
            (pos2(3.0, 4.0), true),
            (pos2(4.0, 5.0), false),
            (pos2(5.0, 6.0), false),
        ];
        assert_eq!(
            curve_runs(&pts),
            vec![
                (false, vec![pos2(0.0, 1.0), pos2(1.0, 2.0)]),
                (
                    true,
                    vec![
                        pos2(1.0, 2.0),
                        pos2(2.0, 3.0),
                        pos2(3.0, 4.0),
                        pos2(4.0, 5.0),
                    ]
                ),
                (false, vec![pos2(4.0, 5.0), pos2(5.0, 6.0)]),
            ]
        );
    }

    #[test]
    fn shape_box_alt_corner_drag_skews_only_dragged_corner() {
        let c: Holder = serde_json::from_value::<Timed>(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "picture": {
                "opacity_keys": [
                    { "frame": 10, "value": 0.0 },
                    { "frame": 20, "value": 0.5 },
                    { "frame": 30, "value": 1.0 }
                ]
            }
        }))
        .unwrap()
        .into();
        let all = lanes_of(None, &c, false);
        let drag = Drag {
            clip: c.id,
            kind: Kind::Shape,
            origin: pos2(300.0, 0.0),
            ppf: 10.0,
            v_span: 1.0,
            v_height: 100.0,
            marks: vec![],
            axis: Axis::None,
            fix: None,
            shape: Some(ShapeFix {
                param: KeyParam::Opacity,
                side: (1, 1),
                t: (10.0, 30.0),
                v: (0.0, 1.0),
                frames: vec![10, 20, 30],
            }),
            frozen: None,
            apart: true,
            lock: None,
            snap: None,
            speed_section: None,
        };
        let shift = shift_of(&c, &all, &drag, pos2(500.0, 40.0));
        let scaled = shift.scaled.unwrap();
        let skew = scaled.skew.unwrap();
        assert_eq!(skew.corners[0], [10.0, 1.0]);
        assert_eq!(skew.corners[2], [10.0, 0.0]);
        assert_eq!(skew.corners[3], [30.0, 0.0]);
        assert!((skew.corners[1][0] - 50.0).abs() < 1e-6);
        assert!((skew.corners[1][1] - 0.6).abs() < 1e-6);
        assert_eq!(
            (
                scaled.placed[0].1.frame,
                scaled.placed[1].1.frame,
                scaled.placed[2].1.frame
            ),
            (10, 25, 50)
        );
        assert!((scaled.placed[1].1.value - 0.4).abs() < 1e-6);
    }

    #[test]
    fn speed_group_has_retime_frame_and_speed_and_skips_stills() {
        use eframe::egui::Color32;
        use vidcut_project::model::{Media, Settings};

        let mut p = Project::new(Settings::default());
        for (id, path, codec, still) in
            [("m1", "a.mp4", "h264", false), ("m2", "b.png", "png", true)]
        {
            let m: Media = serde_json::from_value(json!({
                "id": id,
                "path": path,
                "name": path,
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
        let vid: Holder = serde_json::from_value::<Timed>(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 60,
            "source_in": 10, "video": true, "enabled": true,
            "speed": {
                "sections": [
                    { "at": 0, "from": 0.0, "speed": 1.0 },
                    { "at": 20, "from": 20.0, "speed": 3.0, "ease": [-10.0, 10.0] }
                ]
            }
        }))
        .unwrap()
        .into();
        let still: Holder = serde_json::from_value::<Timed>(json!({
            "id": "c2", "media": "m2", "start": 0, "duration": 60,
            "source_in": 0, "video": true, "enabled": true
        }))
        .unwrap()
        .into();
        let vid_lanes = lanes_of(Some(&p), &vid, false);
        assert!(vid_lanes.iter().any(|l| l.param == KeyParam::RetimeFrame));
        assert!(vid_lanes.iter().any(|l| l.param == KeyParam::Speed));
        assert_eq!(
            hue(&vid_lanes, KeyParam::RetimeFrame),
            Color32::from_rgb(110, 205, 120)
        );
        assert_eq!(
            hue(&vid_lanes, KeyParam::Speed),
            Color32::from_rgb(90, 210, 210)
        );
        let smooth_mid = eval_curve(&vid, KeyParam::Speed, &[], 20.0, false).unwrap();
        let legacy_before = eval_curve(&vid, KeyParam::Speed, &[], 19.0, true).unwrap();
        let legacy_after = eval_curve(&vid, KeyParam::Speed, &[], 20.0, true).unwrap();
        assert!((smooth_mid - 2.0).abs() < 1e-6);
        assert_eq!((legacy_before, legacy_after), (1.0, 3.0));
        assert_eq!(
            eval_curve(&vid, KeyParam::RetimeFrame, &[], 0.0, false),
            Some(10.0)
        );
        let still_lanes = lanes_of(Some(&p), &still, false);
        assert!(!still_lanes.iter().any(|l| l.param.is_speed()));
    }

    #[test]
    fn speed_param_dedup_and_retime_frame_at_negative_speed() {
        use super::super::lanes::retime_frame_at;
        use super::super::model::{dedup_speed_params, mark_groups};

        let marks = vec![
            Mark {
                param: KeyParam::RetimeFrame,
                frame: 10,
            },
            Mark {
                param: KeyParam::Speed,
                frame: 10,
            },
            Mark {
                param: KeyParam::Speed,
                frame: 25,
            },
            Mark {
                param: KeyParam::Opacity,
                frame: 10,
            },
        ];
        assert_eq!(
            mark_groups(&marks),
            vec![
                (KeyParam::Speed, vec![10, 25]),
                (KeyParam::Opacity, vec![10]),
            ]
        );
        assert_eq!(
            dedup_speed_params([KeyParam::RetimeFrame, KeyParam::Speed, KeyParam::ZoomX]),
            vec![KeyParam::Speed, KeyParam::ZoomX]
        );
        let rev: vidcut_project::model::Timed = serde_json::from_value(json!({
            "id": "c1", "media": "m1", "start": 10, "duration": 20,
            "source_in": 100, "video": true, "enabled": true,
            "speed": { "sections": [{ "at": 0, "from": 0.0, "speed": -2.0 }] }
        }))
        .unwrap();
        let held: Holder = rev.clone().into();
        assert_eq!(retime_frame_at(&held, rev.key_at(10.0)), 100.0);
        assert_eq!(retime_frame_at(&held, rev.key_at(15.0)), 90.0);
        assert_eq!(rev.source_at(10), 98);
        assert_eq!(rev.source_at(15), 88);
    }
}
