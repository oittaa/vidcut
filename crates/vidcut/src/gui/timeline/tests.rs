#[cfg(test)]
mod suite {
    use eframe::egui;
    use std::sync::Arc;
    use std::time::Duration;

    use super::super::TrackRef;
    use super::super::dialogs::track_toggle_plan;
    use super::super::edit_points::{
        EditSel, Side, edit_at_on, edit_points_on, nearest_edit, nearest_edit_on, repaint_in,
    };
    use super::super::gesture;
    use super::super::gesture::Preview;
    use super::super::{TimelineView, drag_moved_with};
    use vidcut_core::model::Project;
    use vidcut_core::model::Track;

    use super::super::tools;

    use vidcut_core::model::{Clip, ClipAudio, TrackKind};

    #[test]
    fn another_project_clears_what_the_timeline_held() {
        let mut t = TimelineView {
            scroll: 5.0,
            silence: Some(tools::SilenceDialog::new(vec!["c1".into()])),
            ..TimelineView::default()
        };
        t.switch_project(Some("b.vidcut".into()));
        assert_eq!((t.scroll, t.silence.is_none()), (0.0, true));
    }

    #[test]
    fn another_project_keeps_the_way_the_timeline_works() {
        let mut t = TimelineView {
            fade_in_frames: true,
            ..TimelineView::default()
        };
        t.switch_project(Some("b.vidcut".into()));
        assert!(t.fade_in_frames);
    }

    #[test]
    fn a_repaint_in_16_ms_comes_in_16_ms() {
        let ctx = egui::Context::default();
        let pass = || {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                repaint_in(ui.ctx(), Duration::from_millis(16));
            });
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        let delays: Vec<Duration> = (0..3).map(|_| pass()).collect();
        assert_eq!(delays[2], Duration::from_millis(16), "{delays:?}");
    }

    fn clip(id: &str, start: i64, duration: i64, sound: bool) -> Clip {
        Clip {
            id: id.into(),
            media: "m1".into(),
            start,
            duration,
            source_in: 0,
            phase: 0.0,
            video: false,
            audio: sound.then(|| ClipAudio::of(0)),
            enabled: true,
            name: None,
            effects: None,
            generator: None,
            title: None,
            adjustment: false,
            picture: None,
            compound: None,
            speed: None,
            retime: vidcut_core::model::ClipRetime::Project,
            color: None,
            render_cache: vidcut_core::model::ClipCache::Auto,
            link: None,
            linked_at: None,
            color_group: None,
            angle: None,
            versions: None,
            takes: None,
            camera_raw: None,
            rendered: false,
            grade_modified: None,
            sound_channels: Vec::new(),
            markers: Vec::new(),
        }
    }

    #[test]
    fn the_nearest_audio_edit_is_that_of_the_nearest_cut_with_sound() {
        let t = Track {
            clips: vec![
                clip("c1", 0, 68, true),
                clip("c2", 68, 52, false),
                clip("c3", 120, 60, false),
            ]
            .into(),
            ..Track::new("A1", TrackKind::Audio)
        };
        assert_eq!(nearest_edit(&t, 110, Side::Audio), Some(68));
    }

    fn project_with_audio_clip() -> Arc<Project> {
        let mut p = Project::new(vidcut_core::model::Settings::default());
        p.tracks = vec![Track {
            clips: vec![clip("c1", 0, 100, true)].into(),
            ..Track::new("A1", TrackKind::Audio)
        }]
        .into();
        Arc::new(p)
    }

    #[test]
    fn drag_preview_cache_reuses_moved_project_when_move_fields_match() {
        let p = project_with_audio_clip();
        let mut cache = None;
        let mut a = Preview {
            gains: Some(gesture::Gains {
                clips: vec![("c1".into(), -6.0)],
                y: Some(10.0),
                ..Default::default()
            }),
            snapped: Some(10),
            ..Preview::default()
        };
        let first = drag_moved_with(&mut cache, &p, &a).unwrap();
        a.snapped = Some(20);
        a.gains.as_mut().unwrap().y = Some(11.0);
        let second = drag_moved_with(&mut cache, &p, &a).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(
            second.clip("c1").unwrap().audio.as_ref().unwrap().gain_db,
            -6.0
        );
    }

    #[test]
    fn drag_preview_cache_recomputes_when_move_values_change() {
        let p = project_with_audio_clip();
        let mut cache = None;
        let a = Preview {
            gains: Some(gesture::Gains {
                clips: vec![("c1".into(), -6.0)],
                ..Default::default()
            }),
            ..Preview::default()
        };
        let b = Preview {
            gains: Some(gesture::Gains {
                clips: vec![("c1".into(), -12.0)],
                ..Default::default()
            }),
            ..Preview::default()
        };
        let first = drag_moved_with(&mut cache, &p, &a).unwrap();
        let second = drag_moved_with(&mut cache, &p, &b).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(
            second.clip("c1").unwrap().audio.as_ref().unwrap().gain_db,
            -12.0
        );
    }

    #[test]
    fn drag_preview_cache_recomputes_when_base_project_changes() {
        let p1 = project_with_audio_clip();
        let p2 = project_with_audio_clip();
        let mut cache = None;
        let pv = Preview {
            gains: Some(gesture::Gains {
                clips: vec![("c1".into(), -3.0)],
                ..Default::default()
            }),
            ..Preview::default()
        };
        let first = drag_moved_with(&mut cache, &p1, &pv).unwrap();
        let second = drag_moved_with(&mut cache, &p2, &pv).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(drag_moved_with(&mut cache, &p2, &Preview::default()).is_none());
        assert!(cache.is_none());
    }

    #[test]
    fn drawn_cache_reuses_derived_maps_for_the_same_project_arc() {
        let p = project_with_audio_clip();
        let q = Arc::new((*p).clone());
        let mut view = TimelineView::default();
        let placed_a = view.placed_for(&p);
        let pool_a = view.pool_for(&p);
        let sync_a = view.sync_for(&p);
        assert!(Arc::ptr_eq(&placed_a, &view.placed_for(&p)));
        assert!(Arc::ptr_eq(&pool_a, &view.pool_for(&p)));
        assert!(Arc::ptr_eq(&sync_a, &view.sync_for(&p)));
        assert!(!Arc::ptr_eq(&pool_a, &view.pool_for(&q)));
    }

    #[test]
    fn auto_select_filters_nearest_edit_and_edit_points() {
        let mut p = Project::new(vidcut_core::model::Settings::default());
        let mut v1 = Track::new("V1", TrackKind::Video);
        v1.auto_select = false;
        v1.clips = vec![clip("c1", 0, 100, false)].into();
        let mut v2 = Track::new("V2", TrackKind::Video);
        v2.clips = vec![clip("c2", 30, 50, false)].into();
        p.tracks = vec![v1, v2].into();
        assert_eq!(edit_points_on(&p, true), vec![0, 30, 80]);
        assert_eq!(edit_at_on(&p, 0, true), None);
        assert_eq!(
            nearest_edit_on(&p, 5, true),
            Some((
                30,
                EditSel {
                    at: 30,
                    side: Side::In,
                    track: TrackRef::of("V2").unwrap(),
                },
            ))
        );
        p.tracks[1].auto_select = false;
        assert_eq!(nearest_edit_on(&p, 5, true), None);
    }

    #[test]
    fn track_toggle_plan_handles_single_and_all_video_and_audio_tracks() {
        let mut p = Project::new(vidcut_core::model::Settings::default());
        p.tracks = vec![
            Track::new("V1", TrackKind::Video),
            Track::new("V2", TrackKind::Video),
            Track::new("A1", TrackKind::Audio),
            Track::new("A2", TrackKind::Audio),
        ]
        .into();
        let (c, label) = track_toggle_plan(&p, TrackKind::Video, Some(1), true);
        assert_eq!(
            (c, label),
            (vec![("V1".into(), false)], "Auto Select V1".into())
        );
        let (c, _) = track_toggle_plan(&p, TrackKind::Video, Some(5), true);
        assert!(c.is_empty());
        let (c, label) = track_toggle_plan(&p, TrackKind::Video, None, true);
        assert_eq!(
            (c, label),
            (
                vec![("V1".into(), false), ("V2".into(), false)],
                "Auto Select Off for Video".into(),
            )
        );
        p.tracks[0].auto_select = false;
        let (c, label) = track_toggle_plan(&p, TrackKind::Video, None, true);
        assert_eq!(
            (c, label),
            (vec![("V1".into(), true)], "Auto Select On for Video".into())
        );
        let (c, label) = track_toggle_plan(&p, TrackKind::Audio, None, false);
        assert_eq!(
            (c, label),
            (
                vec![("A1".into(), true), ("A2".into(), true)],
                "Lock All Audio Tracks".into(),
            )
        );
        p.tracks[2].locked = true;
        p.tracks[3].locked = true;
        let (c, label) = track_toggle_plan(&p, TrackKind::Audio, None, false);
        assert_eq!(
            (c, label),
            (
                vec![("A1".into(), false), ("A2".into(), false)],
                "Unlock All Audio Tracks".into(),
            )
        );
    }

    #[test]
    fn timeline_options_round_trip_scrollbar_mode_and_offline_compare() {
        use super::super::Options;
        use vidcut_core::request::{OfflineCompare, ScrollbarMode};

        let opts = Options {
            scrollbar_mode: ScrollbarMode::Filmstrip,
            offline_compare: OfflineCompare::Difference,
            ..Options::default()
        };
        let raw = serde_json::to_string(&opts).unwrap();
        let back: Options = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.scrollbar_mode, ScrollbarMode::Filmstrip);
        assert_eq!(back.offline_compare, OfflineCompare::Difference);
    }

    #[test]
    fn timeline_options_default_and_round_trip_waveform_style() {
        use super::super::Options;
        use vidcut_core::request::WaveformStyle;

        assert_eq!(Options::default().waveform_style, WaveformStyle::Spectral);
        for style in WaveformStyle::ALL {
            let opts = Options {
                waveform_style: style,
                ..Options::default()
            };
            let raw = serde_json::to_string(&opts).unwrap();
            let back: Options = serde_json::from_str(&raw).unwrap();
            assert_eq!(back.waveform_style, style);
        }
    }

    #[test]
    fn band_fractions_split_single_and_mixed_bands() {
        use super::super::paint::band_fractions;

        assert_eq!(band_fractions([0.0, 0.0, 0.0]), None);
        assert_eq!(band_fractions([1.0, 0.0, 0.0]), Some((1.0, 1.0)));
        assert_eq!(band_fractions([0.0, 1.0, 0.0]), Some((0.0, 1.0)));
        assert_eq!(band_fractions([0.0, 0.0, 1.0]), Some((0.0, 0.0)));
        let (f_low, f_mid) = band_fractions([1.0, 1.0, 1.0]).unwrap();
        assert!((f_low - 1.0 / 4.05).abs() < 1e-6);
        assert!((f_mid - 2.25 / 4.05).abs() < 1e-6);
    }

    #[test]
    fn column_bounds_handle_tiny_rects_without_panicking() {
        use super::super::paint::column_bounds;
        use eframe::egui::{Rect, pos2};

        let tiny = Rect::from_min_max(pos2(0.0, 10.0), pos2(20.0, 11.0));
        let (top, bottom, anchor) = column_bounds(tiny, true, (-1.0, 1.0));
        assert!(top <= anchor && anchor <= bottom);
        let (rtop, rbot, ranch) = column_bounds(tiny, false, (-1.0, 1.0));
        assert_eq!((rtop, rbot, ranch), (11.0, 11.0, 11.0));
    }
}
