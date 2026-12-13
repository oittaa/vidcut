use super::*;
use std::collections::HashSet;

use serde_json::Value;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use vidcut_commands::{Envelope, Request, WindowCommand};
use vidcut_plan::render;
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::Project;
use vidcut_project::lru::Uncapped;
use vidcut_project::model::Title;
use vidcut_project::time::TimeContext;

use super::helpers::*;

#[test]
fn a_measured_edit_goes_on_to_the_project_it_was_asked_of() {
    let open = Some(PathBuf::from("a.vidcut"));
    assert!(still_open(open.clone(), open).is_ok());
}

#[test]
fn a_measured_edit_stops_when_another_project_opened() {
    let got = still_open(
        Some(PathBuf::from("a.vidcut")),
        Some(PathBuf::from("b.vidcut")),
    );
    assert_eq!(got.unwrap_err().code, vidcut_project::ErrorCode::Conflict);
}

#[test]
fn a_failed_duck_source_does_not_fail_the_others() {
    let good = Unmeasured {
        media: "good".into(),
        stream: 0,
        detect: vidcut_project::model::DuckDetect::Level,
    };
    let bad = Unmeasured {
        media: "bad".into(),
        stream: 0,
        detect: vidcut_project::model::DuckDetect::Level,
    };
    let mut measuring = HashSet::from([good.clone(), bad.clone()]);
    let mut failed = HashSet::new();
    let mut kept = Uncapped::new();
    let heard = apply_duck_heard(
        &mut measuring,
        &mut failed,
        &mut kept,
        vec![good, bad.clone()],
        Vec::new(),
        Some("no audio".into()),
        vec![bad.clone()],
    );
    assert_eq!(heard.notice.as_deref(), Some("no audio"));
    assert!(heard.refresh);
    assert!(measuring.is_empty());
    assert_eq!(failed, HashSet::from([bad]));
}

fn duck_entry(
    tag: &str,
) -> (
    crate::env::MeasureKey,
    vidcut_plan::render::ducking::Measured,
) {
    let path = PathBuf::from(tag);
    let key = (
        path.clone(),
        vidcut_project::fingerprint::origin(&path, 1, 0),
    );
    let value = vidcut_plan::render::ducking::Measured::Levels(Arc::new(
        vidcut_project::analysis::AudioLevels {
            per_second: 100,
            start: 0.0,
            peaks: vec![0.1],
        },
    ));
    (key, value)
}

#[test]
fn trim_duck_kept_evicts_oldest_inactive_entries_past_limit() {
    let mut measuring = HashSet::new();
    let mut failed = HashSet::new();
    let mut kept = Uncapped::new();
    let (k1, v1) = duck_entry("a");
    let (k2, v2) = duck_entry("b");
    let (k3, v3) = duck_entry("c");
    apply_duck_heard(
        &mut measuring,
        &mut failed,
        &mut kept,
        Vec::new(),
        vec![(k1.clone(), v1), (k2.clone(), v2), (k3.clone(), v3)],
        None,
        Vec::new(),
    );
    trim_duck_kept(&mut kept, &HashSet::from([k3.clone()]), 2);
    assert_eq!(kept.len(), 2);
    assert!(!kept.contains(&k1));
    assert!(kept.contains(&k2));
    assert!(kept.contains(&k3));
}

#[test]
fn trim_duck_kept_preserves_all_active_entries_above_limit() {
    let mut measuring = HashSet::new();
    let mut failed = HashSet::new();
    let mut kept = Uncapped::new();
    let (k1, v1) = duck_entry("a");
    let (k2, v2) = duck_entry("b");
    let (k3, v3) = duck_entry("c");
    apply_duck_heard(
        &mut measuring,
        &mut failed,
        &mut kept,
        Vec::new(),
        vec![(k1.clone(), v1), (k2.clone(), v2), (k3.clone(), v3)],
        None,
        Vec::new(),
    );
    let active = HashSet::from([k1.clone(), k2.clone(), k3.clone()]);
    trim_duck_kept(&mut kept, &active, 2);
    assert_eq!(kept.len(), 3);
    assert!(kept.contains(&k1));
    assert!(kept.contains(&k2));
    assert!(kept.contains(&k3));
}

#[test]
fn video_only_turns_audio_only_off() {
    assert_eq!(
        edit_only(false, true, Some(true), None).unwrap(),
        (true, false)
    );
}

#[test]
fn audio_only_turns_video_only_off() {
    assert_eq!(
        edit_only(true, false, None, Some(true)).unwrap(),
        (false, true)
    );
}

#[test]
fn both_on_in_one_request_is_refused() {
    assert_eq!(
        edit_only(false, false, Some(true), Some(true)),
        Err("video only and audio only cannot both be on")
    );
}

#[test]
fn a_ten_second_clip_plays_at_normal_speed() {
    assert_eq!(fast_review_rate(240, 24.0), 1.0);
}

#[test]
fn a_twenty_second_clip_plays_at_twice_normal_speed() {
    assert_eq!(fast_review_rate(480, 24.0), 2.0);
}

#[test]
fn a_long_clip_plays_at_most_at_eight_times() {
    assert_eq!(fast_review_rate(2400, 24.0), 8.0);
}

#[test]
fn an_empty_clip_plays_at_normal_speed() {
    assert_eq!(fast_review_rate(0, 24.0), 1.0);
}

#[test]
fn the_folder_notice_names_the_files_skipped() {
    let result = json!({
        "bin": "Shoot",
        "media": ["m1", "m2"],
        "skipped": [
            { "path": "/shoot/broken.mp4", "why": "Invalid data found when processing input" },
            { "path": "/shoot/notes.txt", "why": "not a media file" },
            { "path": "/shoot/Docs/readme.txt", "why": "not a media file" },
        ],
    });
    assert_eq!(
        folder_notice(&result),
        "Import Media Folder: 2 clips in bin Shoot; skipped 2 files that aren't media: \
         notes.txt, readme.txt; couldn't open broken.mp4 (Invalid data found when processing input)\n\
         /shoot/broken.mp4: Invalid data found when processing input\n\
         /shoot/notes.txt: not a media file\n\
         /shoot/Docs/readme.txt: not a media file"
    );
}

fn request(method: &str, params: Value) -> Request {
    let call = json!({"method": method, "params": params});
    Envelope::from_json(call).unwrap().request
}

#[test]
fn finding_scene_cuts_runs_long() {
    let r = request("edit.detect_scene_cuts", json!({"clips": "c1"}));
    assert!(runs_long(&r));
}

#[test]
fn a_split_does_not_run_long() {
    let r = request("edit.split", json!({"at": "10f"}));
    assert!(!runs_long(&r));
}

#[test]
fn time_words_binds_playhead_in_a_cue_reference() {
    let env = Envelope::from_json(json!({
        "method": "subtitles.time_words",
        "params": {"cues": "S1@playhead"}
    }))
    .unwrap();
    let ctx = TimeContext {
        fps: vidcut_project::time::Rational::new(25, 1).unwrap(),
        start_tc: 0,
        drop_frame: false,
        end: 250,
        mark_in: None,
        mark_out: None,
        playhead: Some(40),
    };
    let bound = bind_playhead(env, &ctx);
    assert_eq!(
        bound.request,
        request("subtitles.time_words", json!({"cues": "S1@40f"}))
    );
}

fn preview_test_project() -> Project {
    let mut p = Project::new(vidcut_project::model::Settings::default());
    for (id, path) in [("m1", "/media/a.mp4"), ("m2", "/media/b.mp4")] {
        let m: vidcut_project::model::Media = serde_json::from_value(json!({
            "id": id,
            "path": path,
            "name": id,
            "size": 100,
            "mtime_ns": 0,
            "info": {
                "format": "mp4",
                "duration": 10.0,
                "start_time": 0.0,
                "video": {
                    "codec": "h264",
                    "width": 1920,
                    "height": 1080,
                    "sar": [1, 1],
                    "pix_fmt": "yuv420p",
                    "fps": "24",
                    "vfr": false,
                    "first_pts": 0.0,
                    "duration": 10.0,
                    "rotation": 0,
                },
                "audio": [],
            },
        }))
        .unwrap();
        p.media.push(m);
    }
    for (id, media, start) in [("c1", "m1", 0), ("c2", "m2", 60), ("c3", "m1", 120)] {
        let c: vidcut_project::model::Clip = serde_json::from_value(json!({
            "id": id,
            "media": media,
            "start": start,
            "duration": 60,
            "source_in": 20,
            "video": true,
            "enabled": true,
        }))
        .unwrap();
        p.tracks.clips_mut(0).push(c);
    }
    p.next_id.clip = 4;
    p.tracks
        .head_mut(0)
        .transitions
        .push(vidcut_project::model::Transition {
            id: "x1".into(),
            from: Some("c1".into()),
            to: Some("c2".into()),
            before: 5,
            after: 5,
            otio: json!({"transition_type": "SMPTE_Dissolve"}).into(),
        });
    p
}

#[test]
fn preview_patch_matches_full_flatten_for_picture_title_and_free_title() {
    let mut p = preview_test_project();
    let title = Title::new("Hello");
    let (tid, _) =
        vidcut_edit::ops::titles::add(&mut p, None, 80, 20, &title, None, false).unwrap();
    let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
    let mut base = TimelineBase {
        prepared: p.clone(),
        plan,
        lanes,
    };
    let pic = vidcut_project::model::Picture {
        zoom: Some([1.4, 1.4]),
        ..Default::default()
    };
    let mut edited_title = p.clip(&tid).unwrap().title.clone().unwrap();
    edited_title.text = "World".into();
    let mut drop_title = edited_title.clone();
    drop_title.text = "Drop".into();
    let free = FreeTitle {
        title: drop_title,
        at: 10,
        fraction: 0.25,
        gap: false,
    };
    let patched = patch_preview_plan(
        &mut base,
        &[("c2".into(), pic.clone())],
        Some(&(tid.clone(), edited_title.clone())),
        Some(&free),
        |v, _| v,
    )
    .unwrap()
    .unwrap();
    assert_eq!(base.prepared, p);
    let mut full_p = p.clone();
    let (t, c) = full_p.find_clip("c2").unwrap();
    full_p.tracks.clip_mut(t, c).picture = Some(pic.into());
    let (t, c) = full_p.find_clip(&tid).unwrap();
    full_p.tracks.clip_mut(t, c).title = Some(edited_title);
    let len = vidcut_edit::ops::titles::default_length(&full_p);
    vidcut_edit::ops::titles::add(&mut full_p, None, free.at, len, &free.title, None, free.gap)
        .unwrap();
    let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
    assert_eq!(patched, full);
}

fn grade_following(frame: [f64; 2], clip: &str) -> vidcut_project::model::Grade {
    let mut g = vidcut_project::model::Grade::usual(frame);
    g.nodes[0].windows[0].on = true;
    g.nodes[0].windows[0].follow = Some(vidcut_project::model::PathFollow::new(
        clip.into(),
        "Tracker1".into(),
        1,
    ));
    g
}

#[test]
fn preview_patch_falls_back_when_render_cache_is_on() {
    let mut p = preview_test_project();
    p.settings.render_cache = vidcut_project::model::RenderCache::Smart;
    let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
    let mut base = TimelineBase {
        prepared: p.clone(),
        plan,
        lanes,
    };
    let pic = vidcut_project::model::Picture {
        zoom: Some([1.3, 1.3]),
        ..Default::default()
    };
    let patched =
        patch_preview_plan(&mut base, &[("c2".into(), pic)], None, None, |v, _| v).unwrap();
    assert!(patched.is_none());
    assert_eq!(base.prepared, p);
}

#[test]
fn preview_patch_sanitizes_unmade_magic_mask_in_free_picture() {
    let p = preview_test_project();
    let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
    let mut base = TimelineBase {
        prepared: p.clone(),
        plan,
        lanes,
    };
    let mut grade = vidcut_project::model::Grade::usual(p.frame_size());
    grade.nodes[0].magic_mask = Some(vidcut_project::model::MagicMask {
        clicks: Vec::new(),
        invert: false,
        quality: Default::default(),
        finesse: Default::default(),
        reference: None,
        tracked: None,
        current: None,
        maps: vec![vidcut_project::model::MaskMap {
            frame: 20,
            subject: 1,
            name: "missing-map-id".into(),
            from: None,
        }],
        strokes: Vec::new(),
    });
    let pic = vidcut_project::model::Picture {
        zoom: Some([1.2, 1.2]),
        grade: Some(grade),
        ..Default::default()
    };
    let patched = patch_preview_plan(
        &mut base,
        &[("c2".into(), pic.clone())],
        None,
        None,
        |v, _| v,
    )
    .unwrap()
    .unwrap();
    assert_eq!(base.prepared, p);
    let mut full_p = p.clone();
    let (t, c) = full_p.find_clip("c2").unwrap();
    full_p.tracks.clip_mut(t, c).picture = Some(pic.into());
    vidcut_core::editor::masks_made_only(&mut full_p);
    let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
    assert_eq!(patched, full);
}

#[test]
fn preview_patch_expands_for_transitive_follow_chain() {
    let mut p = preview_test_project();
    vidcut_edit::ops::comp::add(&mut p, "c1", vidcut_project::model::ToolType::Tracker, None)
        .unwrap();
    vidcut_edit::ops::comp::add(&mut p, "c2", vidcut_project::model::ToolType::Tracker, None)
        .unwrap();
    let (t2, i2) = p.find_clip("c2").unwrap();
    p.tracks.clip_mut(t2, i2).picture.as_mut().unwrap().follow = Some(
        vidcut_project::model::PathFollow::new("c1".into(), "Tracker1".into(), 1),
    );
    let (t3, i3) = p.find_clip("c3").unwrap();
    p.tracks.clip_mut(t3, i3).picture = Some(
        vidcut_project::model::Picture {
            follow: Some(vidcut_project::model::PathFollow::new(
                "c2".into(),
                "Tracker1".into(),
                1,
            )),
            ..Default::default()
        }
        .into(),
    );
    let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
    let mut base = TimelineBase {
        prepared: p.clone(),
        plan,
        lanes,
    };
    let mut dragged = p.clip("c1").unwrap().picture.as_deref().unwrap().clone();
    dragged.position = Some([200.0, 100.0]);
    let patched = patch_preview_plan(
        &mut base,
        &[("c1".into(), dragged.clone())],
        None,
        None,
        |v, _| v,
    )
    .unwrap()
    .unwrap();
    assert_eq!(base.prepared, p);
    assert_ne!(patched.video.last(), base.plan.video.last());
    let mut full_p = p.clone();
    let (t1, i1) = full_p.find_clip("c1").unwrap();
    full_p.tracks.clip_mut(t1, i1).picture = Some(dragged.into());
    let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
    assert_eq!(patched, full);
}

#[test]
fn preview_patch_falls_back_when_timeline_grade_follows_transitive_follower() {
    let mut p = preview_test_project();
    vidcut_edit::ops::comp::add(&mut p, "c1", vidcut_project::model::ToolType::Tracker, None)
        .unwrap();
    vidcut_edit::ops::comp::add(&mut p, "c2", vidcut_project::model::ToolType::Tracker, None)
        .unwrap();
    let (t2, i2) = p.find_clip("c2").unwrap();
    p.tracks.clip_mut(t2, i2).picture.as_mut().unwrap().follow = Some(
        vidcut_project::model::PathFollow::new("c1".into(), "Tracker1".into(), 1),
    );
    let frame = p.frame_size();
    let mut tl: vidcut_project::model::Timeline = serde_json::from_value(json!({
        "id": "t1",
        "name": "Timeline 1",
        "start_tc": 0,
        "tracks": []
    }))
    .unwrap();
    tl.grade = Some(grade_following(frame, "c2"));
    p.timelines.push(tl);
    p.recent = vec!["t1".into()];
    assert!(p.timeline_grade().is_some());
    let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
    let mut base = TimelineBase {
        prepared: p.clone(),
        plan,
        lanes,
    };
    let mut dragged = p.clip("c1").unwrap().picture.as_deref().unwrap().clone();
    dragged.position = Some([200.0, 100.0]);
    let patched =
        patch_preview_plan(&mut base, &[("c1".into(), dragged)], None, None, |v, _| v).unwrap();
    assert!(patched.is_none());
    assert_eq!(base.prepared, p);
}

#[test]
fn preview_patch_expands_for_color_group_window_follow() {
    let mut p = preview_test_project();
    vidcut_edit::ops::comp::add(&mut p, "c1", vidcut_project::model::ToolType::Tracker, None)
        .unwrap();
    let frame = p.frame_size();
    p.color_groups.push(vidcut_project::model::ColorGroup {
        id: "cg1".into(),
        name: "Group 1".into(),
        pre: Some(vidcut_project::model::Copied::new(
            grade_following(frame, "c1"),
            p.fps(),
        )),
        post: None,
        versions: None,
    });
    let (t3, i3) = p.find_clip("c3").unwrap();
    p.tracks.clip_mut(t3, i3).color_group = Some("cg1".into());
    let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
    let mut base = TimelineBase {
        prepared: p.clone(),
        plan,
        lanes,
    };
    let mut dragged = p.clip("c1").unwrap().picture.as_deref().unwrap().clone();
    dragged.position = Some([200.0, 100.0]);
    let patched = patch_preview_plan(
        &mut base,
        &[("c1".into(), dragged.clone())],
        None,
        None,
        |v, _| v,
    )
    .unwrap()
    .unwrap();
    assert_eq!(base.prepared, p);
    assert_ne!(patched.video.last(), base.plan.video.last());
    let mut full_p = p.clone();
    let (t1, i1) = full_p.find_clip("c1").unwrap();
    full_p.tracks.clip_mut(t1, i1).picture = Some(dragged.into());
    let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
    assert_eq!(patched, full);
}

#[test]
fn preview_patch_expands_for_one_sided_transition_cancelled_by_free_title() {
    let mut p = preview_test_project();
    let len = vidcut_edit::ops::titles::default_length(&p);
    p.tracks.clips_mut(0).retain(|c| c.id != "c2");
    p.tracks.clip_mut(0, 1).start = 60 + len;
    p.tracks.head_mut(0).transitions = vec![
        vidcut_project::model::Transition {
            id: "x1".into(),
            from: Some("c1".into()),
            to: None,
            before: 10,
            after: 0,
            otio: json!({"transition_type": "SMPTE_Dissolve"}).into(),
        },
        vidcut_project::model::Transition {
            id: "x2".into(),
            from: None,
            to: Some("c3".into()),
            before: 0,
            after: 10,
            otio: json!({"transition_type": "SMPTE_Dissolve"}).into(),
        },
    ]
    .into();
    let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
    let mut base = TimelineBase {
        prepared: p.clone(),
        plan,
        lanes,
    };
    let has_ramp = |plan: &RenderPlan| {
        plan.video.iter().any(|v| {
            matches!(
                v,
                render::VideoPiece::Mix { over, .. } if over.iter().any(|o| o.ramp.is_some())
            )
        })
    };
    assert!(has_ramp(&base.plan));
    let free = FreeTitle {
        title: Title::new("Bridge"),
        at: 60,
        fraction: 0.0,
        gap: true,
    };
    let patched = patch_preview_plan(&mut base, &[], None, Some(&free), |v, _| v)
        .unwrap()
        .unwrap();
    assert_eq!(base.prepared, p);
    let mut full_p = p.clone();
    let len = vidcut_edit::ops::titles::default_length(&full_p);
    vidcut_edit::ops::titles::add(&mut full_p, None, free.at, len, &free.title, None, free.gap)
        .unwrap();
    let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
    assert_eq!(patched, full);
    assert!(!has_ramp(&patched));
}

#[test]
fn source_refresh_skips_timeline_clip_picture_edit() {
    let before = preview_test_project();
    let mut after = before.clone();
    let pic = vidcut_project::model::Picture {
        zoom: Some([1.2, 1.2]),
        ..Default::default()
    };
    after.tracks.clip_mut(0, 0).picture = Some(pic.into());
    assert!(!source_needs_refresh(
        Some(&before),
        &after,
        false,
        false,
        false,
        false
    ));
}

#[test]
fn source_refresh_triggers_when_proxy_dir_changes() {
    let p = preview_test_project();
    assert!(source_needs_refresh(
        Some(&p),
        &p,
        true,
        false,
        false,
        false
    ));
}

#[test]
fn source_refresh_triggers_when_compound_was_open() {
    let p = preview_test_project();
    assert!(source_needs_refresh(
        Some(&p),
        &p,
        false,
        true,
        false,
        false
    ));
}

#[test]
fn source_refresh_triggers_when_bins_change() {
    let before = preview_test_project();
    let mut after = before.clone();
    after.bins.push("B-Roll".into());
    assert!(source_needs_refresh(
        Some(&before),
        &after,
        false,
        false,
        false,
        false
    ));
}

#[test]
fn source_refresh_triggers_when_generator_colors_change() {
    let p = preview_test_project();
    assert!(source_needs_refresh(Some(&p), &p, false, false, true, true));
}

#[test]
fn source_refresh_skips_color_change_without_open_generator() {
    let p = preview_test_project();
    assert!(!source_needs_refresh(
        Some(&p),
        &p,
        false,
        false,
        false,
        true
    ));
}

#[test]
fn apply_post_roll_appends_black_and_silence_only_when_enabled() {
    let p = preview_test_project();
    let (mut plan, _) = render::flatten_lanes(&p, 0, p.end()).unwrap();
    let base_samples = plan.samples();
    plan.audio.push(vec![render::AudioPiece::Silence {
        samples: base_samples,
    }]);
    assert_eq!(plan.frames, 180);
    let base_pieces = plan.video.len();
    apply_post_roll(&mut plan, false, 2.0);
    assert_eq!(plan.frames, 180);
    assert_eq!(plan.video.len(), base_pieces);
    assert_eq!(
        plan.audio[0],
        vec![render::AudioPiece::Silence {
            samples: base_samples
        }]
    );
    apply_post_roll(&mut plan, true, 2.0);
    assert_eq!(plan.frames, 240);
    assert_eq!(plan.range, (0, 240));
    assert_eq!(plan.video.last(), Some(&render::VideoPiece::black(60)));
    assert_eq!(
        plan.audio[0],
        vec![render::AudioPiece::Silence {
            samples: base_samples + 96_000
        }]
    );
}

#[test]
fn gui_show_inspector_resolves_track_and_clip_mode_targets() {
    let parse = |params| {
        let req: Request = serde_json::from_value(json!({
            "method": "gui.show",
            "params": params,
        }))
        .unwrap();
        match req {
            Request::Window(WindowCommand::GuiShow {
                panel: vidcut_commands::GuiPanel::Inspector,
                track,
                ..
            }) => dispatch::inspector_track_target(track),
            other => panic!("unexpected {other:?}"),
        }
    };
    assert_eq!(
        parse(json!({ "panel": "inspector", "track": "A1" })),
        Some("A1".into())
    );
    assert_eq!(parse(json!({ "panel": "inspector" })), None);
    assert_eq!(parse(json!({ "panel": "inspector", "track": "" })), None);
}

struct NoRenderer;

impl Renderer for NoRenderer {
    fn present(&self, done: Presented) {
        done(None);
    }
    fn capture_viewer(&self, done: Capture) {
        done(Err(vidcut_project::Error::internal("headless")));
    }
    fn capture_window(&self, done: Capture) {
        done(Err(vidcut_project::Error::internal("headless")));
    }
    fn window(&self, _: WindowChange) {}
    fn quit(&self) {}
}

fn call(h: &Handle, method: &str, params: Value) -> Value {
    let request: Request = serde_json::from_value(json!({ "method": method, "params": params }))
        .expect("valid request");
    h.call(Envelope::new(request), Origin::Ipc, None, &mut |_| true)
        .expect("request succeeded")
        .result
}

fn start_nested_live(
    dir: &tempfile::TempDir,
) -> (Handle, std::thread::JoinHandle<()>, String, String) {
    let path = dir.path().join("nested.vidcut");
    let mut p = preview_test_project();
    let mut t1_tl = p.new_timeline("Main".into(), String::new());
    t1_tl.tracks = std::mem::take(&mut p.tracks);
    let t1 = t1_tl.id.clone();
    p.add_timeline(t1_tl);
    let t2_tl = p.new_timeline("Selects".into(), String::new());
    let t2 = t2_tl.id.clone();
    p.add_timeline(t2_tl);
    let c_sel: vidcut_project::model::Clip = serde_json::from_value(json!({
        "id": "c21", "media": "m1", "start": 0, "duration": 80,
        "source_in": 10, "video": true, "enabled": true,
    }))
    .unwrap();
    p.tracks.clips_mut(0).push(c_sel);
    p.open_timeline(&t1).unwrap();
    let c_nest: vidcut_project::model::Clip = serde_json::from_value(json!({
        "id": "c20", "media": "", "compound": t2, "start": 180, "duration": 40,
        "source_in": 10, "video": true, "enabled": true,
    }))
    .unwrap();
    p.tracks.clips_mut(0).push(c_nest);
    vidcut_project::nesting::synced(&mut p);
    vidcut_core::Store::create(&path, &p).unwrap();
    let (handle, thread) = start(Config {
        project: Some(path),
        create: false,
        player: None,
        preview_error: None,
        renderer: Arc::new(NoRenderer),
        notify: Arc::new(|| {}),
        socket: None,
        registers_dir: Some(dir.path().join("registers")),
    });
    (handle, thread, t1, t2)
}

#[test]
fn viewer_swap_exchanges_source_and_open_timeline_with_playheads_and_marks() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, thread, t1, t2) = start_nested_live(&dir);
    call(&handle, "viewer.load", json!({ "timeline": t2 }));
    call(
        &handle,
        "player.seek",
        json!({ "at": 15, "viewer": "source_clip" }),
    );
    call(
        &handle,
        "player.seek",
        json!({ "at": 25, "viewer": "timeline" }),
    );
    call(
        &handle,
        "media.marks.set",
        json!({ "timeline": t2, "in": 5, "out": 50 }),
    );

    let swapped = call(&handle, "viewer.swap", json!({}));
    assert_eq!(
        handle.snapshot().project().unwrap().open_id(),
        Some(t2.as_str())
    );
    assert_eq!(swapped["timeline"]["position"], json!(15));
    assert_eq!(swapped["source"]["timeline"], json!(t1));
    assert_eq!(swapped["source"]["position"], json!(25));
    assert_eq!(handle.snapshot().project().unwrap().marks.mark_in, Some(5));

    call(&handle, "viewer.swap", json!({}));
    assert_eq!(
        handle.snapshot().project().unwrap().open_id(),
        Some(t1.as_str())
    );
    handle.shutdown();
    thread.join().unwrap();
}

#[test]
fn viewer_loads_nested_timeline_clip_for_trimming_and_matches_frame() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, thread, _, t2) = start_nested_live(&dir);
    let loaded = call(&handle, "viewer.load", json!({ "clip": "c20" }));
    assert_eq!(loaded["source"]["content"], json!("timeline_clip"));
    assert_eq!(loaded["source"]["timeline"], json!(t2));
    call(&handle, "viewer.marks.set", json!({ "in": 16 }));
    let trimmed = handle
        .snapshot()
        .project()
        .unwrap()
        .clip("c20")
        .unwrap()
        .clone();
    assert_eq!((trimmed.source_in, trimmed.duration), (16, 34));

    call(&handle, "viewer.set", json!({ "mode": "timeline" }));
    call(
        &handle,
        "player.seek",
        json!({ "at": 190, "viewer": "timeline" }),
    );
    let m1 = call(&handle, "viewer.match_frame", json!({}));
    assert_eq!(m1["source"]["timeline"], json!(t2));
    assert_eq!(m1["source"]["position"], json!(20));

    let m2 = call(&handle, "viewer.match_frame", json!({ "inner": true }));
    assert_eq!(m2["source"]["media"], json!("m1"));
    assert_eq!(m2["source"]["position"], json!(24));
    handle.shutdown();
    thread.join().unwrap();
}

#[test]
fn layout_list_and_invalid_preset_name_work() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, thread, _, _) = start_nested_live(&dir);
    let listed = call(&handle, "gui.layout.list", json!({}));
    assert!(listed["layouts"].is_array());
    assert!(listed["locked"].is_boolean());
    let bad: Request = serde_json::from_value(
        json!({ "method": "gui.layout.save", "params": { "name": "../bad" } }),
    )
    .unwrap();
    let err = handle
        .call(Envelope::new(bad), Origin::Ipc, None, &mut |_| true)
        .unwrap_err();
    assert_eq!(err.code, vidcut_project::ErrorCode::Usage);
    handle.shutdown();
    thread.join().unwrap();
}

#[test]
fn gui_changes_preserve_fifo_enqueue_order() {
    let log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    struct OrderRenderer(Arc<std::sync::Mutex<Vec<String>>>);
    impl Renderer for OrderRenderer {
        fn present(&self, done: Presented) {
            done(None);
        }
        fn capture_viewer(&self, done: Capture) {
            done(Err(vidcut_project::Error::internal("headless")));
        }
        fn capture_window(&self, done: Capture) {
            done(Err(vidcut_project::Error::internal("headless")));
        }
        fn window(&self, _: WindowChange) {}
        fn gui(&self, changes: Vec<GuiChange>, done: GuiDone) {
            let mut g = self.0.lock().unwrap();
            for c in changes {
                match c {
                    GuiChange::Page(p) => g.push(format!("{p:?}")),
                    GuiChange::LayoutLock(Some(b)) => g.push(format!("lock:{b}")),
                    GuiChange::LayoutLock(None) => g.push("lock:toggle".into()),
                    _ => {}
                }
            }
            done(Err("done".into()));
        }
        fn quit(&self) {}
    }
    let r = OrderRenderer(log.clone());
    let _ =
        crate::live::viewer::enqueue_gui(&r, vec![GuiChange::Page(vidcut_commands::Page::Edit)]);
    let _ = crate::live::viewer::enqueue_gui(&r, vec![GuiChange::LayoutLock(Some(true))]);
    assert_eq!(*log.lock().unwrap(), vec!["Edit", "lock:true"]);
}

#[test]
fn gui_layout_dry_run_toggles_and_missing_delete_fail_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, thread, _, _) = start_nested_live(&dir);
    let mut e1 = Envelope::new(Request::Window(WindowCommand::GuiLayoutLock {
        locked: Some(true),
    }));
    e1.dry_run = true;
    let r1 = handle
        .call(e1, Origin::Ipc, None, &mut |_| true)
        .unwrap()
        .result;
    assert_eq!(r1["locked"], json!(true));
    let mut e2 = Envelope::new(Request::Window(WindowCommand::GuiLayoutReset {}));
    e2.dry_run = true;
    let r2 = handle
        .call(e2, Origin::Ipc, None, &mut |_| true)
        .unwrap()
        .result;
    assert_eq!(r2["reset"], json!(true));
    let missing = Request::Window(WindowCommand::GuiLayoutDelete {
        name: "missing_layout_999".into(),
    });
    let err = handle
        .call(Envelope::new(missing), Origin::Ipc, None, &mut |_| true)
        .unwrap_err();
    assert_eq!(err.code, vidcut_project::ErrorCode::NotFound);
    handle.shutdown();
    thread.join().unwrap();
}

#[test]
fn layout_updated_updates_snapshot_without_bumping_layout_prefs_rev() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, thread, _, _) = start_nested_live(&dir);
    let rev0 = handle.snapshot().layout_prefs_rev;
    handle
        .tx
        .send(Msg::LayoutUpdated {
            locked: Some(true),
            active: Some("PresetB".into()),
        })
        .unwrap();
    let _ = call(&handle, "gui.layout.list", json!({}));
    let snap = handle.snapshot();
    assert!(snap.layout_locked);
    assert_eq!(snap.active_layout, "PresetB");
    assert_eq!(snap.layout_prefs_rev, rev0);
    handle.shutdown();
    thread.join().unwrap();
}

#[test]
fn selection_and_cut_ranges_clear_stale_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, thread, t1, t2) = start_nested_live(&dir);
    call(&handle, "selection.set", json!({ "ranges": ["10f..40f"] }));
    assert_eq!(
        call(&handle, "selection.get", json!({}))["ranges"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    call(&handle, "selection.set", json!({ "clips": [] }));
    assert!(handle.snapshot().selection.ranges.is_empty());
    call(&handle, "selection.set", json!({ "ranges": ["10f..40f"] }));
    call(&handle, "timeline.open", json!({ "timeline": t2 }));
    assert!(handle.snapshot().selection.ranges.is_empty());
    call(&handle, "timeline.open", json!({ "timeline": t1 }));
    call(&handle, "selection.set", json!({ "ranges": ["10f..40f"] }));
    let cut = call(
        &handle,
        "edit.cut",
        json!({ "ranges": ["10f..40f"], "across": true }),
    );
    assert_eq!(cut["clips"].as_array().unwrap().len(), 1);
    assert!(handle.snapshot().selection.ranges.is_empty());
    assert_eq!(handle.snapshot().clipboard, 1);
    handle.shutdown();
    thread.join().unwrap();
}

#[test]
fn registers_roundtrip_paste_with_undo_and_inspector_pin_dry_run() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, thread, _, _) = start_nested_live(&dir);
    call(&handle, "edit.split", json!({ "at": "30f" }));
    let p0 = handle.snapshot().project.as_ref().unwrap().project.clone();
    let c1 = p0.tracks.at(0).clips[0].id.clone();
    let c2 = p0.tracks.at(0).clips[1].id.clone();
    call(
        &handle,
        "clip.set",
        json!({ "clips": [c1], "opacity": 0.35 }),
    );
    call(
        &handle,
        "keyframes.add",
        json!({ "clips": [c1], "param": "opacity", "at": "0f", "value": 0.35 }),
    );
    call(
        &handle,
        "keyframes.add",
        json!({ "clips": [c1], "param": "opacity", "at": "20f", "value": 0.8 }),
    );
    call(
        &handle,
        "registers.save",
        json!({ "slot": 1, "scope": "project", "clip": c1, "attributes": ["opacity"] }),
    );
    let listed = call(&handle, "registers.list", json!({ "scope": "project" }));
    assert_eq!(listed["project"][0]["filled"], json!(true));
    assert!(handle.snapshot().registers.project[0].filled);
    call(
        &handle,
        "registers.paste",
        json!({ "slot": 1, "scope": "project", "clips": [c2], "keyframes": "none" }),
    );
    let p1 = handle.snapshot().project.as_ref().unwrap().project.clone();
    let pasted = p1.clip(&c2).unwrap().picture.as_ref().unwrap();
    assert_eq!(pasted.opacity, Some(0.35));
    assert!(pasted.opacity_keys.is_empty());
    call(&handle, "history.undo", json!({}));
    let p2 = handle.snapshot().project.as_ref().unwrap().project.clone();
    assert_eq!(
        p2.clip(&c2)
            .unwrap()
            .picture
            .as_ref()
            .and_then(|q| q.opacity),
        None
    );
    call(
        &handle,
        "registers.clear",
        json!({ "slot": 1, "scope": "project" }),
    );
    assert!(!handle.snapshot().registers.project[0].filled);
    let mut pin_env = Envelope::new(Request::Window(WindowCommand::GuiInspectorPin {
        clip: Some(c1.clone()),
        pinned: Some(true),
    }));
    pin_env.dry_run = true;
    let pin_res = handle
        .call(pin_env, Origin::Ipc, None, &mut |_| true)
        .unwrap()
        .result;
    assert_eq!(pin_res, json!({ "pinned": true, "clip": c1 }));
    handle.shutdown();
    thread.join().unwrap();
}

#[test]
fn registers_list_omitted_scope_and_global_clear_sync_live_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, thread, _, _) = start_nested_live(&dir);
    let _ = call(&handle, "selection.get", json!({}));
    let c1 = handle
        .snapshot()
        .project
        .as_ref()
        .unwrap()
        .project
        .tracks
        .at(0)
        .clips[0]
        .id
        .clone();
    call(
        &handle,
        "clip.set",
        json!({ "clips": [c1], "opacity": 0.5 }),
    );
    call(
        &handle,
        "registers.save",
        json!({ "slot": 5, "scope": "global", "clip": c1, "attributes": ["opacity"] }),
    );
    assert!(handle.snapshot().registers.global[4].filled);

    let listed = call(&handle, "registers.list", json!({}));
    assert!(listed["project"].is_array());
    assert_eq!(listed["global"][4]["filled"], json!(true));

    call(
        &handle,
        "registers.clear",
        json!({ "slot": 5, "scope": "global" }),
    );
    assert!(!handle.snapshot().registers.global[4].filled);
    handle.shutdown();
    thread.join().unwrap();
}

#[test]
fn registers_list_picks_up_outside_global_writes_and_reports_unreadable_slot() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, thread, _, _) = start_nested_live(&dir);
    let regs = dir.path().join("registers");
    std::fs::create_dir_all(&regs).unwrap();
    std::fs::write(
        regs.join("registers.json"),
        r#"{"slots": [{"name": 7}, null, null, null, null]}"#,
    )
    .unwrap();
    assert_eq!(handle.snapshot().registers.global[0].error, None);

    let listed = call(&handle, "registers.list", json!({ "scope": "global" }));
    assert!(listed["global"][0]["error"].is_string());
    assert!(handle.snapshot().registers.global[0].error.is_some());

    call(
        &handle,
        "registers.clear",
        json!({ "slot": 1, "scope": "global" }),
    );
    assert_eq!(handle.snapshot().registers.global[0].error, None);
    handle.shutdown();
    thread.join().unwrap();
}
