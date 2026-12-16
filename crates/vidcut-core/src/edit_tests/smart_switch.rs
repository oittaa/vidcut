use crate::test_support::{Fixture, levels};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use vidcut_commands::SmartSwitchTracks;
use vidcut_edit::ops::smart_switch::{heal_group, target_groups};
use vidcut_project::analysis::Detections;
use vidcut_project::analysis::Found;
use vidcut_project::model::{ClipId, TransitionId};

fn face_detections(secs: f64, boxes: Vec<Found>) -> Arc<Detections> {
    let steps = (secs * 2.0).ceil() as usize + 1;
    Arc::new(Detections {
        pts: (0..steps).map(|i| i as f64 * 0.5).collect(),
        scene: vec![0.0; steps],
        found: (0..steps).map(|_| boxes.clone()).collect(),
    })
}

fn face_box(cx: f32, side: f32) -> Found {
    Found {
        center: [cx, 0.45],
        size: [side, side],
        rotation: 0.0,
        score: 0.95,
    }
}

fn multicam_fixture(with_faces: bool) -> Fixture {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true), (10.0, true)]);
    f.env
        .levels
        .insert(PathBuf::from("/media/1.mp4"), levels(10.0, &[(2.0, 5.0)]));
    f.env
        .levels
        .insert(PathBuf::from("/media/2.mp4"), levels(10.0, &[(5.0, 8.0)]));
    f.env
        .levels
        .insert(PathBuf::from("/media/3.mp4"), levels(10.0, &[]));
    if with_faces {
        f.env.subjects.insert(
            PathBuf::from("/media/1.mp4"),
            face_detections(10.0, vec![face_box(0.5, 0.35)]),
        );
        f.env.subjects.insert(
            PathBuf::from("/media/2.mp4"),
            face_detections(10.0, vec![face_box(0.5, 0.35)]),
        );
        f.env.subjects.insert(
            PathBuf::from("/media/3.mp4"),
            face_detections(10.0, vec![face_box(0.3, 0.16), face_box(0.7, 0.16)]),
        );
    }
    let made = f.ok(json!({
        "method": "multicam.clip",
        "params": {
            "media": ["m1", "m2", "m3"],
            "name": "Interview"
        }
    }));
    let compound = made.result["compound"].as_str().unwrap().to_string();
    f.ok(json!({
        "method": "edit.append",
        "params": { "compound": compound }
    }));
    f
}

#[test]
fn multicam_smart_switch_visual_mode_detects_wide_and_creates_undoable_edits() {
    let mut f = multicam_fixture(true);
    let before = f.editor.project().clone();
    let res = f.ok(json!({
        "method": "multicam.smart_switch",
        "params": {
            "at": "0f",
            "min_duration": 1.0,
            "delay": 0.0
        }
    }));
    assert_eq!(res.result["cuts"], json!(3));
    assert_eq!(res.result["wide_angle"], json!(3));
    let p = f.editor.project();
    let v1 = p.track(&p.open_sheet(), "V1").unwrap();
    let a1 = p.track(&p.open_sheet(), "A1").unwrap();
    let v_names: Vec<String> = v1.clips.iter().map(|c| p.clip_name(c).unwrap()).collect();
    assert_eq!(
        v_names,
        vec![
            "Interview - Angle 3",
            "Interview - Angle 1",
            "Interview - Angle 2",
            "Interview - Angle 3",
        ]
    );
    assert_eq!(a1.clips.len(), 4);
    assert_eq!(
        v1.clips.iter().map(|c| c.angle()).collect::<Vec<_>>(),
        a1.clips.iter().map(|c| c.angle()).collect::<Vec<_>>()
    );
    f.ok(json!({ "method": "history.undo" }));
    assert_eq!(
        f.editor.project().tracks(&f.sheet()),
        before.tracks(&before.open_sheet())
    );
}

#[test]
fn multicam_smart_switch_visual_mode_rejects_faceless_video() {
    let mut f = multicam_fixture(false);
    f.err(json!({
        "method": "multicam.smart_switch",
        "params": {
            "at": "0f",
            "min_duration": 1.0,
            "delay": 0.0
        }
    }));
}

#[test]
fn multicam_smart_switch_audio_only_works_without_faces() {
    let mut f = multicam_fixture(false);
    let res = f.ok(json!({
        "method": "multicam.smart_switch",
        "params": {
            "at": "0f",
            "min_duration": 1.0,
            "delay": 0.0,
            "audio_only": true
        }
    }));
    assert_eq!(res.result["cuts"], json!(1));
    assert!(res.result.get("wide_angle").is_none());
}

#[test]
fn multicam_smart_switch_video_only_leaves_audio_track_uncut() {
    let mut f = multicam_fixture(true);
    let a1_id = f.editor.project().track(&f.sheet(), "A1").unwrap().clips[0].id;
    f.ok(json!({
        "method": "multicam.smart_switch",
        "params": {
            "clips": [a1_id],
            "min_duration": 1.0,
            "delay": 0.0,
            "switch": "video"
        }
    }));
    let p = f.editor.project();
    assert_eq!(p.track(&p.open_sheet(), "V1").unwrap().clips.len(), 4);
    assert_eq!(p.track(&p.open_sheet(), "A1").unwrap().clips.len(), 1);
}

#[test]
fn multicam_smart_switch_rerun_heals_previous_through_edits() {
    let mut f = multicam_fixture(true);
    f.ok(json!({
        "method": "multicam.smart_switch",
        "params": { "at": "0f", "min_duration": 1.0, "delay": 0.0 }
    }));
    let rerun = f.ok(json!({
        "method": "multicam.smart_switch",
        "params": { "at": "0f", "min_duration": 1.0, "delay": 0.0, "audio_only": true }
    }));
    assert_eq!(rerun.result["cuts"], json!(1));
    assert_eq!(
        f.editor
            .project()
            .track(&f.sheet(), "V1")
            .unwrap()
            .clips
            .len(),
        2
    );
    assert_eq!(
        f.editor
            .project()
            .track(&f.sheet(), "A1")
            .unwrap()
            .clips
            .len(),
        2
    );
}

#[test]
fn multicam_smart_switch_handles_gap_between_two_clips_without_bridging() {
    let mut f = multicam_fixture(true);
    f.ok(json!({
        "method": "edit.split",
        "params": { "at": ["100f", "175f"] }
    }));
    let mid_id = f.editor.project().track(&f.sheet(), "V1").unwrap().clips[1].id;
    f.ok(json!({
        "method": "edit.delete",
        "params": { "clips": [mid_id], "lift": true }
    }));
    let ids: Vec<ClipId> = f
        .editor
        .project()
        .track(&f.sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.id)
        .collect();
    let res = f.ok(json!({
        "method": "multicam.smart_switch",
        "params": { "clips": ids, "min_duration": 1.0, "delay": 0.0 }
    }));
    let segs = res.result["segments"].as_array().unwrap();
    assert!(segs.iter().all(|s| {
        let a = s["start"].as_i64().unwrap();
        let b = s["end"].as_i64().unwrap();
        b <= 100 || a >= 175
    }));
}

#[test]
fn multicam_smart_switch_respects_inner_track_solo() {
    let mut f = multicam_fixture(false);
    let cid = f.editor.project().compounds[0].id.clone();
    f.ok(json!({ "method": "compound.open", "params": { "compound": cid } }));
    f.ok(json!({ "method": "track.set", "params": { "track": "A1", "solo": true } }));
    f.ok(json!({ "method": "compound.close", "params": {} }));
    let res = f.ok(json!({
        "method": "multicam.smart_switch",
        "params": { "at": "0f", "min_duration": 1.0, "delay": 0.0, "audio_only": true }
    }));
    assert_eq!(res.result["cuts"], json!(0));
    assert_eq!(
        f.editor.project().track(&f.sheet(), "V1").unwrap().clips[0].angle(),
        Some(1)
    );
}

#[test]
fn multicam_smart_switch_rejects_invalid_min_duration() {
    let mut f = multicam_fixture(false);
    f.err(json!({
        "method": "multicam.smart_switch",
        "params": { "at": "0f", "min_duration": 0.2, "audio_only": true }
    }));
}

#[test]
fn multicam_smart_switch_rejects_invalid_delay() {
    let mut f = multicam_fixture(false);
    f.err(json!({
        "method": "multicam.smart_switch",
        "params": { "at": "0f", "delay": 3.0, "audio_only": true }
    }));
}

#[test]
fn multicam_smart_switch_rejects_unknown_wide_angle() {
    let mut f = multicam_fixture(false);
    f.err(json!({
        "method": "multicam.smart_switch",
        "params": { "at": "0f", "wide_angle": "missing_cam", "audio_only": true }
    }));
}

#[test]
fn abutting_jump_cut_clips_form_separate_target_groups() {
    let mut f = multicam_fixture(false);
    let cid = f.editor.project().compounds[0].id.clone();
    let v1_id = f.editor.project().track(&f.sheet(), "V1").unwrap().clips[0].id;
    f.ok(json!({ "method": "edit.split", "params": { "at": "72f" } }));
    let second_v1 = f.editor.project().track(&f.sheet(), "V1").unwrap().clips[1].id;
    f.ok(json!({ "method": "edit.delete", "params": { "clips": [second_v1], "lift": true } }));
    f.ok(json!({
        "method": "edit.append",
        "params": { "compound": cid, "range": "200f..272f" }
    }));
    let all_v1: Vec<ClipId> = f
        .editor
        .project()
        .track(&f.sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(all_v1.len(), 2);
    assert_eq!(all_v1[0], v1_id);
    let groups = target_groups(
        f.editor.project(),
        &f.sheet(),
        &all_v1,
        None,
        SmartSwitchTracks::Both,
    )
    .unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].clips[0], all_v1[0]);
    assert_eq!(groups[1].clips[0], all_v1[1]);
}

#[test]
fn heal_group_rewrites_outgoing_transition_across_angle_cut() {
    let mut f = multicam_fixture(false);
    f.ok(json!({ "method": "edit.split", "params": { "at": "120f" } }));
    let mut p = f.editor.project().clone();
    let (left_v, right_v) = {
        let v1 = p.track(&p.open_sheet(), "V1").unwrap();
        (v1.clips[0].id, v1.clips[1].id)
    };
    *p.tracks_mut(&p.open_sheet())
        .clip_mut(0, 1)
        .angle_mut()
        .unwrap() = Some(2);
    let v1 = p.track_mut(&p.open_sheet(), "V1").unwrap();
    v1.transitions.push(vidcut_project::model::Transition {
        id: TransitionId::new(1),
        from: Some(right_v),
        to: None,
        before: 12,
        after: 0,
        otio: json!({ "OTIO_SCHEMA": "Transition.1" }).into(),
    });
    let p_sheet = &p.open_sheet();
    let kept = heal_group(&mut p, p_sheet, &[left_v, right_v]);
    assert_eq!(kept, vec![left_v]);
    let v1 = p.track(&p.open_sheet(), "V1").unwrap();
    assert_eq!(v1.clips.len(), 1);
    assert_eq!(v1.clips[0].duration, 250);
    assert_eq!(v1.transitions[0].from, Some(left_v));
}

#[test]
fn multicam_smart_switch_preserves_all_mode_audio_tracks() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true), (10.0, true)]);
    f.env
        .levels
        .insert(PathBuf::from("/media/1.mp4"), levels(10.0, &[(2.0, 5.0)]));
    f.env
        .levels
        .insert(PathBuf::from("/media/2.mp4"), levels(10.0, &[(5.0, 8.0)]));
    f.env
        .levels
        .insert(PathBuf::from("/media/3.mp4"), levels(10.0, &[]));
    let made = f.ok(json!({
        "method": "multicam.clip",
        "params": {
            "media": ["m1", "m2", "m3"],
            "audio": "all",
            "name": "Interview"
        }
    }));
    let compound = made.result["compound"].as_str().unwrap().to_string();
    f.ok(json!({
        "method": "edit.append",
        "params": { "compound": compound }
    }));
    let res = f.ok(json!({
        "method": "multicam.smart_switch",
        "params": {
            "at": "0f",
            "switch": "both",
            "min_duration": 1.0,
            "delay": 0.0,
            "audio_only": true
        }
    }));
    assert_eq!(res.result["cuts"], json!(1));
    let v1_angles: Vec<Option<u32>> = f
        .editor
        .project()
        .track(&f.sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.angle())
        .collect();
    assert_eq!(v1_angles, vec![Some(1), Some(2)]);
    for (track_id, expected_angle) in [("A1", 1), ("A2", 2), ("A3", 3)] {
        let tr = f.editor.project().track(&f.sheet(), track_id).unwrap();
        assert_eq!(tr.clips.len(), 1);
        assert_eq!(tr.clips[0].angle(), Some(expected_angle));
    }
    let explicit: Vec<ClipId> = ["V1", "A1", "A2", "A3"]
        .into_iter()
        .flat_map(|tid| {
            f.editor
                .project()
                .track(&f.sheet(), tid)
                .unwrap()
                .clips
                .iter()
                .map(|c| c.id)
        })
        .collect();
    let rerun = f.ok(json!({
        "method": "multicam.smart_switch",
        "params": {
            "clips": explicit,
            "switch": "both",
            "min_duration": 1.0,
            "delay": 0.0,
            "audio_only": true
        }
    }));
    assert_eq!(rerun.result["cuts"], json!(1));
    for (track_id, expected_angle) in [("A1", 1), ("A2", 2), ("A3", 3)] {
        let tr = f.editor.project().track(&f.sheet(), track_id).unwrap();
        assert_eq!(tr.clips.len(), 1);
        assert_eq!(tr.clips[0].angle(), Some(expected_angle));
    }
}
