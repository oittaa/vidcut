use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::store::Store;
use crate::test_support::Fixture;
use vidcut_commands::Envelope;
use vidcut_edit::ops::clip_filter;
use vidcut_project::lookup;
use vidcut_project::model::{
    ClipFilter, ClipId, Composition, Grade, GradeNode, GradeTool, MagicMask, MaskClick, Matte,
    MatteNode, Node, Picture, RenderRange, Stabilization, Stabilized, Stabilizing, Tool, Tracker,
    WindowTrack,
};

fn req(f: &mut Fixture, method: &str, params: Value) -> Value {
    f.ok(json!({ "method": method, "params": params })).result
}

fn ids(f: &Fixture, filter: &ClipFilter) -> Vec<ClipId> {
    let p = f.editor.project();
    lookup::clip_filter::strip(p, &p.open_sheet(), Some(filter), 0)
        .into_iter()
        .map(|(_, c)| c.id)
        .collect()
}

fn ids_at(f: &Fixture, filter: &ClipFilter, now_ms: u64) -> Vec<ClipId> {
    let p = f.editor.project();
    lookup::clip_filter::strip_at(p, &p.open_sheet(), Some(filter), now_ms)
        .into_iter()
        .map(|(_, c)| c.id)
        .collect()
}

#[test]
fn selected_clips_filter_snapshots_chosen_ids_and_remaps_on_duplicate() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let _c2 = f.append("m1", 25, 50);
    let c3 = f.append("m1", 50, 75);
    let filter = ClipFilter::Selected {
        clips: vec![c1, c3],
    };
    req(&mut f, "timeline.set", json!({ "clip_filter": filter }));
    assert_eq!(ids(&f, &filter), vec![c1, c3]);
    let copy = req(&mut f, "timeline.duplicate", json!({}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    req(&mut f, "timeline.open", json!({ "timeline": copy }));
    let p = f.editor.project();
    let copy_filter = p.timeline().unwrap().clip_filter.clone();
    let shown: Vec<ClipId> = lookup::clip_filter::strip(p, &p.open_sheet(), Some(&copy_filter), 0)
        .into_iter()
        .map(|(_, c)| c.id)
        .collect();
    assert_eq!(shown.len(), 2);
    assert_eq!(
        copy_filter,
        ClipFilter::Selected {
            clips: shown.clone(),
        }
    );
}

#[test]
fn common_source_filter_resolves_playhead_media_and_stays_fixed() {
    let mut f = Fixture::new(&[(10.0, false), (10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let _c2 = f.append("m2", 0, 25);
    let c3 = f.append("m1", 25, 50);
    let env = Envelope::from_json(json!({
        "method": "timeline.set",
        "params": { "clip_filter": { "kind": "common_source" } }
    }))
    .unwrap();
    f.editor
        .apply(env, &f.env.settings(), Some(10), 0, |_| Ok(()))
        .unwrap();
    let active = f.editor.project().timeline().unwrap().clip_filter.clone();
    assert_eq!(
        active,
        ClipFilter::CommonSource {
            media: Some(f.editor.project().media.iter().next().unwrap().id),
            compound: None,
        }
    );
    assert_eq!(ids(&f, &active), vec![c1, c3]);
}

#[test]
fn common_source_filter_matches_compound_clips_sharing_definition() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let _c2 = f.append("m1", 25, 50);
    let made = req(&mut f, "edit.compound", json!({ "clips": [c1] }));
    let k1 = ClipId::deserialize(&made["clips"][0]).unwrap();
    let cid = f
        .editor
        .project()
        .clip(&f.sheet(), k1)
        .unwrap()
        .compound()
        .unwrap();
    let k2 = ClipId::deserialize(
        &req(
            &mut f,
            "edit.append",
            json!({ "compound": cid, "range": "0f..25f" }),
        )["clip"],
    )
    .unwrap();
    let filter = ClipFilter::CommonSource {
        media: None,
        compound: Some(cid),
    };
    assert_eq!(ids(&f, &filter), vec![k1, k2]);
}

#[test]
fn tracked_filter_counts_stabilization_and_window_track_not_composition_tracker() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let c2 = f.append("m1", 25, 50);
    let c3 = f.append("m1", 50, 75);
    let c4 = f.append("m1", 75, 100);
    let mut p = f.editor.project().clone();
    let frame = p.frame_size();
    let set_pic = |p: &mut vidcut_project::Project, id: ClipId, pic: Picture| {
        let (ti, ci) = p.find_clip(&p.open_sheet(), id).unwrap();
        p.tracks_mut(&p.open_sheet()).clip_mut(ti, ci).picture = Some(pic.into());
    };
    set_pic(
        &mut p,
        c1,
        Picture {
            stabilization: Some(Stabilization {
                values: Stabilizing::default(),
                off: false,
                made: Some(Stabilized {
                    with: Stabilizing::default(),
                    first: 0,
                    frames: Arc::new(vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]]),
                }),
            }),
            ..Picture::default()
        },
    );
    let mut g = Grade::usual(frame);
    g.nodes[0].windows[0].track = Some(WindowTrack {
        first: 0,
        matrices: Arc::new(vec![Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])]),
    });
    set_pic(
        &mut p,
        c2,
        Picture {
            grade: Some(g),
            ..Picture::default()
        },
    );
    set_pic(
        &mut p,
        c3,
        Picture {
            composition: Some(Composition {
                nodes: vec![Node::new(
                    "Tracker1",
                    Tool::Tracker(Tracker::made()),
                    [0.0, 0.0],
                )],
                loop_play: true,
                ping_pong: false,
                start: 0,
            }),
            ..Picture::default()
        },
    );
    set_pic(
        &mut p,
        c4,
        Picture {
            stabilization: Some(Stabilization {
                values: Stabilizing::default(),
                off: false,
                made: None,
            }),
            ..Picture::default()
        },
    );
    let shown: Vec<ClipId> =
        lookup::clip_filter::strip(&p, &p.open_sheet(), Some(&ClipFilter::Tracked), 0)
            .into_iter()
            .map(|(_, c)| c.id)
            .collect();
    assert_eq!(shown, vec![c1, c2]);
}

#[test]
fn unrendered_filter_marks_clips_rendered_and_clears_on_grade_change() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let c2 = f.append("m1", 25, 50);
    let job = req(
        &mut f,
        "render.add",
        json!({ "output": "/out", "per_clip": true }),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (undo_before, _) = f.editor.history_counts();
    req(
        &mut f,
        "render.ended",
        json!({
            "job": job,
            "status": { "state": "completed", "seconds": 1.0 },
            "rendered_clips": [c1],
        }),
    );
    assert_eq!(f.editor.history_counts().0, undo_before);
    assert_eq!(ids(&f, &ClipFilter::Unrendered), vec![c2]);
    req(
        &mut f,
        "grade.set",
        json!({ "clips": c1, "lift": [0.1, 0.0, 0.0, 0.0] }),
    );
    assert_eq!(ids(&f, &ClipFilter::Unrendered), vec![c1, c2]);
    req(&mut f, "history.undo", json!({ "steps": 1 }));
    assert_eq!(ids(&f, &ClipFilter::Unrendered), vec![c2]);
}

#[test]
fn trim_move_and_job_removal_keep_clip_rendered() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 50);
    let job = req(
        &mut f,
        "render.add",
        json!({ "output": "/out", "per_clip": true }),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    req(
        &mut f,
        "render.ended",
        json!({
            "job": job,
            "status": { "state": "completed", "seconds": 1.0 },
            "rendered_clips": [c1],
        }),
    );
    req(
        &mut f,
        "edit.trim",
        json!({ "clip": c1, "edge": "tail", "by": "-5f" }),
    );
    req(
        &mut f,
        "edit.move",
        json!({ "clips": [c1], "to": "60f", "mode": "overwrite" }),
    );
    req(&mut f, "render.remove", json!({ "jobs": [job] }));
    assert_eq!(ids(&f, &ClipFilter::Unrendered), Vec::<ClipId>::new());
}

#[test]
fn cancelled_render_ended_marks_completed_clips_rendered() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let c2 = f.append("m1", 25, 50);
    let job = req(
        &mut f,
        "render.add",
        json!({ "output": "/out", "per_clip": true }),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    req(
        &mut f,
        "render.ended",
        json!({
            "job": job,
            "status": { "state": "cancelled" },
            "rendered_clips": [c1, c2],
        }),
    );
    assert_eq!(ids(&f, &ClipFilter::Unrendered), Vec::<ClipId>::new());
}

#[test]
fn store_reload_after_render_ended_keeps_rendered_without_external_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let job = req(
        &mut f,
        "render.add",
        json!({ "output": "/out", "per_clip": true }),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let store = Store::create(&path, f.editor.project()).unwrap();
    let before = crate::store::load_editor(&store)
        .unwrap()
        .history_counts()
        .0;
    let ended = Envelope::from_json(json!({
        "method": "render.ended",
        "params": {
            "job": job,
            "status": { "state": "completed", "seconds": 0.5 },
            "rendered_clips": [c1],
        }
    }))
    .unwrap();
    crate::store::transact_editor(&store, |ed| {
        ed.apply(ended, &f.env.settings(), None, 0, |_| Ok(()))
    })
    .unwrap();
    let loaded = crate::store::load_editor(&store).unwrap();
    assert_eq!(loaded.history_counts().0, before);
    assert!(
        loaded
            .project()
            .clip(&loaded.project().open_sheet(), c1)
            .unwrap()
            .rendered
    );
}

#[test]
fn modified_clips_filter_respects_hour_window_and_ignores_trim_and_zoom() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let c2 = f.append("m1", 25, 50);
    let c3 = f.append("m1", 50, 75);
    req(
        &mut f,
        "grade.set",
        json!({ "clips": c1, "lift": [0.1, 0.0, 0.0, 0.0] }),
    );
    req(
        &mut f,
        "edit.trim",
        json!({ "clip": c2, "edge": "tail", "by": "-5f" }),
    );
    req(
        &mut f,
        "picture.set",
        json!({ "clips": [c3], "zoom": [1.5, 1.5] }),
    );
    let p = f.editor.project();
    let t = p.clip(&p.open_sheet(), c1).unwrap().grade_modified.unwrap();
    assert!(
        p.clip(&p.open_sheet(), c2)
            .unwrap()
            .grade_modified
            .is_none()
    );
    assert!(
        p.clip(&p.open_sheet(), c3)
            .unwrap()
            .grade_modified
            .is_none()
    );
    assert_eq!(
        ids_at(&f, &ClipFilter::Modified { hours: 1 }, t + 3_599_000),
        vec![c1]
    );
    assert_eq!(
        ids_at(&f, &ClipFilter::Modified { hours: 1 }, t + 3_600_001),
        Vec::<ClipId>::new()
    );
    assert_eq!(
        ids_at(&f, &ClipFilter::Modified { hours: 2 }, t + 3_600_001),
        vec![c1]
    );
    f.err(json!({
        "method": "timeline.set",
        "params": { "clip_filter": { "kind": "modified", "hours": 5 } }
    }));
}

#[test]
fn flagged_clips_filter_matches_none_any_and_specific_color() {
    let mut f = Fixture::new(&[(10.0, false), (10.0, false), (10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let c2 = f.append("m2", 0, 25);
    let c3 = f.append("m3", 0, 25);
    req(
        &mut f,
        "media.flags.add",
        json!({ "media": "m1", "color": "blue" }),
    );
    req(
        &mut f,
        "media.flags.add",
        json!({ "media": "m2", "color": "red" }),
    );
    assert_eq!(ids(&f, &ClipFilter::NoFlag), vec![c3]);
    assert_eq!(ids(&f, &ClipFilter::Flagged { color: None }), vec![c1, c2]);
    assert_eq!(
        ids(
            &f,
            &ClipFilter::Flagged {
                color: Some("blue".into()),
            }
        ),
        vec![c1]
    );
    f.err(json!({
        "method": "timeline.set",
        "params": { "clip_filter": { "kind": "flagged", "color": "neon" } }
    }));
}

#[test]
fn grouped_filter_matches_members_and_resets_when_group_removed() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let c2 = f.append("m1", 25, 50);
    let c3 = f.append("m1", 50, 75);
    let g1_text = req(&mut f, "color_group.add", json!({ "clips": [c1, c3] }))["group"]
        .as_str()
        .unwrap()
        .to_string();
    let g1 = f
        .editor
        .project()
        .color_groups
        .iter()
        .find(|g| g.id.to_string() == g1_text)
        .unwrap()
        .id;
    req(&mut f, "color_group.add", json!({ "clips": [c2] }));
    let filter = ClipFilter::Grouped { group: g1 };
    req(
        &mut f,
        "timeline.set",
        json!({ "clip_filter": filter, "render": "filtered" }),
    );
    assert_eq!(ids(&f, &filter), vec![c1, c3]);
    req(&mut f, "color_group.remove", json!({ "group": g1 }));
    let t = f.editor.project().timeline().unwrap();
    assert_eq!(t.clip_filter, ClipFilter::All);
    assert_eq!(t.render, RenderRange::InOut);
}

#[test]
fn creating_ungraded_color_group_keeps_rendered_and_does_not_mark_modified() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let job = req(
        &mut f,
        "render.add",
        json!({ "output": "/out", "per_clip": true }),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    req(
        &mut f,
        "render.ended",
        json!({
            "job": job,
            "status": { "state": "completed", "seconds": 0.5 },
            "rendered_clips": [c1],
        }),
    );
    let g1_text = req(&mut f, "color_group.add", json!({ "clips": [c1] }))["group"]
        .as_str()
        .unwrap()
        .to_string();
    let g1 = f
        .editor
        .project()
        .color_groups
        .iter()
        .find(|g| g.id.to_string() == g1_text)
        .unwrap()
        .id;
    assert!(f.editor.project().clip(&f.sheet(), c1).unwrap().rendered);
    assert!(
        f.editor
            .project()
            .clip(&f.sheet(), c1)
            .unwrap()
            .grade_modified
            .is_none()
    );
    req(
        &mut f,
        "grade.set",
        json!({ "clips": c1, "group": "pre", "lift": [0.1, 0.0, 0.0, 0.0] }),
    );
    assert!(!f.editor.project().clip(&f.sheet(), c1).unwrap().rendered);
    assert!(
        f.editor
            .project()
            .clip(&f.sheet(), c1)
            .unwrap()
            .grade_modified
            .is_some()
    );
    assert_eq!(ids(&f, &ClipFilter::Grouped { group: g1 }), vec![c1]);
}

#[test]
fn magic_mask_filter_matches_clips_with_magic_mask_in_grade() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let _c2 = f.append("m1", 25, 50);
    let mut p = f.editor.project().clone();
    let mut g = Grade::usual(p.frame_size());
    g.nodes[0].magic_mask = Some(MagicMask {
        clicks: vec![MaskClick {
            frame: 0,
            at: [0.5, 0.5],
            negative: false,
            subject: 1,
            on: true,
        }],
        ..MagicMask::default()
    });
    let (ti, ci) = p.find_clip(&p.open_sheet(), c1).unwrap();
    p.tracks_mut(&p.open_sheet()).clip_mut(ti, ci).picture = Some(
        Picture {
            grade: Some(g),
            ..Picture::default()
        }
        .into(),
    );
    let shown: Vec<ClipId> =
        lookup::clip_filter::strip(&p, &p.open_sheet(), Some(&ClipFilter::MagicMask), 0)
            .into_iter()
            .map(|(_, c)| c.id)
            .collect();
    assert_eq!(shown, vec![c1]);
}

#[test]
fn clips_in_bin_filter_matches_direct_bin_and_follows_bin_rename_and_remove() {
    let mut f = Fixture::new(&[(10.0, false), (10.0, false), (10.0, false)]);
    req(&mut f, "bins.add", json!({ "path": "Interviews/Day 1" }));
    req(
        &mut f,
        "media.move",
        json!({ "media": ["m1"], "bin": "Interviews" }),
    );
    req(
        &mut f,
        "media.move",
        json!({ "media": ["m2"], "bin": "Interviews/Day 1" }),
    );
    let c1 = f.append("m1", 0, 25);
    let _c2 = f.append("m2", 0, 25);
    let c3 = f.append("m3", 0, 25);
    let in_interviews = ClipFilter::Bin {
        bin: "Interviews".into(),
    };
    req(
        &mut f,
        "timeline.set",
        json!({ "clip_filter": in_interviews }),
    );
    assert_eq!(ids(&f, &in_interviews), vec![c1]);
    assert_eq!(ids(&f, &ClipFilter::Bin { bin: String::new() }), vec![c3]);
    req(
        &mut f,
        "bins.rename",
        json!({ "path": "Interviews", "to": "Talks" }),
    );
    assert_eq!(
        f.editor.project().timeline().unwrap().clip_filter,
        ClipFilter::Bin {
            bin: "Talks".into(),
        }
    );
    req(&mut f, "bins.remove", json!({ "path": "Talks" }));
    assert_eq!(
        f.editor.project().timeline().unwrap().clip_filter,
        ClipFilter::All
    );
}

#[test]
fn matte_nodes_filter_matches_clips_with_matte_node_in_grade() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let _c2 = f.append("m1", 25, 50);
    let mut p = f.editor.project().clone();
    let m1 = p.media.iter().next().unwrap().id;
    let mut g = Grade::usual(p.frame_size());
    g.nodes.push(GradeNode::mixer(
        GradeTool::Matte(MatteNode::new(m1, true)),
        Vec::new(),
        [0.0, 1.0],
    ));
    let (ti, ci) = p.find_clip(&p.open_sheet(), c1).unwrap();
    p.tracks_mut(&p.open_sheet()).clip_mut(ti, ci).picture = Some(
        Picture {
            grade: Some(g),
            ..Picture::default()
        }
        .into(),
    );
    let shown: Vec<ClipId> =
        lookup::clip_filter::strip(&p, &p.open_sheet(), Some(&ClipFilter::MatteNodes), 0)
            .into_iter()
            .map(|(_, c)| c.id)
            .collect();
    assert_eq!(shown, vec![c1]);
}

#[test]
fn mattes_available_filter_matches_only_clips_with_attached_clip_matte() {
    let mut f = Fixture::new(&[(10.0, false), (10.0, false), (10.0, false), (10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let _c2 = f.append("m2", 0, 25);
    let mut p = f.editor.project().clone();
    let m1 = p.media.iter().next().unwrap().id;
    let m3 = p.media.iter().nth(2).unwrap().id;
    let m4 = p.media.iter().nth(3).unwrap().id;
    p.media.get_mut(m3).unwrap().matte = Some(Matte { of: Some(m1) });
    p.media.get_mut(m4).unwrap().matte = Some(Matte { of: None });
    let shown: Vec<ClipId> =
        lookup::clip_filter::strip(&p, &p.open_sheet(), Some(&ClipFilter::MattesAvailable), 0)
            .into_iter()
            .map(|(_, c)| c.id)
            .collect();
    assert_eq!(shown, vec![c1]);
}

#[test]
fn common_source_filter_rejects_missing_clip_at_playhead() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let _c1 = f.append("m1", 0, 25);
    let env = Envelope::from_json(json!({
        "method": "timeline.set",
        "params": { "clip_filter": { "kind": "common_source" } }
    }))
    .unwrap();
    assert!(
        f.editor
            .apply(env.clone(), &f.env.settings(), None, 0, |_| Ok(()))
            .is_err()
    );
    assert!(
        f.editor
            .apply(env, &f.env.settings(), Some(100), 0, |_| Ok(()))
            .is_err()
    );
    assert_eq!(lookup::clip_filter::source_of(None), None);
}

#[test]
fn pre_clip_grade_edit_clears_rendered_and_updates_grade_modified() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let mut before = f.editor.project().clone();
    let (ti, ci) = before.find_clip(&before.open_sheet(), c1).unwrap();
    before
        .tracks_mut(&before.open_sheet())
        .clip_mut(ti, ci)
        .rendered = true;
    let mut after = before.clone();
    let mut g = Grade::usual(after.frame_size());
    if let GradeTool::Corrector(c) = &mut g.nodes[0].tool {
        c.lift = [0.1, 0.0, 0.0, 0.0];
    }
    after
        .tracks_mut(&after.open_sheet())
        .clip_mut(ti, ci)
        .picture = Some(
        Picture {
            pre_clip_grade: Some(g),
            ..Picture::default()
        }
        .into(),
    );
    clip_filter::after_edit(&before, &mut after, 9_000_000);
    let c = after.clip(&after.open_sheet(), c1).unwrap();
    assert!(!c.rendered);
    assert_eq!(c.grade_modified, Some(9_000_000));
}

#[test]
fn pre_clip_grade_counts_for_tracked_magic_mask_and_matte_nodes() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let c2 = f.append("m1", 25, 50);
    let c3 = f.append("m1", 50, 75);
    let mut p = f.editor.project().clone();
    let frame = p.frame_size();
    let m1 = p.media.iter().next().unwrap().id;
    let mut set_pre = |id: ClipId, g: Grade| {
        let (ti, ci) = p.find_clip(&p.open_sheet(), id).unwrap();
        p.tracks_mut(&p.open_sheet()).clip_mut(ti, ci).picture = Some(
            Picture {
                pre_clip_grade: Some(g),
                ..Picture::default()
            }
            .into(),
        );
    };
    let mut tracked = Grade::usual(frame);
    tracked.nodes[0].windows[0].track = Some(WindowTrack {
        first: 0,
        matrices: Arc::new(vec![Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])]),
    });
    set_pre(c1, tracked);
    let mut masked = Grade::usual(frame);
    masked.nodes[0].magic_mask = Some(MagicMask {
        clicks: vec![MaskClick {
            frame: 0,
            at: [0.5, 0.5],
            negative: false,
            subject: 1,
            on: true,
        }],
        ..MagicMask::default()
    });
    set_pre(c2, masked);
    let mut matted = Grade::usual(frame);
    matted.nodes.push(GradeNode::mixer(
        GradeTool::Matte(MatteNode::new(m1, true)),
        Vec::new(),
        [0.0, 1.0],
    ));
    set_pre(c3, matted);
    let pick = |flt| -> Vec<ClipId> {
        lookup::clip_filter::strip(&p, &p.open_sheet(), Some(&flt), 0)
            .into_iter()
            .map(|(_, c)| c.id)
            .collect()
    };
    assert_eq!(pick(ClipFilter::Tracked), vec![c1]);
    assert_eq!(pick(ClipFilter::MagicMask), vec![c2]);
    assert_eq!(pick(ClipFilter::MatteNodes), vec![c3]);
}
