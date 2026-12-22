use serde::Deserialize;
use serde_json::{Value, json};

use crate::test_support::{self, Fixture};
use vidcut_commands::IndexFilter;
use vidcut_edit::ops::markers_pdf::{ThumbRgb, render};
use vidcut_project::lookup::index::MarkerRow;
use vidcut_project::lookup::tracks::{denoise_latency_samples, track_latency_samples};
use vidcut_project::model::{
    AudioInfo, BusOrTrack, ClipId, Insert, MediaInfo, NextIds, NoiseReduction, TrackKind,
};
use vidcut_project::time::Rational;
use vidcut_settings::preferences::{IndexColumn, IndexColumnLayout, Preferences};

fn req(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

fn wav_info(secs: f64) -> MediaInfo {
    MediaInfo {
        format: "wav".into(),
        duration: secs,
        start_time: 0.0,
        video: None,
        audio: vec![AudioInfo {
            index: 0,
            codec: "pcm_s16le".into(),
            sample_rate: 48_000,
            channels: 2,
            tracks: Default::default(),
            first_pts: 0.0,
            duration: secs,
        }],
        timecode: None,
    }
}

#[test]
fn edit_index_orders_by_record_in_then_video_before_audio_with_three_digit_numbers() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, false)]);
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m1", "range": "0f..47f", "at": "0f", "track": "V1", "video_only": true }),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m2", "range": "0f..23f", "at": "0f", "track": "V2" }),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m1", "range": "0f..23f", "at": "0f", "track": "A1", "audio_only": true }),
    ));
    let rows = vidcut_edit::ops::index::rows(
        f.editor.project(),
        &f.sheet(),
        &IndexFilter::All,
        &[],
        &|_| true,
    );
    let summary: Vec<(String, String)> = rows
        .iter()
        .map(|r| (r.cell(IndexColumn::Number), r.track.clone()))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("001".into(), "V1".into()),
            ("002".into(), "V2".into()),
            ("003".into(), "A1".into()),
        ]
    );
}

#[test]
fn edit_index_transition_uses_record_tc_and_sorts_before_second_clip() {
    let mut f = Fixture::new(&[(10.0, false)]);
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m1", "range": "24f..72f", "at": "0f", "track": "V1" }),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m1", "range": "72f..120f", "at": "48f", "track": "V1" }),
    ));
    f.ok(req(
        "edit.dissolve",
        json!({ "at": "48f", "track": "V1", "length": "24f" }),
    ));
    let rows = vidcut_edit::ops::index::rows(
        f.editor.project(),
        &f.sheet(),
        &IndexFilter::All,
        &[],
        &|_| true,
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].cell(IndexColumn::Number), "001");
    assert_eq!(rows[0].kind, "C");
    assert_eq!(rows[1].cell(IndexColumn::Number), "002");
    assert_eq!(rows[1].track, "V1");
    assert_eq!(rows[1].kind, "D");
    assert_eq!(rows[1].frames, Some(24));
    assert_eq!(rows[1].source_in, rows[1].record_in);
    assert_eq!(rows[1].source_out, rows[1].record_out);
    assert_eq!(rows[1].source_start, "");
    assert_eq!(rows[1].source_end, "");
    assert_eq!(rows[1].source_duration, "");
    assert_eq!(rows[1].codec, "");
    assert_eq!(rows[1].source_fps, "0.000");
    assert_eq!(rows[1].resolution, "");
    assert_eq!(rows[2].cell(IndexColumn::Number), "003");
    assert_eq!(rows[2].kind, "C");
}

#[test]
fn edit_index_generator_and_title_use_record_tc_and_zero_source_fps() {
    let mut f = Fixture::new(&[]);
    f.ok(req(
        "generators.add",
        json!({ "kind": "solid_color", "at": "0f", "duration": "24f", "track": "V1" }),
    ));
    f.ok(req(
        "titles.add",
        json!({ "text": "Intro", "at": "24f", "duration": "24f", "track": "V1" }),
    ));
    let rows = vidcut_edit::ops::index::rows(
        f.editor.project(),
        &f.sheet(),
        &IndexFilter::All,
        &[],
        &|_| true,
    );
    assert_eq!(rows.len(), 2);
    for r in &rows {
        assert_eq!(r.kind, "C");
        assert_eq!(r.frames, None);
        assert_eq!(r.source_in, r.record_in);
        assert_eq!(r.source_out, r.record_out);
        assert_eq!(r.source_start, "");
        assert_eq!(r.source_end, "");
        assert_eq!(r.source_duration, "");
        assert_eq!(r.codec, "");
        assert_eq!(r.source_fps, "0.000");
        assert_eq!(r.resolution, "");
    }
}

#[test]
fn edit_index_audio_rows_show_av_video_codec_and_wav_timeline_fps() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let dir = tempfile::tempdir().unwrap();
    let wav_path = dir.path().join("tone.wav");
    std::fs::write(&wav_path, b"wav").unwrap();
    f.env.files.insert(wav_path.clone(), wav_info(4.0));
    f.ok(req("media.add", json!({ "paths": [wav_path] })));
    f.ok(req(
        "media.flags.add",
        json!({ "media": "m1", "color": "blue" }),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m1", "range": "0f..25f", "at": "0f", "track": "A1", "audio_only": true }),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m2", "range": "0f..25f", "at": "25f", "track": "A1" }),
    ));
    let rows = vidcut_edit::ops::index::rows(
        f.editor.project(),
        &f.sheet(),
        &IndexFilter::Audio,
        &[],
        &|_| true,
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].codec, "H.264");
    assert_eq!(rows[0].resolution, "");
    assert_eq!(rows[0].color, "blue");
    assert_eq!(rows[1].codec, "");
    assert_eq!(rows[1].resolution, "");
    assert_eq!(rows[1].source_fps, "25.000");
}

#[test]
fn edit_index_show_flags_filters_all_and_by_color() {
    let mut f = Fixture::new(&[(4.0, false), (4.0, false), (4.0, false)]);
    f.append("m1", 0, 25);
    f.append("m2", 0, 25);
    f.append("m3", 0, 25);
    f.ok(req(
        "media.flags.add",
        json!({ "media": "m1", "color": "blue" }),
    ));
    f.ok(req(
        "media.flags.add",
        json!({ "media": "m2", "color": "red" }),
    ));
    let all = vidcut_edit::ops::index::rows(
        f.editor.project(),
        &f.sheet(),
        &IndexFilter::Flags { color: None },
        &[],
        &|_| true,
    );
    let red = vidcut_edit::ops::index::rows(
        f.editor.project(),
        &f.sheet(),
        &IndexFilter::Flags {
            color: Some("red".into()),
        },
        &[],
        &|_| true,
    );
    assert_eq!(all.iter().map(|r| r.number).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(red.iter().map(|r| r.number).collect::<Vec<_>>(), vec![2]);
}

#[test]
fn edit_index_marker_keywords_lists_unique_clip_and_timeline_keywords() {
    let mut f = Fixture::new(&[(4.0, false)]);
    f.append("m1", 0, 50);
    f.ok(req(
        "markers.add",
        json!({ "clip": "c1", "at": "10f", "keywords": ["vfx", "review"] }),
    ));
    f.ok(req(
        "markers.add",
        json!({ "at": "20f", "keywords": ["review", "audio"] }),
    ));
    let rows = vidcut_edit::ops::index::rows(
        f.editor.project(),
        &f.sheet(),
        &IndexFilter::All,
        &[],
        &|_| true,
    );
    assert_eq!(
        rows[0].cell(IndexColumn::MarkerKeywords),
        "vfx, review, audio"
    );
}

#[test]
fn timeline_index_layout_selects_saved_columns_for_export() {
    let mut f = Fixture::new(&[(4.0, false)]);
    f.append("m1", 0, 25);
    f.env.index_layouts.insert(
        "compact".into(),
        IndexColumnLayout {
            columns: vec![IndexColumn::Number, IndexColumn::Track, IndexColumn::Name],
            widths: vec![38.0, 34.0, 160.0],
        },
    );
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("index.csv");
    f.ok(req(
        "timeline.index",
        json!({ "layout": "compact", "out": out }),
    ));
    let csv = std::fs::read_to_string(&out).unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[0], "#,V,Name");
    assert_eq!(lines[1], "001,V1,1.mp4");
}

#[test]
fn track_move_reorders_video_tracks_while_keeping_fixed_ids() {
    let mut f = Fixture::new(&[(4.0, false), (4.0, false)]);
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m1", "range": "0f..25f", "at": "0f", "track": "V1" }),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m2", "range": "0f..25f", "at": "0f", "track": "V2" }),
    ));
    f.ok(req("track.move", json!({ "track": "V1", "to": "V2" })));
    assert_eq!(
        test_support::track(f.editor.project(), &f.sheet(), "V1")
            .unwrap()
            .clips[0]
            .media(),
        Some(f.editor.project().media.iter().nth(1).unwrap().id)
    );
    assert_eq!(
        test_support::track(f.editor.project(), &f.sheet(), "V2")
            .unwrap()
            .clips[0]
            .media(),
        Some(f.editor.project().media.iter().next().unwrap().id)
    );
}

#[test]
fn track_move_reorders_audio_tracks_and_remaps_duck_and_monitor() {
    let mut f = Fixture::new(&[(4.0, true), (4.0, true)]);
    f.ok(req("track.add", json!({ "kind": "audio" })));
    f.ok(req("track.add", json!({ "kind": "audio" })));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m1", "range": "0f..25f", "at": "0f", "track": "A1", "audio_only": true }),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m2", "range": "0f..25f", "at": "0f", "track": "A2", "audio_only": true }),
    ));
    f.ok(req(
        "track.set",
        json!({ "track": "A1", "monitor": true, "duck": { "detect": "level", "sources": ["A2"] } }),
    ));
    f.ok(req("timeline.set", json!({ "monitor": "A1" })));
    f.ok(req("track.move", json!({ "track": "A1", "to": "A2" })));
    assert_eq!(
        test_support::track(f.editor.project(), &f.sheet(), "A1")
            .unwrap()
            .clips[0]
            .media(),
        Some(f.editor.project().media.iter().nth(1).unwrap().id)
    );
    assert_eq!(
        test_support::track(f.editor.project(), &f.sheet(), "A2")
            .unwrap()
            .clips[0]
            .media(),
        Some(f.editor.project().media.iter().next().unwrap().id)
    );
    let p = f.editor.project();
    let tracks = p.tracks(&f.sheet());
    let duck = test_support::track(p, &f.sheet(), "A2")
        .unwrap()
        .duck
        .clone()
        .unwrap();
    assert_eq!(tracks.write_duck(&duck).sources, vec!["A1".to_string()]);
    let monitor = p.monitor_track(&f.sheet()).and_then(|m| tracks.place_of(m));
    assert_eq!(monitor.as_deref(), Some("A2"));
}

#[test]
fn track_set_monitor_and_adc_apply_to_audio_tracks_and_reject_video() {
    let mut f = Fixture::new(&[]);
    f.ok(req("track.add", json!({ "kind": "audio" })));
    f.ok(req(
        "track.set",
        json!({ "track": "A1", "monitor": true, "adc": false }),
    ));
    let listed = f.ok(req("track.list", json!({})));
    let a1 = listed
        .result
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "A1")
        .unwrap();
    assert_eq!(a1["monitor"], true);
    assert_eq!(a1["adc"], false);
    assert_eq!(a1["adc_latency"], 0);
    f.err(req("track.set", json!({ "track": "V1", "monitor": true })));
    f.err(req("track.set", json!({ "track": "V1", "adc": false })));
}

#[test]
fn monitor_track_gates_timeline_monitor_and_routes_plan_audio() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 25);
    f.err(req("timeline.set", json!({ "monitor": "A1" })));
    f.ok(req("track.set", json!({ "track": "A1", "monitor": true })));
    f.ok(req("timeline.set", json!({ "monitor": "A1" })));
    let p = f.editor.project();
    let monitor = (p.monitor_track(&f.sheet())).and_then(|m| p.tracks(&f.sheet()).place_of(m));
    assert_eq!(monitor.as_deref(), Some("A1"));
    let a1 = test_support::track(p, &f.sheet(), "A1").unwrap().id;
    let plan = vidcut_plan::render::flatten(p, &f.sheet(), 0, 25).unwrap();
    assert!(plan.buses.iter().any(|b| b.id == BusOrTrack::Track(a1)));
    f.ok(req("track.set", json!({ "track": "A1", "monitor": false })));
    assert_eq!(f.editor.project().monitor_track(&f.sheet()), None);
}

#[test]
fn track_latency_samples_sums_enabled_noise_reduction_inserts() {
    let mut t = vidcut_project::model::Track::new(NextIds::first().alloc_track(), TrackKind::Audio);
    let active = NoiseReduction {
        on: true,
        threshold_db: 12.0,
        attack_ms: 100.0,
        sensitivity_db: 6.0,
        ratio: 2.0,
        frequency_smoothing: 50.0,
        time_smoothing: true,
        dry_wet: 100.0,
        level_db: 0.0,
    };
    let bypassed = NoiseReduction {
        on: false,
        ..active
    };
    t.inserts = vec![
        Insert::NoiseReduction(active),
        Insert::NoiseReduction(bypassed),
    ];
    assert_eq!(
        track_latency_samples(&t, 48_000),
        denoise_latency_samples(48_000)
    );
    t.effects_in = false;
    assert_eq!(track_latency_samples(&t, 48_000), 0);
}

#[test]
fn clip_marker_add_list_filter_and_split_partition() {
    let mut f = Fixture::new(&[(4.0, false)]);
    f.append("m1", 0, 50);
    f.ok(req(
        "markers.add",
        json!({
            "clip": "c1",
            "at": "10f",
            "name": "Beat",
            "color": "green",
            "keywords": ["music", "beat"],
        }),
    ));
    f.ok(req(
        "markers.add",
        json!({ "clip": "c1", "at": "35f", "name": "End", "color": "red" }),
    ));
    let listed = f.ok(req(
        "markers.list",
        json!({ "all": true, "color": "green" }),
    ));
    let rows = listed.result.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "Beat");
    assert_eq!(rows[0]["track"], "V1");
    assert_eq!(rows[0]["clip"], "c1");
    assert_eq!(rows[0]["keywords"], json!(["music", "beat"]));
    f.ok(req("edit.split", json!({ "at": "20f" })));
    let clips = &test_support::track(f.editor.project(), &f.sheet(), "V1")
        .unwrap()
        .clips;
    assert_eq!(clips[0].markers.len(), 1);
    assert_eq!(clips[0].markers[0].name, "Beat");
    assert_eq!(clips[1].markers.len(), 1);
    assert_eq!(clips[1].markers[0].name, "End");
}

#[test]
fn markers_export_writes_valid_pdf_with_report_sections_and_rows() {
    let mut f = Fixture::new(&[(4.0, false)]);
    f.append("m1", 0, 50);
    f.ok(req(
        "markers.add",
        json!({
            "at": "5f",
            "duration": "10f",
            "name": "Intro",
            "color": "blue",
            "note": "Check exposure",
            "keywords": ["grade"],
        }),
    ));
    f.ok(req(
        "markers.add",
        json!({
            "clip": "c1",
            "at": "20f",
            "duration": "5f",
            "name": "Cut",
            "color": "red",
        }),
    ));
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("report.pdf");
    let res = f.ok(req("markers.export", json!({ "out": out, "clips": true })));
    assert_eq!(res.result["markers"], 2);
    let bytes = std::fs::read(&out).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.starts_with("%PDF-1.4\n"));
    assert!(text.ends_with("%%EOF\n"));
    for needle in [
        "MARKERS REPORT",
        "TIMELINE NAME",
        "REPORT CREATED",
        "FPS",
        "MARKERS",
        "DURATION",
        "Blue \\(1\\)",
        "Red \\(1\\)",
        "(Intro)",
        "(Cut)",
        "(10f)",
        "(5f)",
        "(V1)",
        "(Check exposure)",
        "(grade)",
    ] {
        assert!(text.contains(needle), "missing {needle}");
    }
}

#[test]
fn markers_pdf_embeds_compressed_rgb_thumbnail_and_paginates_many_rows() {
    let mut p = vidcut_project::model::Project::new(vidcut_project::model::Settings {
        fps: Rational::new(24, 1).unwrap(),
        ..Default::default()
    });
    let tl = p.new_timeline("Reel 1".into(), String::new());
    p.add_timeline(tl);
    let rows: Vec<MarkerRow> = (1..=14)
        .map(|n| MarkerRow {
            number: n,
            id: p.alloc_marker_id(),
            name: format!("Marker {n}"),
            color: "blue".into(),
            note: String::new(),
            keywords: Vec::new(),
            at: (n as i64) * 10,
            end: (n as i64) * 10 + 1,
            duration: 1,
            start_tc: "01:00:00:00".into(),
            end_tc: "01:00:00:01".into(),
            duration_tc: "00:00:00:01".into(),
            track: None,
            clip: None,
            media: None,
            source_frame: None,
        })
        .collect();
    let thumbs = vec![Some(ThumbRgb {
        width: 4,
        height: 4,
        rgb: vec![128u8; 4 * 4 * 3],
    })];
    let bytes = render(
        &p,
        &p.open_sheet(),
        "Demo Project",
        &rows,
        &thumbs,
        1_700_000_000_000,
    );
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode"));
    assert!(text.contains("/Count 2"));
    assert!(text.contains("(Page 1 of 2)"));
    assert!(text.contains("(Page 2 of 2)"));
}

#[test]
fn preferences_check_rejects_empty_index_column_layout() {
    let mut bad = Preferences::default();
    bad.index_layouts.insert(
        "empty".into(),
        IndexColumnLayout {
            columns: vec![],
            widths: vec![],
        },
    );
    assert!(bad.check().is_err());
}

#[test]
fn preferences_check_rejects_duplicate_columns_in_index_layout() {
    let mut bad = Preferences::default();
    bad.index_layouts.insert(
        "dup".into(),
        IndexColumnLayout {
            columns: vec![IndexColumn::Number, IndexColumn::Number],
            widths: vec![38.0, 38.0],
        },
    );
    assert!(bad.check().is_err());
}

#[test]
fn preferences_check_rejects_mismatched_widths_in_index_layout() {
    let mut bad = Preferences::default();
    bad.index_layouts.insert(
        "mismatch".into(),
        IndexColumnLayout {
            columns: vec![IndexColumn::Number],
            widths: vec![38.0, 40.0],
        },
    );
    assert!(bad.check().is_err());
}

#[test]
fn preferences_check_rejects_unknown_active_index_layout() {
    let bad = Preferences {
        index_layout: Some("missing".into()),
        ..Default::default()
    };
    assert!(bad.check().is_err());
}

#[test]
fn preferences_check_accepts_20_to_2000_column_widths() {
    let mut ok = Preferences::default();
    ok.index_layouts.insert(
        "narrow".into(),
        IndexColumnLayout {
            columns: vec![IndexColumn::Number, IndexColumn::Name],
            widths: vec![20.0, 2000.0],
        },
    );
    assert!(ok.check().is_ok());
    let mut low = Preferences::default();
    low.index_layouts.insert(
        "low".into(),
        IndexColumnLayout {
            columns: vec![IndexColumn::Number],
            widths: vec![19.5],
        },
    );
    assert!(low.check().is_err());
    let mut high = Preferences::default();
    high.index_layouts.insert(
        "high".into(),
        IndexColumnLayout {
            columns: vec![IndexColumn::Number],
            widths: vec![2001.0],
        },
    );
    assert!(high.check().is_err());
}

#[test]
fn insert_at_remaps_timeline_monitor_without_violations() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("track.add", json!({ "kind": "audio", "count": 2 })));
    f.ok(req("track.set", json!({ "track": "A2", "monitor": true })));
    f.ok(req("timeline.set", json!({ "monitor": "A2" })));
    let mut p = f.editor.project().clone();
    let a2_idx = test_support::track_index(&p, &p.open_sheet(), "A2").unwrap();
    let p_sheet = &p.open_sheet();
    let inserted = vidcut_edit::ops::insert_track_at(
        &mut p,
        p_sheet,
        vidcut_project::model::TrackKind::Audio,
        a2_idx,
    );
    assert_eq!(inserted, "A2");
    assert_eq!(
        p.timeline()
            .and_then(|tl| tl.sheet.tracks.write_strip(tl.monitor.as_ref()?)),
        Some("A3".into())
    );
    assert!(vidcut_edit::validate::violations(&p, &p.open_sheet()).is_empty());
}

#[test]
fn sound_plan_clears_monitored_track_so_other_track_is_heard() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("track.add", json!({ "kind": "audio" })));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m1", "range": "0f..40f", "at": "0f", "track": "A1", "audio_only": true }),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({ "media": "m1", "range": "0f..40f", "at": "0f", "track": "A2", "audio_only": true }),
    ));
    f.ok(req("track.set", json!({ "track": "A1", "monitor": true })));
    f.ok(req("timeline.set", json!({ "monitor": "A1" })));
    let a2 = test_support::track_id(f.editor.project(), &f.sheet(), "A2").unwrap();
    let spec =
        vidcut_edit::editor::sound_plan(f.editor.project(), &f.sheet(), 0, 40, &[a2]).unwrap();
    let plan = vidcut_plan::render::spec::build(f.editor.project(), &spec).unwrap();
    let has_source = plan.audio.iter().any(|lane| {
        lane.iter()
            .any(|p| matches!(p, vidcut_plan::render::AudioPiece::Source { .. }))
    });
    assert!(has_source);
}

#[test]
fn reverse_speed_clip_marker_maps_duration_and_splits_onto_matching_halves() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let c = f.append("m1", 0, 100);
    f.ok(req(
        "edit.change_speed",
        json!({ "clips": c, "speed": -1.0 }),
    ));
    f.ok(req(
        "markers.add",
        json!({ "clip": c, "at": "20f", "duration": "5f", "name": "Early" }),
    ));
    f.ok(req(
        "markers.add",
        json!({ "clip": c, "at": "70f", "duration": "5f", "name": "Late" }),
    ));
    let listed = f.ok(req("markers.list", json!({ "clip": c }))).result;
    let rows = listed.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["timeline_duration"], 5);
    assert_eq!(rows[1]["timeline_duration"], 5);
    f.ok(req("edit.split", json!({ "at": "50f" })));
    let left_names: Vec<&str> = f
        .editor
        .project()
        .tracks(&f.sheet())
        .at(0)
        .clips
        .at(0)
        .clip
        .markers
        .iter()
        .map(|k| k.name.as_str())
        .collect();
    let right_names: Vec<&str> = f
        .editor
        .project()
        .tracks(&f.sheet())
        .at(0)
        .clips
        .at(1)
        .clip
        .markers
        .iter()
        .map(|k| k.name.as_str())
        .collect();
    assert_eq!(left_names, vec!["Early"]);
    assert_eq!(right_names, vec!["Late"]);
}

#[test]
fn clip_marker_move_rejects_out_of_bounds_and_allows_in_bounds() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let c = ClipId::deserialize(
        &f.ok(req(
            "edit.overwrite",
            json!({ "media": "m1", "range": "0f..40f", "at": "20f", "track": "V1" }),
        ))
        .result["clip"],
    )
    .unwrap();
    let id = f
        .ok(req(
            "markers.add",
            json!({ "clip": c, "at": "30f", "name": "Inside" }),
        ))
        .result["marker"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        f.err(req("markers.move", json!({ "marker": id, "to": "10f" })))
            .message
            .contains("outside clip")
    );
    assert!(
        f.err(req("markers.move", json!({ "marker": id, "to": "60f" })))
            .message
            .contains("outside clip")
    );
    f.ok(req("markers.move", json!({ "marker": id, "to": "45f" })));
    let listed = f.ok(req("markers.list", json!({ "clip": c }))).result;
    assert_eq!(listed[0]["timeline_at"], 45);
}

#[test]
fn otio_round_trip_preserves_clip_markers_without_flattening() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let c = f.append("m1", 10, 60);
    f.ok(req(
        "markers.add",
        json!({ "at": "5f", "name": "Timeline" }),
    ));
    f.ok(req(
        "markers.add",
        json!({
            "clip": c,
            "at": "20f",
            "duration": "4f",
            "name": "ClipMark",
            "color": "red",
            "note": "Check sync",
            "keywords": ["audio"]
        }),
    ));
    let doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "Reel",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    f.ok(req(
        "timeline.import",
        json!({ "otio": doc, "mode": "replace" }),
    ));
    assert_eq!(f.editor.project().markers(&f.sheet()).len(), 1);
    assert_eq!(f.editor.project().markers(&f.sheet())[0].name, "Timeline");
    let vclip = &f.editor.project().tracks(&f.sheet()).at(0).clips[0];
    assert_eq!(vclip.markers.len(), 1);
    let cm = &vclip.markers[0];
    assert_eq!(cm.at, 30);
    assert_eq!(cm.duration, 4);
    assert_eq!(cm.name, "ClipMark");
    assert_eq!(cm.color, "red");
    assert_eq!(cm.note, "Check sync");
    assert_eq!(cm.keywords, vec!["audio"]);
}

#[test]
fn layered_clip_markers_add_list_and_validate_duplicate_ids() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req(
        "edit.append",
        json!({ "media": "m1", "range": "0f..40f" }),
    ));
    let mut p = f.editor.project().clone();
    let mut layered = p.tracks(&p.open_sheet()).at(1).clips.at(0).cloned();
    let layered_id = p.alloc_clip_id();
    layered.id = layered_id;
    p.tracks_mut(&p.open_sheet())
        .track_mut(1)
        .insert_layer(0, vec![layered]);
    let mut ed = vidcut_edit::Editor::new(p, Default::default());
    let run = |ed: &mut vidcut_edit::Editor, r: Value| {
        ed.apply(
            vidcut_json::envelope_from_json(r).unwrap(),
            &f.env.settings(),
            None,
            0,
            |_| Ok(()),
        )
        .unwrap()
    };
    let add_resp = run(
        &mut ed,
        req(
            "markers.add",
            json!({ "clip": layered_id, "at": "15f", "name": "LayerMark" }),
        ),
    );
    let id = vidcut_json::response_result_public_json(&add_resp)["marker"]
        .as_str()
        .unwrap()
        .to_string();
    let listed = vidcut_json::response_result_public_json(&run(
        &mut ed,
        req("markers.list", json!({ "clip": layered_id })),
    ));
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["name"], "LayerMark");
    assert!(vidcut_edit::validate::violations(ed.project(), &ed.project().open_sheet()).is_empty());
    let mut bad = ed.project().clone();
    let dup = bad.tracks(&bad.open_sheet()).at(1).row(1).unwrap()[0].markers[0].clone();
    bad.markers_mut(&bad.open_sheet()).push(dup);
    assert!(
        vidcut_edit::validate::violations(&bad, &bad.open_sheet())
            .iter()
            .any(|v| v.contains(&format!("duplicate id {id}")))
    );
}

#[test]
fn compound_track_edits_preserve_parent_timeline_monitor() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let c = f.append("m1", 0, 40);
    f.ok(req("track.set", json!({ "track": "A1", "monitor": true })));
    f.ok(req("timeline.set", json!({ "monitor": "A1" })));
    let cc = ClipId::deserialize(
        &f.ok(req("edit.compound", json!({ "clips": [c] }))).result["clips"][0],
    )
    .unwrap();
    f.ok(req("compound.open", json!({ "clip": cc })));
    f.ok(req("track.add", json!({ "kind": "audio" })));
    f.ok(req("track.move", json!({ "track": "A1", "to": "A2" })));
    assert_eq!(
        f.editor
            .project()
            .timeline()
            .and_then(|tl| tl.sheet.tracks.write_strip(tl.monitor.as_ref()?)),
        Some("A1".into())
    );
    f.ok(req("track.remove", json!({ "track": "A1", "force": true })));
    assert_eq!(
        f.editor
            .project()
            .timeline()
            .and_then(|tl| tl.sheet.tracks.write_strip(tl.monitor.as_ref()?)),
        Some("A1".into())
    );
    assert_eq!(
        f.err(req("track.set", json!({ "track": "A1", "monitor": false })))
            .message,
        "close the open compound clip first: monitoring is on the tracks of a timeline"
    );
    let mut cloned = f.editor.project().clone();
    let a1_idx = test_support::track_index(&cloned, &cloned.open_sheet(), "A1").unwrap();
    let cloned_sheet = &cloned.open_sheet();
    vidcut_edit::ops::insert_track_at(
        &mut cloned,
        cloned_sheet,
        vidcut_project::model::TrackKind::Audio,
        a1_idx,
    );
    assert_eq!(
        cloned
            .timeline()
            .and_then(|tl| tl.sheet.tracks.write_strip(tl.monitor.as_ref()?)),
        Some("A1".into())
    );
    assert!(vidcut_edit::validate::violations(&cloned, &cloned.open_sheet()).is_empty());
    f.ok(req("compound.close", json!({})));
    assert_eq!(
        f.editor
            .project()
            .timeline()
            .and_then(|tl| tl.sheet.tracks.write_strip(tl.monitor.as_ref()?)),
        Some("A1".into())
    );
}
