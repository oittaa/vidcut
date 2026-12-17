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
    use vidcut_project::model::Project;
    use vidcut_project::model::Track;

    use super::super::tools;

    use vidcut_project::model::{Clip, ClipAudio, ClipId, MediaId, NextIds, TrackKind};

    #[test]
    fn another_project_clears_what_the_timeline_held() {
        let mut t = TimelineView {
            scroll: 5.0,
            silence: Some(tools::SilenceDialog::new(vec![
                NextIds::first().alloc_clip(),
            ])),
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

    fn clip(
        id: ClipId,
        media: MediaId,
        start: i64,
        duration: i64,
        sound: bool,
    ) -> vidcut_project::model::Timed {
        vidcut_project::model::Timed {
            start,
            clip: Clip {
                id,
                source: vidcut_project::model::ClipSource::Media(media),
                duration,
                source_in: 0,
                phase: 0.0,
                video: false,
                audio: sound.then(|| ClipAudio::of(0)),
                enabled: true,
                name: None,
                effects: None,
                picture: None,
                speed: None,
                retime: vidcut_project::model::ClipRetime::Project,
                color: None,
                render_cache: vidcut_project::model::ClipCache::Auto,
                link: None,
                linked_at: None,
                color_group: None,
                versions: None,
                takes: None,
                camera_raw: None,
                rendered: false,
                grade_modified: None,
                sound_channels: Vec::new(),
                markers: Vec::new(),
            },
        }
    }

    #[test]
    fn the_nearest_audio_edit_is_that_of_the_nearest_cut_with_sound() {
        let mut ids = NextIds::first();
        let m = ids.alloc_media();
        let t = Track {
            clips: vec![
                clip(ids.alloc_clip(), m, 0, 68, true),
                clip(ids.alloc_clip(), m, 68, 52, false),
                clip(ids.alloc_clip(), m, 120, 60, false),
            ]
            .into(),
            ..Track::new(ids.alloc_track(), TrackKind::Audio)
        };
        let tracks = vidcut_project::model::Tracks::from(vec![t]);
        assert_eq!(nearest_edit(tracks.at(0), 110, Side::Audio), Some(68));
    }

    fn project_with_audio_clip() -> Arc<Project> {
        let mut p = Project::new(vidcut_project::model::Settings::default());
        let (c1, m1, t1) = (p.alloc_clip_id(), p.alloc_media_id(), p.alloc_track_id());
        *p.tracks_mut(&p.open_sheet()) = vec![Track {
            clips: vec![clip(c1, m1, 0, 100, true)].into(),
            ..Track::new(t1, TrackKind::Audio)
        }]
        .into();
        Arc::new(p)
    }

    #[test]
    fn drag_preview_cache_reuses_moved_project_when_move_fields_match() {
        let p = project_with_audio_clip();
        let c1 = p.tracks(&p.open_sheet()).at(0).clips[0].id;
        let mut cache = None;
        let mut a = Preview {
            gains: Some(gesture::Gains {
                clips: vec![(c1, -6.0)],
                y: Some(10.0),
                ..Default::default()
            }),
            snapped: Some(10),
            ..Preview::default()
        };
        let first = drag_moved_with(&p.open_sheet(), &mut cache, &p, &a).unwrap();
        a.snapped = Some(20);
        a.gains.as_mut().unwrap().y = Some(11.0);
        let second = drag_moved_with(&p.open_sheet(), &mut cache, &p, &a).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(
            second
                .clip(&second.open_sheet(), c1)
                .unwrap()
                .audio
                .as_ref()
                .unwrap()
                .gain_db,
            -6.0
        );
    }

    #[test]
    fn drag_preview_cache_recomputes_when_move_values_change() {
        let p = project_with_audio_clip();
        let c1 = p.tracks(&p.open_sheet()).at(0).clips[0].id;
        let mut cache = None;
        let a = Preview {
            gains: Some(gesture::Gains {
                clips: vec![(c1, -6.0)],
                ..Default::default()
            }),
            ..Preview::default()
        };
        let b = Preview {
            gains: Some(gesture::Gains {
                clips: vec![(c1, -12.0)],
                ..Default::default()
            }),
            ..Preview::default()
        };
        let first = drag_moved_with(&p.open_sheet(), &mut cache, &p, &a).unwrap();
        let second = drag_moved_with(&p.open_sheet(), &mut cache, &p, &b).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(
            second
                .clip(&second.open_sheet(), c1)
                .unwrap()
                .audio
                .as_ref()
                .unwrap()
                .gain_db,
            -12.0
        );
    }

    #[test]
    fn drag_preview_cache_recomputes_when_base_project_changes() {
        let p1 = project_with_audio_clip();
        let p2 = project_with_audio_clip();
        let c1 = p1.tracks(&p1.open_sheet()).at(0).clips[0].id;
        let mut cache = None;
        let pv = Preview {
            gains: Some(gesture::Gains {
                clips: vec![(c1, -3.0)],
                ..Default::default()
            }),
            ..Preview::default()
        };
        let first = drag_moved_with(&p1.open_sheet(), &mut cache, &p1, &pv).unwrap();
        let second = drag_moved_with(&p2.open_sheet(), &mut cache, &p2, &pv).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(drag_moved_with(&p2.open_sheet(), &mut cache, &p2, &Preview::default()).is_none());
        assert!(cache.is_none());
    }

    #[test]
    fn auto_select_filters_nearest_edit_and_edit_points() {
        let mut p = Project::new(vidcut_project::model::Settings::default());
        let m1 = p.alloc_media_id();
        let (c1, c2) = (p.alloc_clip_id(), p.alloc_clip_id());
        let (t1, t2) = (p.alloc_track_id(), p.alloc_track_id());
        let mut v1 = Track::new(t1, TrackKind::Video);
        v1.auto_select = false;
        v1.clips = vec![clip(c1, m1, 0, 100, false)].into();
        let mut v2 = Track::new(t2, TrackKind::Video);
        v2.clips = vec![clip(c2, m1, 30, 50, false)].into();
        *p.tracks_mut(&p.open_sheet()) = vec![v1, v2].into();
        assert_eq!(edit_points_on(&p, &p.open_sheet(), true), vec![0, 30, 80]);
        assert_eq!(edit_at_on(&p, &p.open_sheet(), 0, true), None);
        assert_eq!(
            nearest_edit_on(&p, &p.open_sheet(), 5, true),
            Some((
                30,
                EditSel {
                    at: 30,
                    side: Side::In,
                    track: TrackRef::of("V2").unwrap(),
                },
            ))
        );
        p.tracks_mut(&p.open_sheet()).head_mut(1).auto_select = false;
        assert_eq!(nearest_edit_on(&p, &p.open_sheet(), 5, true), None);
    }

    #[test]
    fn track_toggle_plan_handles_single_and_all_video_and_audio_tracks() {
        let mut p = Project::new(vidcut_project::model::Settings::default());
        let tracks = vec![
            Track::new(p.alloc_track_id(), TrackKind::Video),
            Track::new(p.alloc_track_id(), TrackKind::Video),
            Track::new(p.alloc_track_id(), TrackKind::Audio),
            Track::new(p.alloc_track_id(), TrackKind::Audio),
        ];
        *p.tracks_mut(&p.open_sheet()) = tracks.into();
        let (c, label) = track_toggle_plan(&p, &p.open_sheet(), TrackKind::Video, Some(1), true);
        assert_eq!(
            (c, label),
            (vec![("V1".into(), false)], "Auto Select V1".into())
        );
        let (c, _) = track_toggle_plan(&p, &p.open_sheet(), TrackKind::Video, Some(5), true);
        assert!(c.is_empty());
        let (c, label) = track_toggle_plan(&p, &p.open_sheet(), TrackKind::Video, None, true);
        assert_eq!(
            (c, label),
            (
                vec![("V1".into(), false), ("V2".into(), false)],
                "Auto Select Off for Video".into(),
            )
        );
        p.tracks_mut(&p.open_sheet()).head_mut(0).auto_select = false;
        let (c, label) = track_toggle_plan(&p, &p.open_sheet(), TrackKind::Video, None, true);
        assert_eq!(
            (c, label),
            (vec![("V1".into(), true)], "Auto Select On for Video".into())
        );
        let (c, label) = track_toggle_plan(&p, &p.open_sheet(), TrackKind::Audio, None, false);
        assert_eq!(
            (c, label),
            (
                vec![("A1".into(), true), ("A2".into(), true)],
                "Lock All Audio Tracks".into(),
            )
        );
        p.tracks_mut(&p.open_sheet()).head_mut(2).locked = true;
        p.tracks_mut(&p.open_sheet()).head_mut(3).locked = true;
        let (c, label) = track_toggle_plan(&p, &p.open_sheet(), TrackKind::Audio, None, false);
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
        use vidcut_commands::{OfflineCompare, ScrollbarMode};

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
        use vidcut_commands::WaveformStyle;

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
