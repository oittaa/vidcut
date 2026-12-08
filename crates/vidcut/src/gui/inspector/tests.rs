#[cfg(test)]
mod suite {
    use serde_json::json;
    use vidcut_core::model::EffectType;
    use vidcut_core::model::EffectValue;

    use vidcut_core::model::Picture;

    use super::super::fields::{Field, Shape, effect_param, effect_put, effect_usual};

    #[test]
    fn effect_put_clamps_glow_spread_to_slider_range() {
        let glow = EffectType::Glow.made();
        let after = effect_put(&glow, (EffectValue::Spread, 0), 5.0);
        assert_eq!(
            effect_param(&after, EffectValue::Spread),
            ("spread".into(), json!(3.0))
        );
    }

    #[test]
    fn effect_param_packs_channel_array_after_single_channel_edit() {
        let blur = EffectType::GaussianBlur.made();
        let after = effect_put(&blur, (EffectValue::HorizontalGreen, 0), 1.5);
        assert_eq!(
            effect_param(&after, EffectValue::HorizontalGreen),
            ("horizontal_channels".into(), json!([1.0, 1.5, 1.0, 1.0]))
        );
    }

    #[test]
    fn effect_put_updates_one_axis_of_pair_without_losing_other() {
        let vignette = EffectType::Vignette.made();
        let after = effect_put(&vignette, (EffectValue::Center, 1), 0.25);
        assert_eq!(
            effect_param(&after, EffectValue::Center),
            ("center".into(), json!([0.5, 0.25]))
        );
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

        let is_audio = |id: &str| id.starts_with('A');
        let mut seen = Vec::new();
        assert_eq!(
            next_audio_track(Some("A1".into()), &["A1".into()], &mut seen, is_audio),
            Some("A1".into())
        );
        assert_eq!(seen, vec!["A1"]);
        assert_eq!(
            next_audio_track(None, &["A1".into()], &mut seen, is_audio),
            None
        );
        assert_eq!(
            next_audio_track(Some("A1".into()), &["A1".into()], &mut seen, is_audio),
            Some("A1".into())
        );
        assert_eq!(
            next_audio_track(None, &["B1".into()], &mut seen, is_audio),
            None
        );
        assert_eq!(seen, vec!["B1"]);
        assert_eq!(
            next_audio_track(None, &["A1".into(), "A2".into()], &mut seen, is_audio),
            Some("A2".into())
        );
        assert_eq!(
            next_audio_track(None, &["A1".into()], &mut seen, is_audio),
            Some("A1".into())
        );
    }

    #[test]
    fn audio_group_mark_combines_volume_and_pan_keys() {
        use super::super::controls::{Sound, audio_group_mark};
        use vidcut_core::model::{Clip, Project, Settings, Track, TrackKind};

        let mut p = Project::new(Settings::default());
        let mut track = Track::new("A1", TrackKind::Audio);
        let c: Clip = serde_json::from_value(json!({
            "id": "c1",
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
        p.tracks.push(track);
        let sound = Sound {
            id: "c1".into(),
            stored: 0.0,
            gain: 0.0,
            muted: false,
            keyed: true,
            pan: 0.0,
            pan_on: true,
            pan_keyed: true,
        };
        let at10 = audio_group_mark(&p, 10, std::slice::from_ref(&sound)).unwrap();
        assert!((at10.on, at10.prev, at10.next) == (true, false, true));
        let at20 = audio_group_mark(&p, 20, std::slice::from_ref(&sound)).unwrap();
        assert!((at20.on, at20.prev, at20.next) == (false, true, true));
        let at30 = audio_group_mark(&p, 30, std::slice::from_ref(&sound)).unwrap();
        assert!((at30.on, at30.prev, at30.next) == (true, true, false));
        assert!(audio_group_mark(&p, 20, &[sound.clone(), sound]).is_none());
    }
}
