#[cfg(test)]
mod suite {
    use super::super::graph::{ShotPlace, shot_node};
    use super::super::model::{
        Change, ChangeValue, changed_corrector, corrector_badges, differences,
    };
    use super::super::qualifiers::{qualified, qualifier_changes};
    use super::super::wheels::usual;
    use serde_json::json;
    use vidcut_project::model::Corrector;
    use vidcut_project::model::Grade;
    use vidcut_project::model::GradeLink;
    use vidcut_project::model::GradeNode;
    use vidcut_project::model::GradeTool;
    use vidcut_project::model::Qualifier;
    use vidcut_project::model::QualifierMode;
    use vidcut_project::model::QualifierStroke;

    use vidcut_project::model::AutoColor;

    #[test]
    fn usual_returns_expected_defaults_across_palettes() {
        assert_eq!(usual("contrast"), 1.0);
        assert_eq!(usual("pivot"), 0.435);
        assert_eq!(usual("saturation"), 50.0);
        assert_eq!(usual("lum_mix"), 100.0);
        assert_eq!(usual("low_range"), 0.333);
        assert_eq!(usual("high_range"), 0.55);
        assert_eq!(usual("key_gain"), 1.0);
        assert_eq!(usual("key_input_gain"), 1.0);
        assert_eq!(usual("mix_gain"), 1.0);
        assert_eq!(usual("qualifier_hue_width"), 100.0);
        assert_eq!(usual("qualifier_chroma_softness"), 25.0);
        assert_eq!(usual("qualifier_luma_high_soft_3d"), 20.0);
        assert_eq!(usual("unknown_field"), 0.0);
    }

    #[test]
    fn changed_corrector_updates_valid_fields_and_rejects_out_of_range() {
        let g = Corrector::default();
        let g = changed_corrector(g, "contrast", ChangeValue::Float(1.4));
        let g = changed_corrector(g, "lift", ChangeValue::Wheel(vec![0.1, -0.1, 0.0, 0.2]));
        let g = changed_corrector(g, "offset", ChangeValue::Wheel(vec![24.0, 25.0, 26.0]));
        let g = changed_corrector(g, "contrast", ChangeValue::Float(99.0));
        assert_eq!(g.contrast, 1.4);
        assert_eq!(g.lift, [0.1, -0.1, 0.0, 0.2]);
        assert_eq!(g.offset, [24.0, 25.0, 26.0]);
    }

    #[test]
    fn differences_emits_only_changed_fields_and_skips_cleared_auto_color() {
        let from = Corrector::default();
        let mut to = from.clone();
        to.temp = 250.0;
        to.auto_color = Some(AutoColor {
            on: true,
            exposure: [0.0; 6],
            white: [1.0; 3],
        });
        let added = differences(&from, &to);
        assert_eq!(added.len(), 2);
        assert_eq!(added["temp"], json!(250.0));
        assert!(added.contains_key("auto_color"));
        let cleared = differences(&to, &from);
        assert_eq!(cleared.len(), 1);
        assert_eq!(cleared["temp"], json!(0.0));
    }

    #[test]
    fn qualified_updates_fields_and_clamps_hue_soft_with_hue_width() {
        let q = Qualifier {
            hue_soft: 80.0,
            ..Qualifier::default()
        };
        let q = qualified(
            q,
            &Change {
                field: "qualifier_hue_width",
                value: ChangeValue::Float(20.0),
            },
        );
        let q = qualified(
            q,
            &Change {
                field: "qualifier_mode",
                value: ChangeValue::QualifierMode(QualifierMode::ThreeD),
            },
        );
        assert_eq!(q.hue_width, 20.0);
        assert_eq!(q.hue_soft, 40.0);
        assert_eq!(q.mode, QualifierMode::ThreeD);
    }

    #[test]
    fn qualifier_changes_emits_prefixed_keys_and_cleared_strokes() {
        let mut from = Qualifier::default();
        from.strokes.push(QualifierStroke {
            add: true,
            enabled: true,
            points: Vec::new(),
            samples: vec![[0.5, 0.5, 0.5]],
            average: [0.5, 0.5, 0.5],
        });
        let to = Qualifier {
            hue_center: 30.0,
            ..Qualifier::default()
        };
        let diff = qualifier_changes(&from, &to);
        assert_eq!(diff.len(), 2);
        assert_eq!(diff["qualifier_hue_center"], json!(30.0));
        assert_eq!(diff["qualifier_strokes"], json!([]));
    }

    #[test]
    fn qualified_and_qualifier_changes_handle_matte_finesse_fields() {
        use vidcut_project::model::MorphMode;

        let from = Qualifier::default();
        let changes = [
            Change {
                field: "qualifier_blur_radius",
                value: ChangeValue::Float(25.0),
            },
            Change {
                field: "qualifier_clean_black",
                value: ChangeValue::Float(20.0),
            },
            Change {
                field: "qualifier_clean_white",
                value: ChangeValue::Float(35.0),
            },
            Change {
                field: "qualifier_morph_mode",
                value: ChangeValue::MorphMode(MorphMode::Closing),
            },
            Change {
                field: "qualifier_morph_radius",
                value: ChangeValue::Float(50.0),
            },
        ];
        let to = changes.iter().fold(from.clone(), qualified);
        let diff = qualifier_changes(&from, &to);
        assert_eq!(diff.len(), 5);
        assert_eq!(diff["qualifier_blur_radius"], json!(25.0));
        assert_eq!(diff["qualifier_clean_black"], json!(20.0));
        assert_eq!(diff["qualifier_clean_white"], json!(35.0));
        assert_eq!(diff["qualifier_morph_mode"], json!("closing"));
        assert_eq!(diff["qualifier_morph_radius"], json!(50.0));
        assert_eq!(usual("qualifier_blur_radius"), 0.0);
        assert_eq!(usual("qualifier_clean_black"), 0.0);
        assert_eq!(usual("qualifier_clean_white"), 0.0);
        assert_eq!(usual("qualifier_morph_radius"), 0.0);
    }

    #[test]
    fn badges_reflect_primaries_log_auto_and_curves_without_no_badge_fields() {
        let mut c = Corrector {
            pivot: 0.5,
            low_range: 0.2,
            high_range: 0.8,
            ..Corrector::default()
        };
        assert_eq!(corrector_badges(&c), (false, false, false, false));
        c.temp = 100.0;
        assert_eq!(corrector_badges(&c), (true, false, false, false));
        c.contrast = 1.2;
        assert_eq!(corrector_badges(&c), (true, true, false, false));
        c.auto_color = Some(AutoColor {
            on: true,
            exposure: [0.0; 6],
            white: [1.0; 3],
        });
        c.hue_vs_hue = vec![[0.0, 10.0]];
        assert_eq!(corrector_badges(&c), (true, true, true, true));
    }

    #[test]
    fn shot_node_accounts_for_preceding_compound_node() {
        let frame = [1920.0, 1080.0];
        let mut inner = Grade::usual(frame);
        inner.nodes.push(GradeNode::corrector(
            Some(GradeLink::picture(1)),
            [200.0, 0.0],
            frame,
        ));
        inner.output = Some(GradeLink::picture(2));
        let mut layer = Grade::usual(frame);
        layer.nodes[0].tool = GradeTool::Compound {
            grade: Box::new(inner),
        };
        layer.nodes.push(GradeNode::corrector(
            Some(GradeLink::picture(1)),
            [200.0, 0.0],
            frame,
        ));
        layer.output = Some(GradeLink::picture(2));
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 0,
                    stand_in: None,
                },
            ),
            3
        );
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 4,
                    stand_in: None,
                },
            ),
            7
        );
        layer.nodes[0].on = false;
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 0,
                    stand_in: None,
                },
            ),
            1
        );
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 4,
                    stand_in: None,
                },
            ),
            5
        );
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 4,
                    stand_in: Some(9),
                },
            ),
            9
        );
    }

    #[test]
    fn curves_badge_differences_and_reset_cover_soft_clip_and_handles() {
        use super::super::model::curves_reset;
        use vidcut_edit::request::CurveMode;
        use vidcut_project::model::SoftClip;

        let base = Corrector::default();
        let mut with_sc = base.clone();
        with_sc.soft_clip.high_soft = [1.0, 0.0, 0.0];
        assert_eq!(corrector_badges(&with_sc), (false, false, false, true));
        let diff_sc = differences(&base, &with_sc);
        assert_eq!(diff_sc.len(), 1);
        assert_eq!(diff_sc["soft_clip_high_soft"], json!([1.0, 0.0, 0.0]));

        let mut with_handles = base.clone();
        with_handles.curve_handles[0] = vec![[[0.0, 0.0], [0.2, 0.5]], [[-0.2, -0.2], [0.0, 0.0]]];
        assert_eq!(corrector_badges(&with_handles), (false, false, false, true));
        let diff_h = differences(&base, &with_handles);
        assert_eq!(diff_h.len(), 1);
        assert!(diff_h.contains_key("curve_handles"));

        let mut both = with_sc;
        both.curve_handles = with_handles.curve_handles;
        let cleared = curves_reset(CurveMode::Custom)
            .into_iter()
            .fold(both, |g, c| changed_corrector(g, c.field, c.value));
        assert_eq!(cleared.soft_clip, SoftClip::default());
        assert_eq!(cleared.curve_handles, base.curve_handles);
    }

    #[test]
    fn graded_is_stale_on_landing_timeout_node_or_keyframe_change() {
        use super::super::model::{Graded, LANDING};
        use super::super::palettes::graded_is_stale;
        use std::time::{Duration, Instant};
        use vidcut_edit::ops::grade::GradeOf;
        use vidcut_project::model::{GradeKey, GradeKeyKind, KeyInput, KeyOutput};

        let mut stored = Grade::usual([1920.0, 1080.0]);
        stored.node_mut(1).unwrap().keys.push(GradeKey {
            frame: 10,
            kind: GradeKeyKind::Static,
            start: 0,
            end: 0,
            values: Corrector::default(),
            key: KeyOutput::default(),
            key_input: KeyInput::default(),
            qualifier: Qualifier::default(),
            mix: Vec::new(),
            edl: false,
        });
        let mut edited = stored.clone();
        if let GradeTool::Corrector(c) = &mut edited.node_mut(1).unwrap().tool {
            c.contrast = 1.3;
        }
        let of = GradeOf::Clip("c1".into(), 1);
        let t0 = Instant::now();
        let mut held = Graded {
            of: of.clone(),
            node: 1,
            frame: 0,
            at: 0,
            grade: edited,
            sent: None,
        };
        assert!(!graded_is_stale(&held, &of, &stored, Some(1), 5, t0));
        assert!(graded_is_stale(&held, &of, &stored, Some(1), 10, t0));
        assert!(graded_is_stale(&held, &of, &stored, Some(2), 0, t0));
        assert!(graded_is_stale(
            &held,
            &GradeOf::Timeline,
            &stored,
            Some(1),
            0,
            t0
        ));
        held.sent = Some(t0);
        assert!(!graded_is_stale(&held, &of, &stored, Some(1), 0, t0));
        assert!(graded_is_stale(
            &held,
            &of,
            &stored,
            Some(1),
            0,
            t0 + LANDING + Duration::from_millis(1)
        ));
        assert!(graded_is_stale(&held, &of, &held.grade, Some(1), 0, t0));
    }

    #[test]
    fn corrector_with_effect_shows_fx_badge() {
        use super::super::model::badges;
        use vidcut_project::model::EffectType;

        let mut node = GradeNode::corrector(None, [0.0, 0.0], [1920.0, 1080.0]);
        assert!(!badges(&node).iter().any(|b| b.icon == "fx"));
        node.effect = Some(EffectType::GaussianBlur.made());
        let found = badges(&node);
        let fx = found.iter().find(|b| b.icon == "fx").expect("fx badge");
        assert_eq!(fx.tip, "Gaussian Blur");
    }
}
