use serde_json::{Value, json};

use crate::test_support::Fixture;
use vidcut_project::model::Project;

fn req(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

fn state(f: &Fixture) -> Project {
    let mut p = f.editor.project().clone();
    p.rev = 0;
    p.edited = None;
    p
}

#[test]
fn undo_and_redo_go_back_through_every_state() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true), (8.0, false)]);
    let edits = [
        req("project.set", json!({"ripple_on": false})),
        req("bins.add", json!({"path": "Interviews"})),
        req("media.move", json!({"media": "m2", "bin": "Interviews"})),
        req("media.set", json!({"media": "m1", "color": "teal"})),
        req("edit.append", json!({"media": "m1", "range": "0f..50f"})),
        req("edit.append", json!({"media": "m2", "range": "25f..75f"})),
        req("edit.append", json!({"media": "m3", "range": "0f..40f"})),
        req("edit.split", json!({"at": "20f"})),
        req(
            "edit.insert",
            json!({"media": "m2", "range": "0f..10f", "at": "60f"}),
        ),
        req(
            "edit.trim",
            json!({"clip": "c2", "edge": "tail", "by": "-5f"}),
        ),
        req(
            "markers.add",
            json!({"at": "30f", "name": "look", "color": "rose"}),
        ),
        req(
            "clip.set",
            json!({"clips": "c1", "gain_db": -3.0, "color": "pink"}),
        ),
        req("edit.change_speed", json!({"clips": "c3", "speed": 2.0})),
        req("edit.delete", json!({"clips": "c1"})),
        req(
            "track.set",
            json!({"track": "V1", "name": "Picture", "locked": true}),
        ),
    ];
    let mut states = vec![state(&f)];
    for edit in edits {
        f.ok(edit);
        states.push(state(&f));
    }
    for (i, want) in states.iter().enumerate().rev().skip(1) {
        f.ok(req("history.undo", json!({})));
        assert_eq!(&state(&f), want, "undone to state {i}");
    }
    for (i, want) in states.iter().enumerate().skip(1) {
        f.ok(req("history.redo", json!({})));
        assert_eq!(&state(&f), want, "redone to state {i}");
    }
}

fn trimmed() -> Fixture {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 50);
    f.append("m1", 100, 150);
    f
}

fn steps(f: &Fixture) -> vidcut_commands::steps::Steps {
    (*f.editor
        .history_steps(&mut crate::StepsCache::default())
        .unwrap())
    .clone()
}

#[test]
fn a_trims_label_names_the_clip_the_amount_and_the_place() {
    let mut f = trimmed();
    f.ok(req(
        "edit.trim",
        json!({"clip": "c1", "edge": "tail", "by": -12}),
    ));
    assert_eq!(
        steps(&f).undo().unwrap().label,
        "Trim the end of 1.mp4 by -12 frames at 00:00:02:00 on V1"
    );
}

#[test]
fn a_split_names_the_clip_it_cuts() {
    let mut f = trimmed();
    f.ok(req("edit.split", json!({"at": 60})));
    assert_eq!(
        steps(&f).undo().unwrap().label,
        "Split 1.mp4 at 00:00:02:10 on V1"
    );
}

#[test]
fn a_split_at_a_timecode_names_the_clip_it_cuts() {
    let mut f = trimmed();
    f.ok(req("edit.split", json!({"at": "00:00:02:10"})));
    assert_eq!(
        steps(&f).undo().unwrap().label,
        "Split 1.mp4 at 00:00:02:10 on V1"
    );
}

#[test]
fn a_split_at_the_playhead_names_the_clip_and_the_time() {
    let mut f = trimmed();
    let split = vidcut_commands::Envelope::from_json(req("edit.split", json!({"at": "playhead"})));
    f.editor.apply(split.unwrap(), &f.env, Some(60)).unwrap();
    assert_eq!(
        steps(&f).undo().unwrap().label,
        "Split 1.mp4 at 00:00:02:10 on V1"
    );
}

#[test]
fn a_ripple_delete_takes_place_where_the_clip_was() {
    let mut f = trimmed();
    f.ok(req("edit.delete", json!({"clips": "c1"})));
    let step = steps(&f).undo().cloned().unwrap();
    assert_eq!(
        serde_json::to_value(&step.spans).unwrap(),
        json!([
            {"track": "A1", "from": 0, "to": 50},
            {"track": "V1", "from": 0, "to": 50}
        ])
    );
}

#[test]
fn a_moved_clip_is_where_its_step_happened() {
    let mut f = trimmed();
    f.ok(req(
        "edit.move",
        json!({"clips": "c3", "to": 200, "mode": "overwrite"}),
    ));
    assert_eq!(*steps(&f).undo().unwrap().clips, ["c3", "c4"]);
}

#[test]
fn a_step_records_who_made_it() {
    let mut f = trimmed();
    f.ok(json!({
        "method": "bins.add",
        "params": {"path": "a"},
        "client": {"kind": "mcp", "name": "agent"},
    }));
    assert_eq!(
        serde_json::to_value(&steps(&f).undo().unwrap().by).unwrap(),
        json!({"kind": "mcp", "name": "agent"})
    );
}

#[test]
fn an_apply_lists_its_commands() {
    let mut f = trimmed();
    f.ok(req(
        "apply",
        json!({"commands": [
            {"method": "bins.add", "params": {"path": "a"}},
            {"method": "bins.add", "params": {"path": "b"}},
        ]}),
    ));
    let step = steps(&f).undo().cloned().unwrap();
    assert_eq!(
        (step.label, step.parts),
        (
            "New bin a and 1 more".to_string(),
            vec!["New bin a".to_string(), "New bin b".into()]
        )
    );
}

#[test]
fn going_to_a_step_undoes_back_to_it() {
    let mut f = trimmed();
    f.ok(req("bins.add", json!({"path": "a"})));
    f.ok(req("bins.add", json!({"path": "b"})));
    let r = f.ok(req("history.go", json!({"step": 3})));
    assert_eq!(r.result["undone"], json!(["New bin b", "New bin a"]));
}

#[test]
fn going_to_a_step_past_the_history_fails() {
    let mut f = trimmed();
    let e = f.err(req("history.go", json!({"step": 9})));
    assert_eq!(e.message, "no step 9: the undo history has 3");
}

#[test]
fn the_project_at_an_undone_step_is_as_it_was() {
    let mut f = trimmed();
    f.ok(req("edit.delete", json!({"clips": "c1"})));
    let before = f.editor.project_at(3).unwrap();
    assert_eq!(before.track("V1").unwrap().clips.len(), 2);
}

#[test]
fn history_get_numbers_the_steps_and_says_which_are_done() {
    let mut f = trimmed();
    f.ok(req("history.undo", json!({})));
    let r = f.ok(req("history.get", json!({"from": 2})));
    let listed: Vec<(Value, Value)> = r.result["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["step"].clone(), s["done"].clone()))
        .collect();
    assert_eq!(listed, [(json!(2), json!(true)), (json!(3), json!(false))]);
}

#[test]
fn going_to_a_step_cannot_be_batched() {
    let mut f = trimmed();
    let e = f.err(req(
        "apply",
        json!({"commands": [{"method": "history.go", "params": {"step": 1}}]}),
    ));
    assert_eq!(e.message, "entry 1: history.go cannot be batched");
}

#[test]
fn an_appended_range_is_named_in_timecode() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "1s..3s"}),
    ));
    assert_eq!(
        steps(&f).undo().unwrap().label,
        "Append 1.mp4 00:00:01:00\u{2013}00:00:03:00"
    );
}

#[test]
fn a_time_in_seconds_is_named_in_timecode() {
    let mut f = trimmed();
    f.ok(req("markers.add", json!({"at": "2s"})));
    assert_eq!(steps(&f).undo().unwrap().label, "Marker at 00:00:02:00");
}

#[test]
fn an_applys_parts_leave_out_its_queries() {
    let mut f = trimmed();
    f.ok(req(
        "apply",
        json!({"commands": [
            {"method": "project.get", "params": {}},
            {"method": "bins.add", "params": {"path": "a"}},
        ]}),
    ));
    assert_eq!(steps(&f).undo().unwrap().parts, ["New bin a"]);
}

#[test]
fn editing_a_cue_records_an_item_delta() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "subtitles.add",
        json!({"text": "Hello", "at": "0f", "duration": "24f"}),
    ));
    f.ok(req(
        "subtitles.set",
        json!({"cue": "q1", "text": "Updated"}),
    ));
    let val = serde_json::to_value(&f.editor.history_view(1).unwrap().undo[0].change).unwrap();
    assert_eq!(
        val["fields"]["timelines"]["items"]["changed"]["t1"]["fields"]["subtitles"]["items"]["changed"]
            ["S1"]["fields"]["cues"]["items"]["changed"]["q1"]["fields"]["text"],
        json!({"set": {"was": "Hello", "is": "Updated"}})
    );
}

#[test]
fn undoing_a_cue_edit_restores_its_previous_text() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "subtitles.add",
        json!({"text": "Hello", "at": "0f", "duration": "24f"}),
    ));
    f.ok(req(
        "subtitles.set",
        json!({"cue": "q1", "text": "Updated"}),
    ));
    f.ok(req("history.undo", json!({})));
    assert_eq!(f.editor.project().cue("q1").unwrap().text, "Hello");
}

#[test]
fn snapshot_ring_handles_undo_redo_branching_and_eviction() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let c = f.append("m1", 0, 50);
    f.ok(req("clip.set", json!({"clips": &c, "enabled": false})));
    let disabled = state(&f);
    let r = f.ok(req("history.undo", json!({})));
    assert_eq!(r.changes.modified, vec![c.clone()]);
    assert!(f.editor.project().clip(&c).unwrap().enabled);
    let r2 = f.ok(req("history.redo", json!({})));
    assert_eq!(r2.changes.modified, vec![c.clone()]);
    assert_eq!(state(&f), disabled);
    f.ok(req("history.undo", json!({})));
    f.ok(req("bins.add", json!({"path": "branch"})));
    assert!(
        f.err(req("history.redo", json!({})))
            .message
            .contains("0 available")
    );
    for i in 0..70 {
        f.ok(req("bins.add", json!({"path": format!("b{i}")})));
    }
    for _ in 0..70 {
        f.ok(req("history.undo", json!({})));
    }
    assert!(f.editor.project().bins.contains(&"branch".into()));
    f.ok(req("history.undo", json!({})));
    assert!(!f.editor.project().bins.contains(&"branch".into()));
}

#[test]
fn steps_cache_incremental_advance_matches_sqlite_across_ops() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let store = crate::Store::create(
        &path,
        &Project::new(vidcut_project::model::Settings::default()),
    )
    .unwrap();
    let mut file_id = None;
    let mut dv = None;
    let mut ed = store.load_live(&mut file_id, &mut dv).unwrap();
    let mut cache = crate::StepsCache::default();
    let env = crate::test_support::FakeEnv::default();
    let _ = ed.history_steps(&mut cache).unwrap();
    for call in [
        req("bins.add", json!({"path": "a"})),
        req("bins.add", json!({"path": "b"})),
        req("history.undo", json!({})),
        req("history.mark", json!({"step": 1, "name": "mark1"})),
        req("history.redo", json!({})),
        req("history.unmark", json!({"step": 1})),
    ] {
        let env_req = vidcut_commands::Envelope::from_json(call).unwrap();
        let out = store
            .mutate_live(&mut file_id, &mut dv, &mut ed, 0, |e| {
                e.apply(env_req, &env, None)
            })
            .unwrap();
        out.result.unwrap();
        let inc = ed.history_steps(&mut cache).unwrap();
        let fresh = ed.history_steps(&mut crate::StepsCache::default()).unwrap();
        assert_eq!(*inc, *fresh);
    }
}

#[test]
fn deferred_changes_resolve_identically_and_noop_skips_step() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..20f"}),
    ));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let store = crate::Store::create(&path, f.editor.project()).unwrap();
    let (mut fid, mut dv) = (None, None);
    let mut ed = store.load_live(&mut fid, &mut dv).unwrap();
    let rev0 = ed.project().rev;
    let noop = vidcut_commands::Envelope::from_json(req(
        "clip.set",
        json!({"clips": ["c1"], "enabled": true}),
    ))
    .unwrap();
    ed.apply(noop, &f.env, None).unwrap();
    assert_eq!(ed.project().rev, rev0);
    assert!(ed.moved().is_empty());

    let before = ed.project().clone();
    let toggle = vidcut_commands::Envelope::from_json(req(
        "clip.set",
        json!({"clips": ["c1"], "enabled": false}),
    ))
    .unwrap();
    ed.apply(toggle, &f.env, None).unwrap();
    let mut after = ed.project().clone();
    after.rev = before.rev;
    after.edited = before.edited;
    assert!(matches!(
        ed.moved().last(),
        Some(crate::editor::Moved::Deferred(_))
    ));
    let view = ed.history_view(1).unwrap();
    let expected = vidcut_project::change::Change::between(
        &serde_json::to_value(&before).unwrap(),
        &serde_json::to_value(&after).unwrap(),
    )
    .unwrap();
    assert_eq!(view.undo[0].change, expected);

    let pending = ed.take_unsent().unwrap();
    for m in &pending.moved {
        m.resolve();
    }
    let crate::BatchOutcome::Saved(ack) = store
        .save_batch(
            &mut fid,
            &mut dv,
            ed.saved_state(),
            ed.db_generation(),
            &pending.project,
            &pending.moved,
            pending.moved_count,
        )
        .unwrap()
    else {
        panic!("expected save");
    };
    ed.ack_saved(*ack);
    let reloaded = crate::Store::open(&path).unwrap().load().unwrap();
    assert_eq!(reloaded.history_view(1).unwrap().undo[0].change, expected);
}
