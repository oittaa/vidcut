use super::diff::{moved_only, project_change, to_json, undo_step};
use super::state::over;

use crate::model::Marker;

#[test]
fn past_the_limit_all_but_90_percent_of_it_go() {
    assert_eq!(over((1 << 17) + 1), 13108);
}

#[test]
fn a_marker_that_only_moved_changes_only_its_time() {
    let marker = |at| Marker {
        id: "k1".into(),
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
    use crate::model::{ColorGroup, GradeNode, Project, Settings, SharedNode, Still, StillSource};

    let mut base = Project::new(Settings::default());
    let tl = base.new_timeline("T1".into(), String::new());
    base.add_timeline(tl);
    base.stills.push(Still {
        id: "s1".into(),
        album: "a1".into(),
        clip: "c1".into(),
        timeline: "t1".into(),
        frame: 0,
        track: 1,
        shot: 1,
        layers: 1,
        source: StillSource {
            first: 0,
            last: 24,
            at: 0,
            origin: 0.0,
        },
        grade: None,
        timeline_grade: None,
        label: "look".into(),
        picture: "s1.exr".into(),
        timeline_mode: false,
    });
    base.shared_nodes.push(SharedNode {
        number: 1,
        node: GradeNode::corrector(None, [0.0, 0.0], [1920.0, 1080.0]).shared_part(),
    });
    base.color_groups.push(ColorGroup {
        id: "cg1".into(),
        name: "G1".into(),
        pre: None,
        post: None,
        versions: None,
    });

    let mut edited = base.clone();
    edited.markers.push(Marker {
        id: "k1".into(),
        at: 12,
        duration: 1,
        name: "m".into(),
        color: "blue".into(),
        note: String::new(),
        keywords: Vec::new(),
    });
    edited.next_id.marker += 1;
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
    use super::media::project_set;
    use crate::model::{LoudnessScale, Project, Scaling, Settings};
    use crate::request::ProjectSet;
    use crate::test_support::FakeEnv;

    let mut p = Project::new(Settings::default());
    let set = ProjectSet {
        ripple_on: Some(true),
        position_lock: Some(true),
        scaling: Some(Scaling::Fill),
        loudness_scale: Some(LoudnessScale::Ebu18),
        ..Default::default()
    };
    project_set(&mut p, &set, &FakeEnv::default()).unwrap();
    assert!(p.settings.ripple_on);
    assert!(p.settings.position_lock);
    assert_eq!(p.settings.scaling, Scaling::Fill);
    assert_eq!(p.settings.loudness_scale, LoudnessScale::Ebu18);
}

#[test]
fn grade_link_made_only_edit_produces_change_and_round_trips() {
    use super::diff::changed;
    use crate::model::{Grade, GradeLink, Project, Settings};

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
fn project_set_rejects_fps_change_when_timelines_exist() {
    use super::media::project_set;
    use crate::model::{Project, Settings};
    use crate::request::ProjectSet;
    use crate::test_support::FakeEnv;
    use crate::time::Rational;

    let mut p = Project::new(Settings::default());
    let tl = p.new_timeline("T1".into(), String::new());
    p.add_timeline(tl);
    let err = project_set(
        &mut p,
        &ProjectSet {
            fps: Some(Rational::new(24, 1).unwrap()),
            ..Default::default()
        },
        &FakeEnv::default(),
    )
    .unwrap_err();
    assert_eq!(
        err.message,
        "the project frame rate can only change while the project has no timelines"
    );
}

#[test]
fn edit_copy_with_timeline_reads_inactive_timeline_without_switching() {
    use crate::request::Envelope;
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(10.0, true)]);
    let t1 = f.editor.project().open_id().unwrap().to_string();
    let make = Envelope::from_json(json!({
        "method": "timeline.new",
        "params": { "name": "Source" }
    }))
    .unwrap();
    let _ = f.editor.apply(make, &f.env, None).unwrap();
    let t2 = f.editor.project().open_id().unwrap().to_string();
    let c = f.append("m1", 0, 30);
    let back = Envelope::from_json(json!({
        "method": "timeline.open",
        "params": { "timeline": t1 }
    }))
    .unwrap();
    let _ = f.editor.apply(back, &f.env, None).unwrap();

    let copy = Envelope::from_json(json!({
        "method": "edit.copy",
        "params": { "clips": [c], "timeline": t2 }
    }))
    .unwrap();
    let copied = f.editor.apply(copy, &f.env, None).unwrap();
    assert_eq!(copied.result["clips"].as_array().unwrap().len(), 2);
    assert_eq!(f.editor.project().open_id(), Some(t1.as_str()));
}

#[test]
fn media_marks_on_timeline_undo_and_sync_nested() {
    use crate::request::Envelope;
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(10.0, true)]);
    let t1 = f.editor.project().open_id().unwrap().to_string();
    let make = Envelope::from_json(json!({
        "method": "timeline.new",
        "params": { "name": "Source" }
    }))
    .unwrap();
    let _ = f.editor.apply(make, &f.env, None).unwrap();
    let t2 = f.editor.project().open_id().unwrap().to_string();
    let _ = f.append("m1", 0, 60);
    let back = Envelope::from_json(json!({
        "method": "timeline.open",
        "params": { "timeline": t1 }
    }))
    .unwrap();
    let _ = f.editor.apply(back, &f.env, None).unwrap();

    let set = Envelope::from_json(json!({
        "method": "media.marks.set",
        "params": { "timeline": t2, "in": "10f", "out": "40f" }
    }))
    .unwrap();
    let _ = f.editor.apply(set, &f.env, None).unwrap();
    let p = f.editor.project();
    let k = p.compound(&t2).unwrap();
    assert_eq!(crate::ops::nested::span(p, k), (10, 40));

    let undo = Envelope::from_json(json!({ "method": "history.undo", "params": {} })).unwrap();
    let _ = f.editor.apply(undo, &f.env, None).unwrap();
    let p = f.editor.project();
    let k = p.compound(&t2).unwrap();
    assert_eq!(crate::ops::nested::span(p, k), (0, 60));

    let redo = Envelope::from_json(json!({ "method": "history.redo", "params": {} })).unwrap();
    let _ = f.editor.apply(redo, &f.env, None).unwrap();
    let p = f.editor.project();
    let k = p.compound(&t2).unwrap();
    assert_eq!(crate::ops::nested::span(p, k), (10, 40));

    let clear = Envelope::from_json(json!({
        "method": "media.marks.clear",
        "params": { "timeline": t2 }
    }))
    .unwrap();
    let _ = f.editor.apply(clear, &f.env, None).unwrap();
    let p = f.editor.project();
    let k = p.compound(&t2).unwrap();
    assert_eq!(crate::ops::nested::span(p, k), (0, 60));
}

#[test]
fn edit_paste_exact_tracks_ignores_auto_select_off() {
    use crate::request::Envelope;
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(10.0, true)]);
    let c = f.append("m1", 0, 30);
    let add = Envelope::from_json(json!({
        "method": "track.add",
        "params": { "kind": "video" }
    }))
    .unwrap();
    let _ = f.editor.apply(add, &f.env, None).unwrap();
    let off = Envelope::from_json(json!({
        "method": "track.set",
        "params": { "track": "V2", "auto_select": false }
    }))
    .unwrap();
    let _ = f.editor.apply(off, &f.env, None).unwrap();

    let copy = Envelope::from_json(json!({
        "method": "edit.copy",
        "params": { "clips": [c] }
    }))
    .unwrap();
    let mut clips = f.editor.apply(copy, &f.env, None).unwrap().result["clips"].clone();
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
    let pasted = f.editor.apply(paste, &f.env, None).unwrap();
    let id = pasted.result["clips"][0].as_str().unwrap();
    let (ti, _) = f.editor.project().find_clip(id).unwrap();
    assert_eq!(f.editor.project().tracks[ti].id, "V2");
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
    let v1_end = p.track("V1").unwrap().clips.iter().map(|c| c.end()).max();
    let v2_end = p.track("V2").unwrap().clips.iter().map(|c| c.end()).max();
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
    let v1: Vec<(i64, i64)> = p
        .track("V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.start, c.end()))
        .collect();
    let v2: Vec<(i64, i64)> = p
        .track("V2")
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
    let id = pasted.result["clips"][0].as_str().unwrap();
    let clip = f.editor.project().clip(id).unwrap();
    assert_eq!((clip.start, clip.duration), (10, 25));
}

#[test]
fn edit_cut_range_across_respects_position_lock_and_lift() {
    use crate::Envelope;
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(10.0, false)]);
    f.append("m1", 0, 60);
    f.ok(json!({ "method": "project.set", "params": { "position_lock": true } }));
    let req = Envelope::from_json(json!({
        "method": "edit.cut",
        "params": { "range": "10f..30f", "auto_select": true, "across": true }
    }))
    .unwrap();
    let cut = f.editor.apply(req, &f.env, Some(50)).unwrap();
    assert!(cut.result.get("playhead").is_none());
    let v1: Vec<(i64, i64)> = f
        .editor
        .project()
        .track("V1")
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
    let cut = f2.editor.apply(req, &f2.env, Some(50)).unwrap();
    assert!(cut.result.get("playhead").is_none());
    let v1: Vec<(i64, i64)> = f2
        .editor
        .project()
        .track("V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.start, c.end()))
        .collect();
    assert_eq!(v1, vec![(0, 10), (30, 60)]);
}

#[test]
fn project_and_timeline_resize_filter_round_trip() {
    use crate::model::ResizeFilter;
    use crate::request::Envelope;
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(4.0, false)]);
    let _ = f.append("m1", 0, 30);
    assert_eq!(f.editor.project().resize_filter(), ResizeFilter::Sharper);
    let set_proj = Envelope::from_json(json!({
        "method": "project.set",
        "params": { "resize_filter": "lanczos" }
    }))
    .unwrap();
    let _ = f.editor.apply(set_proj, &f.env, None).unwrap();
    assert_eq!(f.editor.project().resize_filter(), ResizeFilter::Lanczos);
    let plan = crate::render::flatten_video(f.editor.project(), 0, 1).unwrap();
    assert_eq!(plan.resize_filter, ResizeFilter::Lanczos);
    let new_tl = Envelope::from_json(json!({
        "method": "timeline.new",
        "params": { "name": "BoxTL", "own": { "resize_filter": "box" } }
    }))
    .unwrap();
    let _ = f.editor.apply(new_tl, &f.env, None).unwrap();
    assert_eq!(f.editor.project().resize_filter(), ResizeFilter::Box);
    let own_plan = crate::render::flatten_video(f.editor.project(), 0, 1).unwrap();
    assert_eq!(own_plan.resize_filter, ResizeFilter::Box);
}
