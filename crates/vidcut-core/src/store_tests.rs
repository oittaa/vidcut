use serde_json::{Value, json};

use crate::store::{Store, load_editor, save_editor, transact_editor};
use crate::test_support::{self, Fixture};
use vidcut_commands::Envelope;
use vidcut_interop::otio::{self, Locations};
use vidcut_project::model::{Album, BusId, OfflineRef};

fn req(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

fn with_sound() -> Fixture {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    f
}

fn outputs_of(p: &vidcut_project::Project) -> Vec<BusId> {
    test_support::track(p, &p.open_sheet(), "A1")
        .unwrap()
        .outputs
        .clone()
}

#[test]
fn a_saved_project_keeps_its_buses_and_outputs() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "mono", "name": "Dialog"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": ["B2"]})));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    Store::create(&path, f.editor.project()).unwrap();
    let back = Store::open(&path).unwrap().load().unwrap();
    let p = &back.project;
    assert_eq!(
        (p.buses()[1].name.as_str(), outputs_of(p)),
        ("Dialog", vec![p.buses()[1].id])
    );
}

#[test]
fn store_reload_after_render_ended_keeps_rendered_without_external_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 25);
    let job = f
        .ok(req(
            "render.add",
            json!({ "output": "/out", "per_clip": true }),
        ))
        .result["id"]
        .as_str()
        .unwrap()
        .to_string();
    let store = Store::create(&path, f.editor.project()).unwrap();
    let before = load_editor(&store).unwrap().history_counts().0;
    let ended = Envelope::from_json(json!({
        "method": "render.ended",
        "params": {
            "job": job,
            "status": { "state": "completed", "seconds": 0.5 },
            "rendered_clips": [c1],
        }
    }))
    .unwrap();
    transact_editor(&store, |ed| {
        ed.apply(ended, &f.env.settings(), None, 0, |_| Ok(()))
    })
    .unwrap();
    let loaded = load_editor(&store).unwrap();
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
fn offline_ref_round_trips_through_otio_and_sqlite_store() {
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
        .apply(link, &f.env.settings(), None, 0, |_| Ok(()))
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
    let store = Store::create(&path, f.editor.project()).unwrap();
    let loaded = store.load().unwrap();
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        loaded.project.offline_ref(),
        Some(&OfflineRef {
            media: m2,
            offset: -12,
            offset_locked: true,
        })
    );
}

#[test]
fn disk_backed_history_undoes_powergrade_move_without_clobbering_other_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let f = Fixture::new(&[(4.0, false)]);
    let store = Store::create(&path, f.editor.project()).unwrap();
    let run = |ed: &mut vidcut_edit::Editor, req: serde_json::Value| {
        f.env
            .apply_with_env(ed, Envelope::from_json(req).unwrap(), None)
            .unwrap()
    };
    let mut ed = load_editor(&store).unwrap();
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
    save_editor(&store, &mut ed).unwrap();

    let mut other = f.env.load_powergrades().unwrap();
    let other_album = other.alloc_album_id();
    other.albums.push(Album {
        id: other_album,
        name: "Other Project".into(),
    });
    f.env.save_powergrades(&other).unwrap();

    let mut ed = load_editor(&Store::open(&path).unwrap()).unwrap();
    run(
        &mut ed,
        json!({ "method": "history.undo", "params": { "steps": 1 } }),
    );
    let pg = f.env.load_powergrades().unwrap();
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
    let store = Store::create(&path, f.editor.project()).unwrap();
    let run = |ed: &mut vidcut_edit::Editor, req: serde_json::Value| {
        f.env
            .apply_with_env(ed, Envelope::from_json(req).unwrap(), None)
            .unwrap()
    };
    let mut ed = load_editor(&store).unwrap();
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
    save_editor(&store, &mut ed).unwrap();

    let mut ed = load_editor(&Store::open(&path).unwrap()).unwrap();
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
    assert_eq!(f.env.load_powergrades().unwrap().stills.len(), 1);
}
