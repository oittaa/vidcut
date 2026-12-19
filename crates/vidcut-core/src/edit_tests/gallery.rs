use crate::test_support::Fixture;
use serde_json::json;
use vidcut_project::lookup;
use vidcut_project::model::{Album, ClipId};

#[test]
fn powergrade_album_add_and_rename() {
    let mut f = Fixture::new(&[(4.0, false)]);
    let added = f.ok(json!({
        "method": "gallery.album.add",
        "params": { "kind": "powergrade" }
    }));
    assert_eq!(added.result["album"], "p2");
    f.ok(json!({
        "method": "gallery.album.rename",
        "params": { "album": "p2", "name": "Looks" }
    }));
    let list = f.ok(json!({ "method": "gallery.album.list", "params": {} }));
    let names: Vec<(&str, &str)> = list
        .result
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["id"].as_str().unwrap(), a["name"].as_str().unwrap()))
        .collect();
    assert_eq!(
        names,
        vec![("a1", "Stills 1"), ("p1", "PowerGrade 1"), ("p2", "Looks")]
    );
}

#[test]
fn last_powergrade_album_cannot_be_removed() {
    let mut f = Fixture::new(&[(4.0, false)]);
    assert_eq!(
        f.err(json!({ "method": "gallery.album.remove", "params": { "album": "p1" } }))
            .message,
        "the Gallery keeps one PowerGrade album at least"
    );
}

#[test]
fn moving_still_to_powergrade_returns_new_id_and_undoes() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let a = f.append("m1", 0, 50);
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "contrast": 1.4 } }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "10f" } }));
    let moved = f.ok(json!({
        "method": "gallery.move",
        "params": { "stills": "s1", "album": "p1" }
    }));
    assert_eq!(moved.result["moved"]["s1"], "pg1");
    let all = f.ok(json!({ "method": "gallery.get", "params": {} }));
    assert_eq!(all.result[0]["id"], "pg1");
    f.ok(json!({ "method": "history.undo", "params": { "steps": 1 } }));
    let after = f.ok(json!({ "method": "gallery.get", "params": {} }));
    assert_eq!(after.result[0]["id"], "s1");
}

#[test]
fn memory_to_still_copies_into_powergrade_and_undoes() {
    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 50);
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "saturation": 75.0 } }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f", "memory": "A" } }));
    let pg = f.ok(json!({
        "method": "gallery.memory.to_still",
        "params": { "memory": "A", "album": "p1" }
    }));
    assert_eq!(pg.result["still"], "pg1");
    let mems = f.ok(json!({ "method": "gallery.memory.list", "params": {} }));
    assert_eq!(mems.result[0]["slot"], "A");
    f.ok(json!({ "method": "history.undo", "params": { "steps": 1 } }));
    assert!(
        crate::Env::load_powergrades(&f.env)
            .unwrap()
            .stills
            .is_empty()
    );
}

#[test]
fn grade_apply_exact_restores_timeline_and_validates_args() {
    let mut f = Fixture::new(&[(4.0, false)]);
    f.append("m1", 0, 50);
    let orig = vidcut_project::model::Grade::usual(f.editor.project().frame_size());
    f.ok(json!({ "method": "grade.set", "params": { "timeline": true, "contrast": 1.6 } }));
    f.ok(json!({
        "method": "grade.apply",
        "params": { "grade": orig, "level": "timeline", "exact": true }
    }));
    assert!(f.editor.project().timeline_grade().is_none());
    assert_eq!(
        f.err(json!({
            "method": "grade.apply",
            "params": { "grade": orig, "level": "timeline" }
        }))
        .message,
        "`level` requires `exact`"
    );
}

#[test]
fn disk_backed_history_undoes_powergrade_move_without_clobbering_other_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let f = Fixture::new(&[(4.0, false)]);
    let store = crate::store::Store::create(&path, f.editor.project()).unwrap();
    let run = |ed: &mut crate::Editor, req: serde_json::Value| {
        ed.apply(
            vidcut_commands::Envelope::from_json(req).unwrap(),
            &f.env.settings(),
            &f.env,
            None,
        )
        .unwrap()
    };
    let mut ed = store.load().unwrap();
    let was = ed.project().clone();
    run(
        &mut ed,
        json!({ "method": "edit.append", "params": { "media": "m1", "range": "0f..50f" } }),
    );
    run(
        &mut ed,
        json!({ "method": "gallery.grab", "params": { "at": "5f" } }),
    );
    run(
        &mut ed,
        json!({ "method": "gallery.move", "params": { "stills": "s1", "album": "p1" } }),
    );
    store.save(&mut ed, &was).unwrap();

    let mut other = crate::Env::load_powergrades(&f.env).unwrap();
    let other_album = other.alloc_album_id();
    other.albums.push(Album {
        id: other_album,
        name: "Other Project".into(),
    });
    crate::Env::save_powergrades(&f.env, &other).unwrap();

    let mut ed = crate::store::Store::open(&path).unwrap().load().unwrap();
    run(
        &mut ed,
        json!({ "method": "history.undo", "params": { "steps": 1 } }),
    );
    let pg = crate::Env::load_powergrades(&f.env).unwrap();
    assert!(pg.stills.is_empty());
    assert!(pg.album(other_album).is_some());
    assert_eq!(
        run(&mut ed, json!({ "method": "gallery.get", "params": {} })).result_public_json()[0]["id"],
        "s1"
    );
}

#[test]
fn disk_backed_history_restores_powergrade_branch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let f = Fixture::new(&[(4.0, false)]);
    let store = crate::store::Store::create(&path, f.editor.project()).unwrap();
    let run = |ed: &mut crate::Editor, req: serde_json::Value| {
        ed.apply(
            vidcut_commands::Envelope::from_json(req).unwrap(),
            &f.env.settings(),
            &f.env,
            None,
        )
        .unwrap()
    };
    let mut ed = store.load().unwrap();
    let was = ed.project().clone();
    run(
        &mut ed,
        json!({ "method": "edit.append", "params": { "media": "m1", "range": "0f..50f" } }),
    );
    run(
        &mut ed,
        json!({ "method": "gallery.grab", "params": { "at": "5f" } }),
    );
    run(
        &mut ed,
        json!({ "method": "gallery.move", "params": { "stills": "s1", "album": "p1" } }),
    );
    run(
        &mut ed,
        json!({ "method": "history.undo", "params": { "steps": 1 } }),
    );
    run(
        &mut ed,
        json!({ "method": "gallery.album.add", "params": { "name": "Extra" } }),
    );
    store.save(&mut ed, &was).unwrap();

    let mut ed = crate::store::Store::open(&path).unwrap().load().unwrap();
    let h = run(&mut ed, json!({ "method": "history.get", "params": {} })).result_public_json();
    let branch = h["branches"][0]["steps"][0]["id"].as_u64().unwrap();
    run(
        &mut ed,
        json!({ "method": "history.restore", "params": { "branch": branch } }),
    );
    assert_eq!(
        run(&mut ed, json!({ "method": "gallery.get", "params": {} })).result_public_json()[0]["id"],
        "pg1"
    );
    assert_eq!(
        crate::Env::load_powergrades(&f.env).unwrap().stills.len(),
        1
    );
}

#[test]
fn timeline_mode_grab_adds_t_suffix_and_memory_preserves_it() {
    let mut f = Fixture::new(&[(4.0, false)]);
    f.append("m1", 0, 50);
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    f.ok(json!({
        "method": "gallery.grab",
        "params": { "at": "10f", "grade": "timeline" }
    }));
    f.ok(json!({
        "method": "gallery.memory.copy",
        "params": { "still": "s2", "memory": "A" }
    }));
    f.ok(json!({
        "method": "gallery.memory.to_still",
        "params": { "memory": "A" }
    }));
    let all = f.ok(json!({ "method": "gallery.get", "params": {} }));
    let numbers: Vec<&str> = all
        .result
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["number"].as_str().unwrap())
        .collect();
    assert_eq!(numbers, vec!["1.1.1", "1.1.2.T", "1.1.3.T"]);
}

#[test]
fn timeline_mode_apply_loads_body_one_and_clears_when_empty() {
    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 50);
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "saturation": 70.0 } }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    f.ok(json!({ "method": "grade.set", "params": { "timeline": true, "contrast": 1.5 } }));
    f.ok(json!({
        "method": "gallery.grab",
        "params": { "at": "10f", "grade": "timeline" }
    }));
    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": "s1", "grade": "timeline" }
    }));
    assert!(f.editor.project().timeline_grade().is_none());
    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": "s2", "grade": "timeline" }
    }));
    let tl = f.editor.project().timeline_grade().unwrap();
    assert_eq!(tl.corrector(1).unwrap().contrast, 1.5);
}

#[test]
fn timeline_mode_apply_supports_keyed_timeline_grade() {
    let mut f = Fixture::new(&[(6.0, false)]);
    f.append("m1", 0, 100);
    f.ok(json!({
        "method": "grade.keys.add",
        "params": { "timeline": true, "at": "10f", "kind": "dynamic" }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "timeline": true, "at": "10f", "contrast": 1.2 }
    }));
    f.ok(json!({
        "method": "grade.keys.add",
        "params": { "timeline": true, "at": "30f", "kind": "dynamic" }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "timeline": true, "at": "30f", "contrast": 1.8 }
    }));
    f.ok(json!({
        "method": "gallery.grab",
        "params": { "at": "20f", "grade": "timeline" }
    }));
    f.ok(json!({ "method": "grade.clear", "params": { "timeline": true } }));
    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": "s1", "grade": "timeline", "keyframes": "none" }
    }));
    let g = f.editor.project().timeline_grade().unwrap();
    assert!(g.key_frames().is_empty());
    assert_eq!(g.corrector(1).unwrap().contrast, 1.2);
    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": "s1", "grade": "timeline", "keyframes": "start_frames" }
    }));
    assert_eq!(
        f.editor.project().timeline_grade().unwrap().key_frames(),
        vec![10, 30]
    );
    f.ok(json!({
        "method": "gallery.apply",
        "params": {
            "still": "s1",
            "grade": "timeline",
            "keyframes": "current_frame",
            "at": "40f"
        }
    }));
    assert_eq!(
        f.editor.project().timeline_grade().unwrap().key_frames(),
        vec![30, 50]
    );
}

#[test]
fn apply_active_layer_replaces_only_requested_layer() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m1", 0, 50);
    f.ok(json!({
        "method": "project.set",
        "params": { "node_stack_layers": ["L1", "L2"] }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": a, "layer": 1, "gain": [2.0, 2.0, 2.0, 2.0] }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": a, "layer": 2, "lift": [0.1, 0.1, 0.1, 0.1] }
    }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": b, "layer": 1, "contrast": 1.3 }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": b, "layer": 2, "contrast": 1.7 }
    }));
    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": "s1", "clips": [b], "layer": 2 }
    }));
    let size = f.editor.project().frame_size();
    let whole = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert_eq!(whole.layer(1, size).corrector(1).unwrap().contrast, 1.3);
    assert_eq!(
        whole.layer(2, size).corrector(1).unwrap().lift,
        [0.1, 0.1, 0.1, 0.1]
    );
    assert_eq!(whole.layer(2, size).corrector(1).unwrap().contrast, 1.0);
}

#[test]
fn align_keyframes_to_current_frame_shifts_all_nodes_uniformly_on_m_2n() {
    let mut f = Fixture::new(&[(20.0, false)]);
    let a = f.append("m1", 0, 60);
    let b = f.append("m1", 300, 400);
    f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "serial", "node": 1 } }));
    for (node, frame) in [(1, 20), (1, 40), (2, 25), (2, 35)] {
        f.ok(json!({
            "method": "grade.keys.add",
            "params": { "clip": a, "node": node, "at": format!("{frame}f"), "kind": "dynamic" }
        }));
    }
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "30f" } }));
    f.ok(json!({
        "method": "gallery.apply",
        "params": {
            "still": "s1",
            "clips": [b],
            "keyframes": "current_frame",
            "at": "90f"
        }
    }));
    let g = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert_eq!(g.node(1).unwrap().key_frames(), vec![320, 340]);
    assert_eq!(g.node(2).unwrap().key_frames(), vec![325, 335]);
}

#[test]
fn align_keyframes_to_current_frame_matches_m_a10_and_m_a50() {
    let mut f = Fixture::new(&[(20.0, false)]);
    let a = f.append("m1", 0, 60);
    let b = f.append("m1", 300, 400);
    for frame in [20, 40] {
        f.ok(json!({
            "method": "grade.keys.add",
            "params": { "clip": a, "node": 1, "at": format!("{frame}f"), "kind": "dynamic" }
        }));
    }
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "10f" } }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "50f" } }));
    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": "s1", "clips": [b], "keyframes": "current_frame", "at": "90f" }
    }));
    let g1 = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert_eq!(g1.node(1).unwrap().key_frames(), vec![340, 360]);
    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": "s2", "clips": [b], "keyframes": "current_frame", "at": "90f" }
    }));
    let g2 = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert_eq!(g2.node(1).unwrap().key_frames(), vec![300, 320]);
}

#[test]
fn gallery_append_splices_onto_picture_link_and_keeps_keyframes() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m1", 0, 50);
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "saturation": 75.0 } }));
    f.ok(json!({
        "method": "grade.keys.add",
        "params": { "clip": a, "node": 1, "at": "5f", "kind": "dynamic" }
    }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    f.ok(json!({ "method": "grade.set", "params": { "clips": b, "contrast": 1.2 } }));
    f.ok(json!({ "method": "grade.add", "params": { "clip": b, "add": "serial", "node": 1 } }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": b, "node": 2, "contrast": 1.6 }
    }));
    f.ok(json!({
        "method": "gallery.append",
        "params": { "still": "s1", "clips": [b], "to_node": 2, "to_input": 0 }
    }));
    let g = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert_eq!(g.nodes.len(), 3);
    assert_eq!(g.corrector(1).unwrap().contrast, 1.2);
    assert_eq!(g.corrector(2).unwrap().saturation, 75.0);
    assert_eq!(g.node(2).unwrap().key_frames(), vec![5]);
    assert_eq!(g.corrector(3).unwrap().contrast, 1.6);
    assert_eq!(
        f.err(json!({
            "method": "gallery.append",
            "params": { "still": "s1", "clips": [b], "to_input": 0 }
        }))
        .message,
        "`to_input` requires `to_node`"
    );
}

#[test]
fn gallery_append_compound_wraps_still_and_stacked_flattens_or_bypasses() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m1", 0, 50);
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "contrast": 1.2 } }));
    f.ok(json!({
        "method": "grade.keys.add",
        "params": { "clip": a, "node": 1, "at": "10f", "kind": "static" }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": a, "node": 1, "at": "10f", "contrast": 1.9 }
    }));
    f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "serial", "node": 1 } }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": a, "node": 2, "saturation": 80.0 }
    }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    f.ok(json!({ "method": "gallery.label", "params": { "still": "s1", "label": "Film" } }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": b, "lift": [0.05, 0.05, 0.05, 0.05] }
    }));
    f.ok(json!({
        "method": "gallery.append",
        "params": { "still": "s1", "clips": [b], "compound": true }
    }));
    let g = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert_eq!(g.nodes.len(), 2);
    assert_eq!(g.node(2).unwrap().label, "Film");
    assert!(g.node(2).unwrap().tool.compound().is_some());
    let evaluated = g.at(10.0).stacked().into_owned();
    assert_eq!(evaluated.nodes.len(), 3);
    assert_eq!(evaluated.corrector(1).unwrap().lift, [0.05; 4]);
    assert_eq!(evaluated.corrector(2).unwrap().contrast, 1.9);
    assert_eq!(evaluated.corrector(3).unwrap().saturation, 80.0);
    f.ok(json!({ "method": "grade.set", "params": { "clips": b, "node": 2, "on": false } }));
    let bypassed = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap()
        .stacked()
        .into_owned();
    assert_eq!(bypassed.nodes.len(), 1);
    assert_eq!(bypassed.output.map(|l| l.node), Some(1));
}

#[test]
fn gallery_append_timeline_grade_with_keyframes_succeeds() {
    let mut f = Fixture::new(&[(6.0, false)]);
    f.append("m1", 0, 50);
    f.ok(json!({
        "method": "grade.keys.add",
        "params": { "timeline": true, "at": "15f", "kind": "dynamic" }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "timeline": true, "at": "15f", "contrast": 1.4 }
    }));
    f.ok(json!({
        "method": "gallery.grab",
        "params": { "at": "15f", "grade": "timeline" }
    }));
    f.ok(json!({
        "method": "gallery.append",
        "params": { "still": "s1", "grade": "timeline" }
    }));
    let tl = f.editor.project().timeline_grade().unwrap();
    assert_eq!(tl.nodes.len(), 2);
    assert_eq!(tl.node(2).unwrap().key_frames(), vec![15]);
}

#[test]
fn grade_ripple_to_current_group_ripples_peers_and_refuses_ungrouped() {
    let mut f = Fixture::new(&[(8.0, false)]);
    let a = f.append("m1", 0, 30);
    let b = f.append("m1", 0, 30);
    let c = f.append("m1", 0, 30);
    let d = f.append("m1", 0, 30);
    f.ok(json!({ "method": "color_group.add", "params": { "clips": [a, b, c] } }));
    let before = f
        .ok(json!({ "method": "grade.copy", "params": { "clip": a, "node": 1 } }))
        .result["settings"]
        .clone();
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": a, "node": 1, "saturation": 80.0 }
    }));
    let r = f.ok(json!({
        "method": "grade.ripple",
        "params": { "clip": a, "node": 1, "before": before, "group": true }
    }));
    assert_eq!(r.result["clips"], json!([b, c]));
    let sat = |id: ClipId| {
        lookup::grade::whole(f.editor.project(), &f.sheet(), id)
            .unwrap()
            .map_or(50.0, |g| g.corrector(1).unwrap().saturation)
    };
    assert_eq!(sat(b), 80.0);
    assert_eq!(sat(c), 80.0);
    assert_eq!(sat(d), 50.0);
    assert_eq!(
        f.err(json!({
            "method": "grade.ripple",
            "params": { "clip": d, "node": 1, "before": before, "group": true }
        }))
        .message,
        format!("{d} is in no color group")
    );
    assert_eq!(
        f.err(json!({
            "method": "grade.ripple",
            "params": {
                "clip": a,
                "node": 1,
                "before": before,
                "clips": [b],
                "group": true
            }
        }))
        .message,
        "give `clips` or `group`, not both"
    );
}

#[test]
fn grade_set_mixer_rejects_compound_and_matte_nodes() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let a = f.append("m1", 0, 40);
    let b = f.append("m1", 0, 40);
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "contrast": 1.6 } }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    f.ok(json!({
        "method": "gallery.append",
        "params": { "still": "s1", "clips": b, "compound": true }
    }));
    let matte = f.ok(json!({
        "method": "grade.add",
        "params": { "clip": b, "add": "matte", "matte": "m1" }
    }));
    let matte_node = matte.result["node"].as_u64().unwrap() as u32;
    assert_eq!(
        f.err(json!({
            "method": "grade.set",
            "params": { "clips": b, "node": 2, "mixer": "layer_mixer" }
        }))
        .message,
        "node 2 is a compound node"
    );
    assert_eq!(
        f.err(json!({
            "method": "grade.set",
            "params": { "clips": b, "node": matte_node, "mixer": "parallel_mixer" }
        }))
        .message,
        format!("node {matte_node} is a matte node")
    );
    let g = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert!(g.node(2).unwrap().tool.compound().is_some());
    assert!(matches!(
        g.node(matte_node).unwrap().tool,
        vidcut_project::model::GradeTool::Matte(_)
    ));
}

#[test]
fn compound_inner_keys_do_not_break_grade_key_frames_and_remove() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let a = f.append("m1", 0, 40);
    let b = f.append("m1", 0, 40);
    f.ok(json!({
        "method": "grade.keys.add",
        "params": { "clip": a, "node": 1, "at": "25f", "kind": "static" }
    }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    f.ok(json!({
        "method": "grade.keys.add",
        "params": { "clip": b, "node": 1, "at": "50f", "kind": "static" }
    }));
    f.ok(json!({
        "method": "gallery.append",
        "params": { "still": "s1", "clips": b, "compound": true }
    }));
    let g = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert!(g.is_keyed());
    assert_eq!(g.key_frames(), vec![10]);
    f.ok(json!({
        "method": "grade.keys.remove",
        "params": { "clip": b, "frames": g.key_frames() }
    }));
    let after = lookup::grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert!(after.key_frames().is_empty());
    assert!(after.is_keyed());
}

#[test]
fn clip_filter_finds_matte_and_tracked_nodes_inside_compound() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let a = f.append("m1", 0, 40);
    let b = f.append("m1", 0, 40);
    f.ok(json!({
        "method": "grade.add",
        "params": { "clip": a, "add": "matte", "matte": "m1" }
    }));
    let mut g = lookup::grade::whole(f.editor.project(), &f.sheet(), a)
        .unwrap()
        .unwrap();
    g.nodes[0].windows[0].track = Some(vidcut_project::model::WindowTrack {
        first: 0,
        matrices: std::sync::Arc::new(vec![Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])]),
    });
    f.ok(json!({
        "method": "grade.apply",
        "params": { "clips": a, "grade": g, "exact": true }
    }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    f.ok(json!({
        "method": "gallery.append",
        "params": { "still": "s1", "clips": b, "compound": true }
    }));
    let p = f.editor.project();
    let clip_b = p.clip(&p.open_sheet(), b).unwrap();
    assert!(vidcut_edit::ops::clip_filter::admits(
        p,
        clip_b,
        &vidcut_project::model::ClipFilter::MatteNodes
    ));
    assert!(vidcut_edit::ops::clip_filter::admits(
        p,
        clip_b,
        &vidcut_project::model::ClipFilter::Tracked
    ));
}

#[test]
fn timeline_apply_folds_and_shifts_unkeyed_window_moves() {
    let mut f = Fixture::new(&[(6.0, false)]);
    f.append("m1", 0, 60);
    f.ok(json!({
        "method": "grade.window.set",
        "params": { "timeline": true, "node": 1, "window": 0, "on": true }
    }));
    f.ok(json!({
        "method": "grade.window.set",
        "params": {
            "timeline": true,
            "node": 1,
            "window": 0,
            "at": "10f",
            "frame_mode": true,
            "pan": 15.0
        }
    }));
    f.ok(json!({
        "method": "gallery.grab",
        "params": { "at": "10f", "grade": "timeline" }
    }));
    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": "s1", "grade": "timeline", "keyframes": "none" }
    }));
    let folded = f.editor.project().timeline_grade().unwrap();
    assert!(folded.nodes[0].windows[0].moves.is_empty());
    assert_eq!(folded.nodes[0].windows[0].pan, 15.0);
    f.ok(json!({
        "method": "gallery.apply",
        "params": {
            "still": "s1",
            "grade": "timeline",
            "keyframes": "current_frame",
            "at": "25f"
        }
    }));
    let shifted = f.editor.project().timeline_grade().unwrap();
    let frames: Vec<i64> = shifted.nodes[0].windows[0]
        .moves
        .iter()
        .map(|m| m.frame)
        .collect();
    assert_eq!(frames, vec![15, 25]);
}

#[test]
fn gallery_apply_freezes_and_shifts_keyed_node_effect() {
    use vidcut_project::model::EffectKind;

    let mut f = Fixture::new(&[(6.0, false)]);
    let c1 = f.append("m1", 0, 50);
    let c2 = f.append("m1", 0, 50);
    f.ok(json!({
        "method": "grade.effect.add",
        "params": { "clip": c1, "node": 1, "kind": "gaussian_blur" }
    }));
    f.ok(json!({
        "method": "grade.effect.key",
        "params": { "clip": c1, "node": 1, "at": "0f" }
    }));
    f.ok(json!({
        "method": "grade.effect.set",
        "params": { "clip": c1, "node": 1, "at": "0f", "strength": 0.2 }
    }));
    f.ok(json!({
        "method": "grade.effect.key",
        "params": { "clip": c1, "node": 1, "at": "10f" }
    }));
    f.ok(json!({
        "method": "grade.effect.set",
        "params": { "clip": c1, "node": 1, "at": "10f", "strength": 0.8 }
    }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));

    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": "s1", "clips": [c2], "keyframes": "none" }
    }));
    let frozen_fx = f
        .editor
        .project()
        .clip(&f.sheet(), c2)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .grade
        .as_ref()
        .unwrap()
        .nodes[0]
        .effect
        .as_ref()
        .unwrap();
    assert!(frozen_fx.keys.is_empty());
    let EffectKind::GaussianBlur(b) = &frozen_fx.kind else {
        panic!("expected gaussian blur");
    };
    assert!((b.strength.unwrap() - 0.5).abs() < 1e-6);

    f.ok(json!({
        "method": "gallery.apply",
        "params": {
            "still": "s1",
            "clips": [c2],
            "keyframes": "current_frame",
            "at": "65f"
        }
    }));
    let shifted_fx = f
        .editor
        .project()
        .clip(&f.sheet(), c2)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .grade
        .as_ref()
        .unwrap()
        .nodes[0]
        .effect
        .as_ref()
        .unwrap();
    let ch = shifted_fx
        .keys
        .iter()
        .find(|c| c.value == vidcut_project::model::EffectValue::Strength)
        .unwrap();
    let frames: Vec<i64> = ch.keys.iter().map(|k| k.frame).collect();
    assert_eq!(frames, vec![10, 20]);
}

#[test]
fn gallery_export_and_import_round_trip_with_labels_and_undo() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let c = f.append("m1", 0, 60);
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": [c], "node": 1, "contrast": 1.35 }
    }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    f.ok(json!({
        "method": "gallery.label",
        "params": { "still": "s1", "label": "Warm Look" }
    }));
    f.ok(json!({
        "method": "project.set",
        "params": { "use_labels_on_still_export": true }
    }));
    let dir =
        std::env::temp_dir().join(format!("vidcut-gallery-export-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exp = f.ok(json!({
        "method": "gallery.export",
        "params": { "stills": "s1", "path": &dir, "format": "png" }
    }));
    let img = std::path::PathBuf::from(exp.result["exported"][0]["image"].as_str().unwrap());
    let drx = std::path::PathBuf::from(exp.result["exported"][0]["drx"].as_str().unwrap());
    assert_eq!(img, dir.join("Warm Look_1.1.1.png"));
    assert_eq!(drx, dir.join("Warm Look_1.1.1.drx"));
    let imp = f.ok(json!({
        "method": "gallery.import",
        "params": { "paths": [&img, &drx], "album": "p1" }
    }));
    let _ = std::fs::remove_dir_all(&dir);
    let imported_id = imp.result["stills"][0].as_str().unwrap().to_string();
    let list = f.ok(json!({ "method": "gallery.get" }));
    let got = list
        .result
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == imported_id)
        .unwrap();
    assert_eq!(got["number"], "1.Still");
    assert_eq!(got["label"], "Warm Look");
    assert_eq!(got["album"], "p1");
    f.ok(json!({ "method": "history.undo" }));
    let after_undo = f.ok(json!({ "method": "gallery.get" }));
    assert!(
        after_undo
            .result
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["id"] != imported_id)
    );
    f.ok(json!({ "method": "history.redo" }));
    let after_redo = f.ok(json!({ "method": "gallery.get" }));
    assert!(
        after_redo
            .result
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == imported_id)
    );
}

#[test]
fn gallery_import_reads_standalone_drx_and_external_xml_label() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let dir = std::env::temp_dir().join(format!("vidcut-gallery-xml-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let xml_path = dir.join("hero_grade.drx");
    std::fs::write(
        &xml_path,
        b"<SM_Still><Label>Daylight &amp; Cool</Label></SM_Still>",
    )
    .unwrap();
    let imp = f.ok(json!({
        "method": "gallery.import",
        "params": { "paths": [&xml_path] }
    }));
    let _ = std::fs::remove_dir_all(&dir);
    let id = imp.result["stills"][0].as_str().unwrap();
    let still = f
        .editor
        .project()
        .stills
        .iter()
        .find(|s| s.id.to_string() == id)
        .unwrap();
    assert_eq!(still.label, "Daylight & Cool");
    assert!(still.imported);
    assert_eq!(
        lookup::gallery::number_in(&f.editor.project().stills, still),
        "1.Still"
    );
}

#[test]
fn gallery_export_drx_creates_parent_dir_and_strips_shared_nodes() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let c = f.append("m1", 0, 60);
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": [c], "node": 1, "contrast": 1.25 }
    }));
    f.ok(json!({
        "method": "grade.share",
        "params": { "clip": c, "node": 1 }
    }));
    f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
    let root =
        std::env::temp_dir().join(format!("vidcut-gallery-drx-nested-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let nested = root.join("sub").join("look.drx");
    let exp = f.ok(json!({
        "method": "gallery.export",
        "params": { "stills": "s1", "path": &nested, "format": "drx" }
    }));
    assert_eq!(exp.result["exported"][0]["image"], serde_json::Value::Null);
    let raw = std::fs::read(&nested).unwrap();
    let sc = vidcut_interop::still::parse(&raw, f.editor.project().fps()).unwrap();
    assert!(
        sc.grab
            .raw()
            .grade
            .as_ref()
            .unwrap()
            .every_node()
            .all(|d| d.shared.is_none())
    );
    let imp = f.ok(json!({
        "method": "gallery.import",
        "params": { "paths": [&nested] }
    }));
    let _ = std::fs::remove_dir_all(&root);
    let id = imp.result["stills"][0].as_str().unwrap();
    f.ok(json!({
        "method": "gallery.apply",
        "params": { "still": id, "clips": [c] }
    }));
    assert!(vidcut_edit::validate::violations(f.editor.project(), &f.sheet()).is_empty());
}

#[test]
fn gallery_import_rejects_malformed_drx_and_paths_mut_includes_gallery_requests() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let dir =
        std::env::temp_dir().join(format!("vidcut-gallery-invalid-drx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bad_source = dir.join("bad_source.drx");
    std::fs::write(
        &bad_source,
        r#"{"schema":"vidcut.still.v1","frame":0,"layers":1,"source":{"first":10,"last":5,"at":20,"origin":0.0}}"#,
    )
    .unwrap();
    f.err(json!({
        "method": "gallery.import",
        "params": { "paths": [&bad_source], "album": "p1" }
    }));
    let bad_layers = dir.join("bad_layers.drx");
    std::fs::write(
        &bad_layers,
        r#"{"schema":"vidcut.still.v1","frame":0,"layers":0,"source":{"first":0,"last":0,"at":0,"origin":0.0}}"#,
    )
    .unwrap();
    f.err(json!({
        "method": "gallery.import",
        "params": { "paths": [&bad_layers] }
    }));
    let mut bad_tl = vidcut_project::model::Grade::usual(f.editor.project().frame_size());
    bad_tl.alpha = Some(vidcut_project::model::AlphaOutput { link: None });
    let bad_tl_path = dir.join("bad_tl.drx");
    let bad_sc = vidcut_project::model::StillSidecar {
        schema: vidcut_project::model::STILL_SIDECAR_SCHEMA.into(),
        label: String::new(),
        grab: vidcut_project::model::Copied::new(
            vidcut_project::model::Grab {
                timeline_grade: Some(bad_tl),
                timeline_mode: true,
                ..Default::default()
            },
            f.editor.project().fps(),
        ),
    };
    std::fs::write(&bad_tl_path, serde_json::to_vec(&bad_sc).unwrap()).unwrap();
    f.err(json!({
        "method": "gallery.import",
        "params": { "paths": [&bad_tl_path] }
    }));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(f.editor.project().stills.is_empty());
    assert!(f.env.powergrades.lock().unwrap().stills.is_empty());
    let mut exp_req: vidcut_commands::Request = serde_json::from_value(json!({
        "method": "gallery.export",
        "params": { "path": "rel/out" }
    }))
    .unwrap();
    assert_eq!(exp_req.paths_mut().len(), 1);
    let mut imp_req: vidcut_commands::Request = serde_json::from_value(json!({
        "method": "gallery.import",
        "params": { "paths": ["a.drx", "b.png"], "output_lut": "c.cube" }
    }))
    .unwrap();
    assert_eq!(imp_req.paths_mut().len(), 3);
}
