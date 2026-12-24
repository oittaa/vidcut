use serde::Deserialize;
use std::sync::Arc;
use vidcut_project::model::{ClipId, MotionPath, PathSample};

fn sample(frame: i64, center: [f64; 2]) -> PathSample {
    PathSample {
        frame,
        center,
        size: [0.04, 0.07],
        rotation: 0.0,
    }
}

#[test]
fn a_removed_sample_keeps_its_frame_in_the_tracked_part() {
    let mut f = crate::test_support::Fixture::new(&[(10.0, true)]);
    let clip = f.append("m1", 0, 100);
    let add = serde_json::json!({"clip": clip, "tool": "tracker"});
    f.ok(serde_json::json!({"method": "comp.add", "params": add}));
    let mut p = f.editor.project().clone();
    let p_sheet = &p.open_sheet();
    let pattern = vidcut_edit::ops::motion::pattern_mut(&mut p, p_sheet, clip, "Tracker1", 1);
    let pattern = pattern.unwrap();
    pattern.path = Some(MotionPath {
        subject: None,
        tracked: true,
        samples: Arc::new(vec![
            sample(3, [0.204888, 0.72288]),
            sample(4, [0.206483, 0.714568]),
            sample(5, [0.208103, 0.7063]),
        ]),
        tracks: vec![[3, 5]],
        bends: Vec::new(),
    });
    let change = vidcut_edit::ops::motion::PathChange {
        remove: Some(&[4]),
        ..Default::default()
    };
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::motion::set(&mut p, p_sheet, clip, ("Tracker1", 1), change).unwrap();
    let p_sheet = &p.open_sheet();
    let pattern = vidcut_edit::ops::motion::pattern_mut(&mut p, p_sheet, clip, "Tracker1", 1);
    let path = pattern.unwrap().path.clone().unwrap();
    let frames: Vec<i64> = path.samples.iter().map(|s| s.frame).collect();
    let center = path.area_at(4.0).unwrap().center;
    assert_eq!(
        (frames, path.tracks, center.map(|v| (v * 1e7).round() / 1e7)),
        (vec![3, 5], vec![[3, 5]], [0.2064955, 0.71459])
    );
}

fn tracked_fixture() -> (crate::test_support::Fixture, ClipId) {
    let mut f = crate::test_support::Fixture::new(&[(4.0, false), (4.0, false)]);
    let c1 = f.append("m1", 0, 50);
    f.ok(serde_json::json!({"method": "comp.add", "params": {"clip": c1, "tool": "tracker"}}));
    f.ok(serde_json::json!({
        "method": "motion.set",
        "params": {
            "clip": c1,
            "node": "Tracker1",
            "pattern": 1,
            "samples": [
                {"frame": 0, "center": [0.2, 0.3], "size": [0.1, 0.1], "rotation": 0.0},
                {"frame": 10, "center": [0.7, 0.6], "size": [0.2, 0.2], "rotation": 30.0}
            ]
        }
    }));
    (f, c1)
}

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn placed_with_follows(
    p: &vidcut_project::model::Project,
    id: ClipId,
) -> vidcut_plan::render::Placed {
    let clip = p.clip(&p.open_sheet(), id).unwrap();
    let mut placed = vidcut_plan::render::Placed::at(
        clip,
        clip.picture.as_deref().cloned().unwrap_or_default(),
        vidcut_plan::render::Run {
            at: 0,
            of: clip.duration,
            held: false,
        },
        clip.start,
    );
    vidcut_plan::render::attach_follows(
        p,
        &p.open_sheet(),
        clip,
        &mut placed,
        (clip.start, clip.end()),
    );
    placed
}

fn find_fixture() -> (crate::test_support::Fixture, ClipId) {
    let mut f = crate::test_support::Fixture::new(&[(4.0, false)]);
    let c1 = f.append("m1", 0, 30);
    f.ok(serde_json::json!({"method": "comp.add", "params": {"clip": c1, "tool": "tracker"}}));
    let mut p = f.editor.project().clone();
    let p_sheet = &p.open_sheet();
    let pat = vidcut_edit::ops::motion::pattern_mut(&mut p, p_sheet, c1, "Tracker1", 1).unwrap();
    pat.path = Some(MotionPath {
        subject: None,
        tracked: false,
        samples: Arc::new(vec![sample(5, [0.3, 0.4]), sample(15, [0.8, 0.7])]),
        tracks: Vec::new(),
        bends: Vec::new(),
    });
    f.editor = vidcut_edit::editor::Editor::new(p, vidcut_edit::editor::History::default());
    (f, c1)
}

fn win_center(w: &vidcut_project::model::GradeWindow, m: [f64; 9], frame: [f64; 2]) -> [f64; 2] {
    let mp = vidcut_project::window_key::on_pixels(&m, frame);
    let mid = vidcut_project::window_key::shaped(w, frame).middle;
    let x = mp[0] * mid[0] + mp[1] * mid[1] + mp[2];
    let y = mp[3] * mid[0] + mp[4] * mid[1] + mp[5];
    [r3(x / frame[0]), r3(y / frame[1])]
}

#[test]
fn title_follows_tracked_path_with_offset_scale_and_rotation() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
    let title = f.ok(serde_json::json!({
        "method": "titles.add",
        "params": {"text": "Tag", "track": "V2", "at": "0f", "duration": "20f"}
    }));
    let c2 = ClipId::deserialize(&title.result["clip"]).unwrap();
    f.ok(serde_json::json!({
        "method": "picture.set",
        "params": {
            "clips": c2,
            "follow": {
                "clip": c1,
                "node": "Tracker1",
                "pattern": 1,
                "scale": true,
                "rotation": true,
                "offset": [0.0, -0.1]
            }
        }
    }));
    let placed = placed_with_follows(f.editor.project(), c2);
    let at = |k: i64| {
        let pl = vidcut_plan::place::Placing::new(
            &[placed.after(k)],
            (1920.0, 1080.0),
            [0.0, 0.0, 1920.0, 1080.0],
            (1920.0, 1080.0),
        );
        let c = vidcut_project::place::ahead(&pl.level.back, [0.5, 0.5]);
        let r = vidcut_project::place::ahead(&pl.level.back, [0.6, 0.5]);
        let vx = [r[0] - c[0], r[1] - c[1]];
        (
            [r3(c[0] / 1920.0), r3(c[1] / 1080.0)],
            r3(vx[0].hypot(vx[1]) / 192.0),
            r3((-vx[1]).atan2(vx[0]).to_degrees()),
        )
    };
    assert_eq!(at(0), ([0.2, 0.2], 1.0, 0.0));
    assert_eq!(at(10), ([0.7, 0.5], 2.0, 30.0));
}

#[test]
fn overlay_follows_zoomed_source_path_in_relative_mode() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({
        "method": "picture.set",
        "params": {"clips": c1, "zoom": 2.0, "position": [0.6, 0.5]}
    }));
    f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
    let c2 = f.append_on("m2", "V2", 0, 20);
    f.ok(serde_json::json!({
        "method": "picture.set",
        "params": {
            "clips": c2,
            "follow": {"clip": c1, "relative": true, "reference": 0}
        }
    }));
    let placed = placed_with_follows(f.editor.project(), c2);
    let center = |k: i64| {
        let pl = vidcut_plan::place::Placing::new(
            &[placed.after(k)],
            (1920.0, 1080.0),
            [0.0, 0.0, 1920.0, 1080.0],
            (1920.0, 1080.0),
        );
        let c = vidcut_project::place::ahead(&pl.level.back, [0.5, 0.5]);
        [r3(c[0] / 1920.0), r3(c[1] / 1080.0)]
    };
    assert_eq!((center(0), center(10)), ([0.5, 0.5], [1.5, 1.1]));
}

#[test]
fn effect_polygon_mask_follows_tracked_path() {
    let (mut f, c1) = find_fixture();
    f.ok(serde_json::json!({"method": "effects.add", "params": {"clips": c1, "kind": "gaussian_blur"}}));
    f.ok(serde_json::json!({
        "method": "effects.set",
        "params": {
            "clip": c1,
            "effect": 0,
            "mask": {
                "shape": "polygon",
                "points": [[-0.1, -0.1], [0.1, -0.1], [0.0, 0.1]],
                "follow": {"clip": c1, "node": "Tracker1", "pattern": 1}
            }
        }
    }));
    let placed = placed_with_follows(f.editor.project(), c1);
    let middle = |k: i64| {
        let pl = vidcut_plan::place::Placing::new(
            &[placed.after(k)],
            (1000.0, 1000.0),
            [0.0, 0.0, 1000.0, 1000.0],
            (1000.0, 1000.0),
        );
        let fig = &pl.effects[0].masks.shapes[0].figures[0];
        [r3(fig.middle[0]), r3(fig.middle[1])]
    };
    assert_eq!((middle(5), middle(15)), ([300.0, 400.0], [800.0, 700.0]));
}

#[test]
fn effect_mask_hides_outside_find_span() {
    let (mut f, c1) = find_fixture();
    f.ok(serde_json::json!({"method": "effects.add", "params": {"clips": c1, "kind": "gaussian_blur"}}));
    f.ok(serde_json::json!({
        "method": "effects.set",
        "params": {
            "clip": c1,
            "effect": 0,
            "mask": {"shape": "polygon", "follow": {"clip": c1}}
        }
    }));
    let placed = placed_with_follows(f.editor.project(), c1);
    let pl = vidcut_plan::place::Placing::new(
        &[placed.after(2)],
        (1000.0, 1000.0),
        [0.0, 0.0, 1000.0, 1000.0],
        (1000.0, 1000.0),
    );
    assert!(pl.effects[0].masks.shapes[0].figures.is_empty());
}

#[test]
fn timeline_grade_window_follows_tracked_path() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({ "method": "grade.add", "params": { "timeline": true, "add": "serial" } }));
    f.ok(serde_json::json!({
        "method": "grade.window.set",
        "params": {
            "timeline": true,
            "node": 1,
            "window": 1,
            "on": true,
            "follow": {"clip": c1, "node": "Tracker1", "pattern": 1}
        }
    }));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 50).unwrap();
    let tw = &plan
        .timeline_grade
        .as_ref()
        .unwrap()
        .node(1)
        .unwrap()
        .windows[1];
    let track = tw.track.as_ref().unwrap();
    let frame = [1920.0, 1080.0];
    assert_eq!(
        (
            win_center(tw, track.at(0).unwrap(), frame),
            win_center(tw, track.at(10).unwrap(), frame),
        ),
        ([0.5, 0.5], [1.0, 0.8])
    );
}

#[test]
fn zoomed_clip_grade_window_compensates_edit_zoom() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({
        "method": "picture.set",
        "params": {"clips": c1, "zoom": 2.0}
    }));
    f.ok(serde_json::json!({
        "method": "grade.window.set",
        "params": {
            "clip": c1,
            "node": 1,
            "window": 2,
            "on": true,
            "follow": {"clip": c1, "node": "Tracker1", "pattern": 1, "relative": false}
        }
    }));
    let p = f.editor.project();
    let c = p.clip(&p.open_sheet(), c1).unwrap();
    let cw = &c
        .picture
        .as_ref()
        .unwrap()
        .grade
        .as_ref()
        .unwrap()
        .node(1)
        .unwrap()
        .windows[2];
    let m10 =
        vidcut_plan::render::window_follow_matrix(p, &p.open_sheet(), Some(c), cw, 10).unwrap();
    assert_eq!(win_center(cw, m10, [1920.0, 1080.0]), [0.7, 0.6]);
}

#[test]
fn retimed_clip_grade_window_follows_at_double_speed() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({
        "method": "speed.set",
        "params": {"clips": c1, "speed": 2.0, "at": "0f"}
    }));
    f.ok(serde_json::json!({
        "method": "grade.set",
        "params": {"clips": c1, "node": 1, "saturation": 0.0}
    }));
    f.ok(serde_json::json!({
        "method": "grade.window.set",
        "params": {
            "clip": c1,
            "node": 1,
            "window": 2,
            "on": true,
            "follow": {"clip": c1, "node": "Tracker1", "pattern": 1, "relative": false}
        }
    }));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 20).unwrap();
    let placed = plan.video[0]
        .layers()
        .into_iter()
        .flat_map(|(l, _)| l.placed())
        .next()
        .unwrap();
    let at5 = placed.after(5);
    let g = at5.picture.grade.as_ref().unwrap().at(at5.source as f64);
    let w = &g.node(1).unwrap().windows[2];
    let m = w.track.as_ref().unwrap().at(at5.source).unwrap();
    assert_eq!(win_center(w, m, [1920.0, 1080.0]), [0.7, 0.6]);
}

#[test]
fn reversed_clip_grade_window_follows_in_reverse() {
    let mut f = crate::test_support::Fixture::new(&[(4.0, false)]);
    let c1 = f.append("m1", 0, 11);
    f.ok(serde_json::json!({"method": "comp.add", "params": {"clip": c1, "tool": "tracker"}}));
    f.ok(serde_json::json!({
        "method": "motion.set",
        "params": {
            "clip": c1,
            "node": "Tracker1",
            "pattern": 1,
            "samples": [
                {"frame": 0, "center": [0.2, 0.3], "size": [0.1, 0.1], "rotation": 0.0},
                {"frame": 10, "center": [0.7, 0.6], "size": [0.1, 0.1], "rotation": 0.0}
            ]
        }
    }));
    f.ok(serde_json::json!({
        "method": "speed.reverse",
        "params": {"clips": c1, "backward": true, "at": "0f"}
    }));
    f.ok(serde_json::json!({
        "method": "grade.set",
        "params": {"clips": c1, "node": 1, "saturation": 0.0}
    }));
    f.ok(serde_json::json!({
        "method": "grade.window.set",
        "params": {
            "clip": c1,
            "node": 1,
            "window": 2,
            "on": true,
            "follow": {"clip": c1, "node": "Tracker1", "pattern": 1, "relative": false}
        }
    }));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 11).unwrap();
    let placed = plan.video[0]
        .layers()
        .into_iter()
        .flat_map(|(l, _)| l.placed())
        .next()
        .unwrap();
    let at = |k: i64| {
        let one = placed.after(k);
        let g = one.picture.grade.as_ref().unwrap().at(one.source as f64);
        let w = &g.node(1).unwrap().windows[2];
        let m = w.track.as_ref().unwrap().at(one.source).unwrap();
        win_center(w, m, [1920.0, 1080.0])
    };
    assert_eq!((at(0), at(10)), ([0.7, 0.6], [0.2, 0.3]));
}

#[test]
fn picture_follow_refuses_self_clip() {
    let (mut f, c1) = tracked_fixture();
    let err = f.err(serde_json::json!({
        "method": "picture.set",
        "params": {"clips": c1, "follow": {"clip": c1}}
    }));
    assert_eq!(
        err.message,
        "c1 cannot follow its own motion path: follow another clip, or use an effect mask or grade window"
    );
}

#[test]
fn picture_follow_refuses_cycle() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
    let c2 = f.append_on("m2", "V2", 0, 20);
    f.ok(serde_json::json!({"method": "comp.add", "params": {"clip": c2, "tool": "tracker"}}));
    f.ok(serde_json::json!({
        "method": "picture.set",
        "params": {"clips": c2, "follow": {"clip": c1}}
    }));
    let err = f.err(serde_json::json!({
        "method": "picture.set",
        "params": {"clips": c1, "follow": {"clip": c2}}
    }));
    assert_eq!(err.message, "following c2 from c1 makes a cycle");
}

#[test]
fn grade_window_follow_refuses_gradient_window() {
    let (mut f, c1) = tracked_fixture();
    let err = f.err(serde_json::json!({
        "method": "grade.window.set",
        "params": {"clip": c1, "node": 1, "window": 4, "follow": {"clip": c1}}
    }));
    assert_eq!(err.message, "a gradient window takes no track");
}

#[test]
fn tracker_rename_updates_color_group_window_follow() {
    let (mut f, c1) = tracked_fixture();
    let g = f.ok(serde_json::json!({
        "method": "color_group.add",
        "params": {"name": "Main", "clips": c1}
    }));
    let gid = g.result["group"].as_str().unwrap();
    f.ok(serde_json::json!({
        "method": "grade.window.set",
        "params": {
            "clip": c1,
            "group": "pre",
            "node": 1,
            "window": 2,
            "on": true,
            "follow": {"clip": c1, "node": "Tracker1", "pattern": 1}
        }
    }));
    f.ok(serde_json::json!({
        "method": "comp.rename",
        "params": {"clip": c1, "node": "Tracker1", "to": "FaceTrack"}
    }));
    let cg = f
        .editor
        .project()
        .color_groups
        .iter()
        .find(|x| x.id.to_string() == gid)
        .unwrap();
    let node = cg.pre.as_ref().unwrap().raw().node(1).unwrap().windows[2]
        .follow
        .as_ref()
        .unwrap()
        .node
        .as_str();
    assert_eq!(node, "FaceTrack");
}

#[test]
fn tracker_remove_clears_follow_on_other_clip() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
    let c2 = f.append_on("m2", "V2", 0, 20);
    f.ok(serde_json::json!({
        "method": "picture.set",
        "params": {"clips": c2, "follow": {"clip": c1, "node": "Tracker1", "pattern": 1}}
    }));
    f.ok(serde_json::json!({
        "method": "comp.remove",
        "params": {"clip": c1, "node": "Tracker1"}
    }));
    assert_eq!(
        f.editor
            .project()
            .clip(&f.sheet(), c2)
            .unwrap()
            .picture
            .as_ref()
            .and_then(|p| p.follow.as_ref()),
        None
    );
}

#[test]
fn pattern_delete_shifts_follow_index_and_undo_restores_it() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({
        "method": "comp.set",
        "params": {"clip": c1, "node": "Tracker1", "add_pattern": true}
    }));
    f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
    let c2 = f.append_on("m2", "V2", 0, 20);
    f.ok(serde_json::json!({
        "method": "picture.set",
        "params": {"clips": c2, "follow": {"clip": c1, "node": "Tracker1", "pattern": 2}}
    }));
    f.ok(serde_json::json!({
        "method": "comp.set",
        "params": {"clip": c1, "node": "Tracker1", "pattern": 1, "remove_pattern": true}
    }));
    let after = f
        .editor
        .project()
        .clip(&f.sheet(), c2)
        .unwrap()
        .picture
        .as_ref()
        .unwrap()
        .follow
        .as_ref()
        .unwrap()
        .pattern;
    f.ok(serde_json::json!({"method": "history.undo", "params": {}}));
    let undone = f
        .editor
        .project()
        .clip(&f.sheet(), c2)
        .unwrap()
        .picture
        .as_ref()
        .unwrap()
        .follow
        .as_ref()
        .unwrap()
        .pattern;
    assert_eq!((after, undone), (1, 2));
}

#[test]
fn split_retargets_self_following_mask_on_right_half() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({"method": "effects.add", "params": {"clips": c1, "kind": "gaussian_blur"}}));
    f.ok(serde_json::json!({
        "method": "effects.set",
        "params": {
            "clip": c1,
            "effect": 0,
            "mask": {"shape": "polygon", "follow": {"clip": c1}}
        }
    }));
    f.ok(serde_json::json!({"method": "edit.split", "params": {"at": "20f"}}));
    let right = &crate::test_support::track(f.editor.project(), &f.sheet(), "V1")
        .unwrap()
        .clips[1];
    let target = right.picture.as_ref().unwrap().effects[0]
        .mask
        .as_ref()
        .unwrap()
        .follow
        .as_ref()
        .unwrap()
        .clip;
    assert_eq!(target, right.id);
}

#[test]
fn timeline_duplicate_remaps_follow_clip_ids() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
    let c2 = f.append_on("m2", "V2", 0, 20);
    f.ok(serde_json::json!({
        "method": "picture.set",
        "params": {"clips": c2, "follow": {"clip": c1}}
    }));
    let dup = f.ok(serde_json::json!({
        "method": "timeline.duplicate",
        "params": {}
    }));
    let tid = dup.result["id"].as_str().unwrap();
    let copy = f
        .editor
        .project()
        .timelines
        .iter()
        .find(|t| t.id.to_string() == tid)
        .unwrap();
    let mut video = copy
        .sheet
        .tracks
        .iter()
        .filter(|t| t.kind == vidcut_project::model::TrackKind::Video);
    let v1_id = video.next().unwrap().clips.at(0).id;
    let v2_follow = video
        .next()
        .unwrap()
        .clips
        .at(0)
        .picture
        .as_ref()
        .unwrap()
        .follow
        .as_ref()
        .unwrap()
        .clip;
    assert_eq!((v1_id != c1, v2_follow), (true, v1_id));
}

#[test]
fn otio_import_remaps_picture_follow_clip_id() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
    let title = f.ok(serde_json::json!({
        "method": "titles.add",
        "params": {"text": "Hi", "track": "V2", "at": "0f", "duration": "20f"}
    }));
    let c2 = ClipId::deserialize(&title.result["clip"]).unwrap();
    f.ok(serde_json::json!({
        "method": "picture.set",
        "params": {"clips": c2, "follow": {"clip": c1, "offset": [0.05, -0.05]}}
    }));
    let otio = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "Tracked",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let mut f2 = crate::test_support::Fixture::new(&[(4.0, false)]);
    let _ = f2.append("m1", 0, 10);
    let dir = std::env::temp_dir().join(format!("vidcut-follow-pic-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tl.otio");
    std::fs::write(&path, serde_json::to_string(&otio).unwrap()).unwrap();
    f2.ok(serde_json::json!({
        "method": "timeline.import",
        "params": {"path": path, "name": "Imported"}
    }));
    let _ = std::fs::remove_dir_all(&dir);
    let p2 = f2.editor.project();
    let v1_id = crate::test_support::track(p2, &p2.open_sheet(), "V1")
        .unwrap()
        .clips
        .at(0)
        .id;
    let pf = crate::test_support::track(p2, &p2.open_sheet(), "V2")
        .unwrap()
        .clips
        .at(0)
        .clip
        .picture
        .as_ref()
        .unwrap()
        .follow
        .as_ref()
        .unwrap();
    assert_eq!(
        (v1_id != c1, pf.clip, pf.offset),
        (true, v1_id, [0.05, -0.05])
    );
}

#[test]
fn otio_import_remaps_effect_mask_follow_clip_id() {
    let (mut f, c1) = tracked_fixture();
    f.ok(serde_json::json!({"method": "effects.add", "params": {"clips": c1, "kind": "gaussian_blur"}}));
    f.ok(serde_json::json!({
        "method": "effects.set",
        "params": {
            "clip": c1,
            "effect": 0,
            "mask": {"shape": "polygon", "follow": {"clip": c1}}
        }
    }));
    let otio = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "Masked",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let mut f2 = crate::test_support::Fixture::new(&[(4.0, false)]);
    let _ = f2.append("m1", 0, 10);
    let dir = std::env::temp_dir().join(format!("vidcut-follow-mask-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tl.otio");
    std::fs::write(&path, serde_json::to_string(&otio).unwrap()).unwrap();
    f2.ok(serde_json::json!({
        "method": "timeline.import",
        "params": {"path": path, "name": "Imported"}
    }));
    let _ = std::fs::remove_dir_all(&dir);
    let p2 = f2.editor.project();
    let v1 = &crate::test_support::track(p2, &p2.open_sheet(), "V1")
        .unwrap()
        .clips
        .at(0);
    let mf = v1.picture.as_ref().unwrap().effects[0]
        .mask
        .as_ref()
        .unwrap()
        .follow
        .as_ref()
        .unwrap();
    assert_eq!((v1.id != c1, mf.clip), (true, v1.id));
}

#[test]
fn effect_mask_with_unresolved_follow_emits_no_figures() {
    let mut m =
        vidcut_project::model::EffectMask::new(vidcut_project::model::EffectMaskShape::Polygon);
    m.follow = Some(vidcut_project::model::PathFollow::new(
        vidcut_project::model::NextIds::first().alloc_clip(),
        "Tracker1".into(),
        1,
    ));
    let shaped = vidcut_project::place::Shaping::of_effect_mask(&m, None, 0, (1000.0, 1000.0));
    assert!(shaped.figures.is_empty());
}

#[test]
fn effect_mask_pinned_follow_pivots_on_mask_center() {
    let mut m =
        vidcut_project::model::EffectMask::new(vidcut_project::model::EffectMaskShape::Rectangle);
    m.center = [0.2, 0.8];
    m.follow = Some(vidcut_project::model::PathFollow {
        scale: true,
        rotation: true,
        ..vidcut_project::model::PathFollow::new(
            vidcut_project::model::NextIds::first().alloc_clip(),
            "Tracker1".into(),
            1,
        )
    });
    let fp = vidcut_project::motion::FollowedPath {
        first: 0,
        reference: vidcut_project::motion::FollowPose {
            center: [0.3, 0.4],
            size: [0.1, 0.1],
            rotation: 0.0,
        },
        poses: Arc::new(vec![Some(vidcut_project::motion::FollowPose {
            center: [0.6, 0.5],
            size: [0.2, 0.2],
            rotation: 45.0,
        })]),
        hold: true,
        position: true,
        scale: true,
        rotation: true,
        relative: false,
        offset: [0.0, 0.0],
    };
    let shaped = vidcut_project::place::Shaping::of_effect_mask(&m, Some(&fp), 0, (1000.0, 1000.0));
    assert_eq!(shaped.figures[0].middle.map(r3), [600.0, 500.0]);
}

#[test]
fn effect_ellipse_and_rectangle_masks_preserve_invert() {
    let mut e =
        vidcut_project::model::EffectMask::new(vidcut_project::model::EffectMaskShape::Ellipse);
    e.invert = true;
    let es = vidcut_project::place::Shaping::of_effect_mask(&e, None, 0, (1000.0, 500.0));
    let mut r =
        vidcut_project::model::EffectMask::new(vidcut_project::model::EffectMaskShape::Rectangle);
    r.size = [0.4, 0.2];
    let rs = vidcut_project::place::Shaping::of_effect_mask(&r, None, 0, (1000.0, 500.0));
    assert_eq!(
        (
            es.invert,
            matches!(
                es.figures[0].outline,
                vidcut_project::place::Outline::Ellipse { .. }
            ),
            matches!(
                rs.figures[0].outline,
                vidcut_project::place::Outline::Rectangle {
                    half: [200.0, 50.0],
                    ..
                }
            )
        ),
        (true, true, true)
    );
}
