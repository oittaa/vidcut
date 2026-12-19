use serde::Deserialize;

use super::diff::{moved_only, project_change, to_json, undo_step};
use super::state::over;

use vidcut_commands::WindowCommand;
use vidcut_project::lookup;
use vidcut_project::model::{ClipId, Marker, NextIds};

#[test]
fn past_the_limit_all_but_90_percent_of_it_go() {
    assert_eq!(over((1 << 17) + 1), 13108);
}

#[test]
fn a_marker_that_only_moved_changes_only_its_time() {
    let id = NextIds::first().alloc_marker();
    let marker = |at| Marker {
        id,
        at,
        duration: 1,
        name: "a".into(),
        color: "blue".into(),
        note: String::new(),
        keywords: Vec::new(),
    };
    let change = moved_only(&mut marker(10), &mut marker(25), |k| &mut k.at, "at");
    assert_eq!(
        serde_json::to_value(change).unwrap(),
        serde_json::json!({"fields": {"at": {"set": {"was": 10, "is": 25}}}})
    );
}

#[test]
fn project_change_diffs_marker_and_still_and_round_trips() {
    use vidcut_project::model::{
        ColorGroup, Copied, Grab, GradeNode, Project, Settings, SharedNode, Still,
    };

    let mut base = Project::new(Settings::default());
    let tl = base.new_timeline("T1".into(), String::new());
    let tl_id = tl.id;
    base.add_timeline(tl);
    let fps = base.fps();
    let clip_id = base.alloc_clip_id();
    let cg_id = base.alloc_color_group_id();
    let still_id = base.alloc_still_id();
    let album_id = base.albums[0].id;
    base.stills.push(Still {
        id: still_id,
        album: album_id,
        clip: Some(clip_id),
        timeline: Some(tl_id),
        track: 1,
        shot: 1,
        grab: Copied::new(Grab::default(), fps),
        label: "look".into(),
        picture: "s1.exr".into(),
        imported: false,
    });
    base.shared_nodes.push(SharedNode {
        number: 1,
        node: Copied::new(
            GradeNode::corrector(None, [0.0, 0.0], [1920.0, 1080.0]).shared_part(),
            fps,
        ),
    });
    base.color_groups.push(ColorGroup {
        id: cg_id,
        name: "G1".into(),
        pre: None,
        post: None,
        versions: None,
    });

    let mut edited = base.clone();
    let marker_id = edited.alloc_marker_id();
    edited.markers_mut(&edited.open_sheet()).push(Marker {
        id: marker_id,
        at: 12,
        duration: 1,
        name: "m".into(),
        color: "blue".into(),
        note: String::new(),
        keywords: Vec::new(),
    });
    edited.stills[0].label = "warm".into();

    let actual = project_change(&mut base, &mut edited).unwrap();
    let val = serde_json::to_value(&actual).unwrap();
    assert_eq!(
        val["fields"]["stills"]["items"]["changed"]["s1"]["fields"]["label"],
        serde_json::json!({"set": {"was": "look", "is": "warm"}})
    );
    assert!(val["fields"].get("shared_nodes").is_none());
    assert!(val["fields"].get("color_groups").is_none());

    let mut round_trip = edited.clone();
    undo_step(&mut round_trip, &actual, false).unwrap();
    assert_eq!(to_json(&round_trip), to_json(&base));
    undo_step(&mut round_trip, &actual, true).unwrap();
    assert_eq!(to_json(&round_trip), to_json(&edited));
}

#[test]
fn project_set_applies_plain_options() {
    use super::calc::{CalcCtx, KnownValues};
    use super::media::project_set;
    use vidcut_commands::ProjectSet;
    use vidcut_edit::EditSettings;
    use vidcut_project::model::{LoudnessScale, Project, Scaling, Settings};

    let mut p = Project::new(Settings::default());
    let set = ProjectSet {
        ripple_on: Some(true),
        position_lock: Some(true),
        scaling: Some(Scaling::Fill),
        loudness_scale: Some(LoudnessScale::Ebu18),
        ..Default::default()
    };
    let settings = EditSettings::default();
    let known = KnownValues::default();
    let mut used = Vec::new();
    let mut file_writes = Vec::new();
    let mut render_stills = Vec::new();
    let mut import_stills = Vec::new();
    let mut copy_stills = Vec::new();
    let mut export_stills = Vec::new();
    let mut write_sidecars = Vec::new();
    let mut remove_transcripts = Vec::new();
    let mut mask_puts = Vec::new();
    let mut remove_files = Vec::new();
    let mut save_voices = Vec::new();
    let calc = CalcCtx {
        settings: &settings,
        known: &known,
        used: &mut used,
        file_writes: &mut file_writes,
        render_stills: &mut render_stills,
        import_stills: &mut import_stills,
        copy_stills: &mut copy_stills,
        export_stills: &mut export_stills,
        write_sidecars: &mut write_sidecars,
        remove_transcripts: &mut remove_transcripts,
        mask_puts: &mut mask_puts,
        remove_files: &mut remove_files,
        save_voices: &mut save_voices,
        now_ms: 0,
        step: 0,
    };
    assert!(project_set(&mut p, &set, &calc).is_ok());
    assert!(p.settings.ripple_on);
    assert!(p.settings.position_lock);
    assert_eq!(p.settings.scaling, Scaling::Fill);
    assert_eq!(p.settings.loudness_scale, LoudnessScale::Ebu18);
}

#[test]
fn grade_link_made_only_edit_produces_change_and_round_trips() {
    use super::diff::changed;
    use vidcut_project::model::{Grade, GradeLink, Project, Settings};

    let mut before = Project::new(Settings::default());
    let mut tl = before.new_timeline("T1".into(), String::new());
    let mut g = Grade::usual([1920.0, 1080.0]);
    g.output = Some(GradeLink {
        made: 1,
        ..GradeLink::picture(1)
    });
    tl.grade = Some(g);
    before.add_timeline(tl);

    let mut after = before.clone();
    after.timeline_mut().unwrap().grade.as_mut().unwrap().output = Some(GradeLink {
        made: 2,
        ..GradeLink::picture(1)
    });

    let diff = changed(&mut before, &mut after).unwrap();
    let val = serde_json::to_value(&diff).unwrap();
    assert_eq!(
        val["fields"]["timelines"]["items"]["changed"]["t1"]["fields"]["grade"]["fields"]["output"]
            ["fields"]["made"],
        serde_json::json!({"set": {"was": 1, "is": 2}})
    );

    let mut round_trip = after.clone();
    undo_step(&mut round_trip, &diff, false).unwrap();
    assert_eq!(to_json(&round_trip), to_json(&before));
    undo_step(&mut round_trip, &diff, true).unwrap();
    assert_eq!(to_json(&round_trip), to_json(&after));
}

#[test]
fn project_set_changes_fps_of_a_timeline_that_uses_the_project_settings() {
    use super::calc::{CalcCtx, KnownValues};
    use super::media::project_set;
    use vidcut_commands::ProjectSet;
    use vidcut_edit::EditSettings;
    use vidcut_project::model::{Project, Settings};
    use vidcut_project::time::Rational;

    let mut p = Project::new(Settings::default());
    let tl = p.new_timeline("T1".into(), String::new());
    p.add_timeline(tl);
    let settings = EditSettings::default();
    let known = KnownValues::default();
    let mut used = Vec::new();
    let mut file_writes = Vec::new();
    let mut render_stills = Vec::new();
    let mut import_stills = Vec::new();
    let mut copy_stills = Vec::new();
    let mut export_stills = Vec::new();
    let mut write_sidecars = Vec::new();
    let mut remove_transcripts = Vec::new();
    let mut mask_puts = Vec::new();
    let mut remove_files = Vec::new();
    let mut save_voices = Vec::new();
    let calc = CalcCtx {
        settings: &settings,
        known: &known,
        used: &mut used,
        file_writes: &mut file_writes,
        render_stills: &mut render_stills,
        import_stills: &mut import_stills,
        copy_stills: &mut copy_stills,
        export_stills: &mut export_stills,
        write_sidecars: &mut write_sidecars,
        remove_transcripts: &mut remove_transcripts,
        mask_puts: &mut mask_puts,
        remove_files: &mut remove_files,
        save_voices: &mut save_voices,
        now_ms: 0,
        step: 0,
    };
    assert!(
        project_set(
            &mut p,
            &ProjectSet {
                fps: Some(Rational::new(24, 1).unwrap()),
                ..Default::default()
            },
            &calc,
        )
        .is_ok()
    );
    assert_eq!(
        p.timelines.iter().next().unwrap().sheet.fps,
        Rational::new(24, 1).unwrap()
    );
}

#[test]
fn edit_copy_with_timeline_reads_inactive_timeline_without_switching() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_commands::Envelope;

    let mut f = Fixture::new(&[(10.0, true)]);
    let t1 = f.editor.project().open_id().unwrap();
    let make = Envelope::from_json(json!({
        "method": "timeline.new",
        "params": { "name": "Source" }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(make, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    let t2 = f.editor.project().open_id().unwrap();
    let c = f.append("m1", 0, 30);
    let back = Envelope::from_json(json!({
        "method": "timeline.open",
        "params": { "timeline": t1 }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(back, &f.env.settings(), None, |_| Ok(()))
        .unwrap();

    let copy = Envelope::from_json(json!({
        "method": "edit.copy",
        "params": { "clips": [c], "timeline": t2 }
    }))
    .unwrap();
    let copied = f
        .editor
        .apply(copy, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    assert_eq!(
        copied.result_public_json()["clips"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(f.editor.project().open_id(), Some(t1));
}

#[test]
fn media_marks_on_timeline_undo_and_sync_nested() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_commands::Envelope;

    let mut f = Fixture::new(&[(10.0, true)]);
    let t1 = f.editor.project().open_id().unwrap();
    let make = Envelope::from_json(json!({
        "method": "timeline.new",
        "params": { "name": "Source" }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(make, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    let t2 = f.editor.project().open_id().unwrap();
    let _ = f.append("m1", 0, 60);
    let back = Envelope::from_json(json!({
        "method": "timeline.open",
        "params": { "timeline": t1 }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(back, &f.env.settings(), None, |_| Ok(()))
        .unwrap();

    let set = Envelope::from_json(json!({
        "method": "media.marks.set",
        "params": { "timeline": t2, "in": "10f", "out": "40f" }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(set, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    let p = f.editor.project();
    let k = p.played(t2).unwrap();
    assert_eq!(lookup::nested::span(k), (10, 40));

    let undo = Envelope::from_json(json!({ "method": "history.undo", "params": {} })).unwrap();
    let _ = f
        .editor
        .apply(undo, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    let p = f.editor.project();
    let k = p.played(t2).unwrap();
    assert_eq!(lookup::nested::span(k), (0, 60));

    let redo = Envelope::from_json(json!({ "method": "history.redo", "params": {} })).unwrap();
    let _ = f
        .editor
        .apply(redo, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    let p = f.editor.project();
    let k = p.played(t2).unwrap();
    assert_eq!(lookup::nested::span(k), (10, 40));

    let clear = Envelope::from_json(json!({
        "method": "media.marks.clear",
        "params": { "timeline": t2 }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(clear, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    let p = f.editor.project();
    let k = p.played(t2).unwrap();
    assert_eq!(lookup::nested::span(k), (0, 60));
}

#[test]
fn edit_paste_exact_tracks_ignores_auto_select_off() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_commands::Envelope;

    let mut f = Fixture::new(&[(10.0, true)]);
    let c = f.append("m1", 0, 30);
    let add = Envelope::from_json(json!({
        "method": "track.add",
        "params": { "kind": "video" }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(add, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    let off = Envelope::from_json(json!({
        "method": "track.set",
        "params": { "track": "V2", "auto_select": false }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(off, &f.env.settings(), None, |_| Ok(()))
        .unwrap();

    let copy = Envelope::from_json(json!({
        "method": "edit.copy",
        "params": { "clips": [c] }
    }))
    .unwrap();
    let mut clips = f
        .editor
        .apply(copy, &f.env.settings(), None, |_| Ok(()))
        .unwrap()
        .result_public_json()["clips"]
        .clone();
    clips[0]["track"] = json!("V2");
    let paste = Envelope::from_json(json!({
        "method": "edit.paste",
        "params": {
            "clips": [clips[0].clone()],
            "at": "40f",
            "insert": false,
            "exact_tracks": true
        }
    }))
    .unwrap();
    let pasted = f
        .editor
        .apply(paste, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    let id = ClipId::deserialize(&pasted.result_public_json()["clips"][0]).unwrap();
    let (ti, _) = f.editor.project().find_clip(&f.sheet(), id).unwrap();
    assert_eq!(f.editor.project().tracks(&f.sheet()).at(ti).place(), "V2");
}

#[test]
fn edit_copy_and_cut_range_respect_auto_select_and_across() {
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(10.0, false)]);
    f.append("m1", 0, 60);
    f.ok(json!({ "method": "track.add", "params": { "kind": "video" } }));
    f.ok(json!({
        "method": "edit.overwrite",
        "params": { "media": "m1", "range": "0f..60f", "at": "0f", "track": "V2" }
    }));
    f.ok(json!({
        "method": "track.set",
        "params": { "track": "V2", "auto_select": false, "sync_lock": false }
    }));
    let copied = f.ok(json!({
        "method": "edit.copy",
        "params": { "range": "10f..30f", "auto_select": true }
    }));
    let clips = copied.result["clips"].as_array().unwrap();
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0]["track"], "V1");
    assert_eq!(clips[0]["duration"], 20);
    let cut = f.ok(json!({
        "method": "edit.cut",
        "params": { "range": "10f..30f", "auto_select": true, "across": true }
    }));
    assert_eq!(cut.result["clips"].as_array().unwrap().len(), 1);
    let p = f.editor.project();
    let v1_end = crate::test_support::track(p, &p.open_sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.end())
        .max();
    let v2_end = crate::test_support::track(p, &p.open_sheet(), "V2")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.end())
        .max();
    assert_eq!((v1_end, v2_end), (Some(40), Some(60)));
}

#[test]
fn edit_cut_range_lifts_only_auto_select_tracks() {
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(10.0, false)]);
    f.append("m1", 0, 60);
    f.ok(json!({ "method": "track.add", "params": { "kind": "video" } }));
    f.ok(json!({
        "method": "edit.overwrite",
        "params": { "media": "m1", "range": "0f..60f", "at": "0f", "track": "V2" }
    }));
    f.ok(json!({
        "method": "track.set",
        "params": { "track": "V2", "auto_select": false }
    }));
    f.ok(json!({
        "method": "edit.cut",
        "params": { "range": "10f..30f", "auto_select": true }
    }));
    let p = f.editor.project();
    let v1: Vec<(i64, i64)> = crate::test_support::track(p, &p.open_sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.start, c.end()))
        .collect();
    let v2: Vec<(i64, i64)> = crate::test_support::track(p, &p.open_sheet(), "V2")
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.start, c.end()))
        .collect();
    assert_eq!(v1, vec![(0, 10), (30, 60)]);
    assert_eq!(v2, vec![(0, 60)]);
}

#[test]
fn edit_paste_with_at_and_duration_trims_to_range() {
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 60);
    let copied = f.ok(json!({ "method": "edit.copy", "params": { "clips": c1 } }));
    let pasted = f.ok(json!({
        "method": "edit.paste",
        "params": {
            "clips": copied.result["clips"],
            "at": "10f",
            "duration": "25f",
            "insert": false
        }
    }));
    let id = ClipId::deserialize(&pasted.result["clips"][0]).unwrap();
    let clip = f.editor.project().clip(&f.sheet(), id).unwrap();
    assert_eq!((clip.start, clip.duration), (10, 25));
}

#[test]
fn edit_cut_range_across_respects_position_lock_and_lift() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_commands::Envelope;

    let mut f = Fixture::new(&[(10.0, false)]);
    f.append("m1", 0, 60);
    f.ok(json!({ "method": "project.set", "params": { "position_lock": true } }));
    let req = Envelope::from_json(json!({
        "method": "edit.cut",
        "params": { "range": "10f..30f", "auto_select": true, "across": true }
    }))
    .unwrap();
    let cut = f
        .editor
        .apply(req, &f.env.settings(), Some(50), |_| Ok(()))
        .unwrap();
    assert!(cut.result_public_json().get("playhead").is_none());
    let v1: Vec<(i64, i64)> = crate::test_support::track(f.editor.project(), &f.sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.start, c.end()))
        .collect();
    assert_eq!(v1, vec![(0, 10), (30, 60)]);

    let mut f2 = Fixture::new(&[(10.0, false)]);
    f2.append("m1", 0, 60);
    let req = Envelope::from_json(json!({
        "method": "edit.cut",
        "params": {
            "range": "10f..30f",
            "auto_select": true,
            "across": true,
            "lift": true
        }
    }))
    .unwrap();
    let cut = f2
        .editor
        .apply(req, &f2.env.settings(), Some(50), |_| Ok(()))
        .unwrap();
    assert!(cut.result_public_json().get("playhead").is_none());
    let v1: Vec<(i64, i64)> = crate::test_support::track(f2.editor.project(), &f2.sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.start, c.end()))
        .collect();
    assert_eq!(v1, vec![(0, 10), (30, 60)]);
}

#[test]
fn project_and_timeline_resize_filter_round_trip() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_commands::Envelope;
    use vidcut_project::model::ResizeFilter;

    let mut f = Fixture::new(&[(4.0, false)]);
    let _ = f.append("m1", 0, 30);
    assert_eq!(f.editor.project().resize_filter(), ResizeFilter::Sharper);
    let set_proj = Envelope::from_json(json!({
        "method": "project.set",
        "params": { "resize_filter": "lanczos" }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(set_proj, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    assert_eq!(f.editor.project().resize_filter(), ResizeFilter::Lanczos);
    let plan = vidcut_plan::render::flatten_video(f.editor.project(), &f.sheet(), 0, 1).unwrap();
    assert_eq!(plan.resize_filter, ResizeFilter::Lanczos);
    let new_tl = Envelope::from_json(json!({
        "method": "timeline.new",
        "params": { "name": "BoxTL", "own": { "resize_filter": "box" } }
    }))
    .unwrap();
    let _ = f
        .editor
        .apply(new_tl, &f.env.settings(), None, |_| Ok(()))
        .unwrap();
    assert_eq!(f.editor.project().resize_filter(), ResizeFilter::Box);
    let own_plan =
        vidcut_plan::render::flatten_video(f.editor.project(), &f.sheet(), 0, 1).unwrap();
    assert_eq!(own_plan.resize_filter, ResizeFilter::Box);
}

#[test]
fn offline_ref_link_offset_lock_undo_and_unlink() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_commands::Envelope;
    use vidcut_project::model::OfflineRef;

    let mut f = Fixture::new(&[(10.0, true)]);
    let send = |f: &mut Fixture, method: &str, params: serde_json::Value| {
        let req = Envelope::from_json(json!({ "method": method, "params": params })).unwrap();
        f.env.apply_with_env(&mut f.editor, req, None)
    };
    send(&mut f, "timeline.set", json!({ "offline_ref": "m1" })).unwrap();
    assert_eq!(
        f.editor.project().offline_ref(),
        Some(&OfflineRef {
            media: f.editor.project().media.iter().next().unwrap().id,
            offset: 0,
            offset_locked: false,
        })
    );
    send(
        &mut f,
        "timeline.set",
        json!({ "offline_offset": 15, "offline_offset_locked": true }),
    )
    .unwrap();
    let err = send(&mut f, "timeline.set", json!({ "offline_offset": 20 })).unwrap_err();
    assert_eq!(err.message, "the offline reference offset is locked");

    send(
        &mut f,
        "timeline.set",
        json!({ "offline_offset": -5, "offline_offset_locked": false }),
    )
    .unwrap();
    assert_eq!(f.editor.project().offline_ref().unwrap().offset, -5);
    assert!(!f.editor.project().offline_ref().unwrap().offset_locked);

    send(&mut f, "history.undo", json!({})).unwrap();
    assert_eq!(f.editor.project().offline_ref().unwrap().offset, 15);
    assert!(f.editor.project().offline_ref().unwrap().offset_locked);

    let got = send(&mut f, "timeline.get", json!({})).unwrap();
    let got_json = got.result.to_public_json(&got.track_names);
    assert_eq!(got_json["offline_ref"]["media"], json!("m1"));
    assert_eq!(got_json["offline_ref"]["offset"], json!(15));
    assert_eq!(got_json["offline_ref"]["offset_locked"], json!(true));

    send(&mut f, "timeline.set", json!({ "offline_ref": "" })).unwrap();
    assert_eq!(f.editor.project().offline_ref(), None);
}

#[test]
fn offline_ref_frame_aligns_timecode_and_offset() {
    use crate::test_support::Fixture;
    use vidcut_project::model::{OfflineRef, StartTimecode};

    let f = Fixture::new(&[(20.0, true)]);
    let mut p = f.editor.project().clone();
    let m1 = p.media.iter().next().unwrap().id;
    p.timeline_mut().unwrap().offline_ref = Some(OfflineRef {
        media: m1,
        offset: 12,
        offset_locked: false,
    });
    assert_eq!(
        p.offline_ref_frame(50).map(|(m, at)| (m.id, at)),
        Some((m1, 62))
    );

    let hour = p.start_tc();
    p.media.get_mut(m1).unwrap().info.timecode = Some(StartTimecode {
        count: hour,
        rate: p.fps(),
        drop_frame: false,
    });
    assert_eq!(p.offline_ref_frame(50).map(|(_, at)| at), Some(62));

    p.media.get_mut(m1).unwrap().info.timecode = Some(StartTimecode {
        count: hour - 300,
        rate: p.fps(),
        drop_frame: false,
    });
    assert_eq!(p.offline_ref_frame(50).map(|(_, at)| at), Some(362));
}

#[test]
fn offline_ref_round_trips_through_otio_and_sqlite_store() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_commands::Envelope;
    use vidcut_interop::otio::{self, Locations};
    use vidcut_project::model::OfflineRef;

    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    let _ = f.append("m1", 0, 60);
    let link = Envelope::from_json(json!({
        "method": "timeline.set",
        "params": {
            "offline_ref": "m2",
            "offline_offset": -12,
            "offline_offset_locked": true
        }
    }))
    .unwrap();
    f.editor
        .apply(link, &f.env.settings(), None, |_| Ok(()))
        .unwrap();

    let (m1, m2) = (
        f.editor.project().media.iter().next().unwrap().id,
        f.editor.project().media.iter().nth(1).unwrap().id,
    );
    let used = otio::used_media(f.editor.project(), &f.sheet(), None);
    assert_eq!(used, vec![m1, m2]);

    let exported = otio::export(
        f.editor.project(),
        &f.sheet(),
        "Timeline 1",
        None,
        Locations::Absolute,
    )
    .unwrap();
    let imported = otio::import(&exported, None).unwrap();
    let project = imported.project.unwrap();
    let or = project.offline_ref().unwrap();
    assert_eq!((or.offset, or.offset_locked), (-12, true));

    let dir = std::env::temp_dir().join(format!("vidcut-offline-ref-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("proj.vidcut");
    let store = crate::store::Store::create(&path, f.editor.project()).unwrap();
    let loaded = store.load().unwrap();
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        loaded.project().offline_ref(),
        Some(&OfflineRef {
            media: m2,
            offset: -12,
            offset_locked: true,
        })
    );
}

#[test]
fn timeline_scrollbar_and_offline_ref_requests_deserialize() {
    use serde_json::json;
    use vidcut_commands::{Envelope, GuiPanel, OfflineCompare, Request, ScrollbarMode};

    let tl = Envelope::from_json(json!({
        "method": "gui.timeline",
        "params": { "scrollbar_mode": "filmstrip", "offline_compare": "difference" }
    }))
    .unwrap();
    match tl.request {
        Request::Window(WindowCommand::GuiTimeline { options, .. }) => {
            assert_eq!(options.scrollbar_mode, Some(ScrollbarMode::Filmstrip));
            assert_eq!(options.offline_compare, Some(OfflineCompare::Difference));
        }
        other => panic!("unexpected {other:?}"),
    }

    let wf = Envelope::from_json(json!({
        "method": "gui.timeline",
        "params": { "waveform_style": "tonal" }
    }))
    .unwrap();
    match wf.request {
        Request::Window(WindowCommand::GuiTimeline { options, .. }) => {
            assert_eq!(
                options.waveform_style,
                Some(vidcut_commands::WaveformStyle::Tonal)
            );
        }
        other => panic!("unexpected {other:?}"),
    }

    let off = Envelope::from_json(json!({
        "method": "gui.offline_ref",
        "params": { "compare": "mix", "position": 0.35, "invert": true }
    }))
    .unwrap();
    match off.request {
        Request::Window(WindowCommand::GuiOfflineRef {
            compare,
            position,
            invert,
        }) => {
            assert_eq!(compare, Some(OfflineCompare::Mix));
            assert_eq!(position, Some(0.35));
            assert_eq!(invert, Some(true));
        }
        other => panic!("unexpected {other:?}"),
    }

    let show = Envelope::from_json(json!({
        "method": "gui.show",
        "params": { "panel": "offline" }
    }))
    .unwrap();
    assert!(matches!(
        show.request,
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::Offline,
            ..
        }))
    ));
}

fn send_req(
    f: &mut crate::test_support::Fixture,
    method: &str,
    params: serde_json::Value,
) -> vidcut_base::error::Result<vidcut_commands::Response> {
    let req = vidcut_commands::Envelope::from_json(serde_json::json!({
        "method": method,
        "params": params
    }))
    .unwrap();
    f.env.apply_with_env(&mut f.editor, req, None)
}

#[test]
fn removing_media_linked_only_as_offline_ref_keeps_it_valid_until_unlinked() {
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(10.0, true)]);
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    let open = f.editor.project().open_id().unwrap();
    send_req(&mut f, "timeline.set", json!({ "offline_ref": "m1" })).unwrap();
    let info = send_req(&mut f, "media.get", json!({ "media": "m1" })).unwrap();
    assert_eq!(info.result_public_json()["used_by"], json!([open]));

    send_req(&mut f, "media.remove", json!({ "media": "m1" })).unwrap();
    assert!(f.editor.project().files_used().contains(&m1));
    assert!(f.editor.project().media(m1).unwrap().removed);
    assert!(vidcut_edit::validate::violations(f.editor.project(), &f.sheet()).is_empty());

    send_req(&mut f, "timeline.new", json!({ "name": "Timeline 2" })).unwrap();
    assert!(f.editor.project().files_used().contains(&m1));
    assert!(vidcut_edit::validate::violations(f.editor.project(), &f.sheet()).is_empty());

    send_req(
        &mut f,
        "timeline.set",
        json!({ "timeline": open, "offline_ref": "" }),
    )
    .unwrap();
    assert!(f.editor.project().media(m1).is_none());
    assert!(vidcut_edit::validate::violations(f.editor.project(), &f.sheet()).is_empty());
}

#[test]
fn otio_import_offline_ref_skips_matte_pool_items() {
    use crate::editor::{Editor, History};
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_interop::otio::{self, Locations};
    use vidcut_project::model::{Matte, OfflineRef};

    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    let _ = f.append("m1", 0, 60);
    send_req(&mut f, "timeline.set", json!({ "offline_ref": "m2" })).unwrap();
    let exported = otio::export(
        f.editor.project(),
        &f.sheet(),
        "Timeline 1",
        None,
        Locations::Absolute,
    )
    .unwrap();

    let mut dest = Fixture::new(&[(10.0, true), (10.0, true)]);
    let mut p = dest.editor.project().clone();
    let m2 = p.media.iter().nth(1).unwrap().id;
    let mut matte = p.media(m2).unwrap().clone();
    matte.id = p.alloc_media_id();
    matte.matte = Some(Matte { of: None });
    p.media.push(matte);
    dest.editor = Editor::new(p, History::default());

    send_req(
        &mut dest,
        "timeline.import",
        json!({ "otio": exported, "name": "Imported" }),
    )
    .unwrap();
    assert_eq!(
        dest.editor.project().offline_ref(),
        Some(&OfflineRef {
            media: m2,
            offset: 0,
            offset_locked: false,
        })
    );
}
