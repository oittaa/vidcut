#[cfg(test)]
mod suite {
    use eframe::egui;
    use std::sync::Arc;
    use std::time::Duration;

    use super::super::edit_points::{Side, nearest_edit, repaint_in};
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
}
