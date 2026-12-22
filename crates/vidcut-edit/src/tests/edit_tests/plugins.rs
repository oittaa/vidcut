use crate::test_support::{Fixture, track, track_id};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use vidcut_edit::ops::inserts::{self, InsertChange};
use vidcut_edit::ops::plugins::*;
use vidcut_interop::otio;
use vidcut_plan::render::{self, AudioPiece};
use vidcut_project::model::PluginFormat;
use vidcut_project::model::{BusOrTrack, Insert, InsertEffect, TrackKind};
use vidcut_project::model::{ClipId, Project};
use vidcut_project::plugins::{PluginCatalog, PluginInfo};
use vidcut_project::sound_sets::AudioPluginSet;

fn audio_fixture() -> (Project, ClipId) {
    let mut f = Fixture::new(&[(4.0, true)]);
    let _ = f.append("m1", 0, 48);
    let p = f.editor.project().clone();
    let id = track(&p, &p.open_sheet(), "A1").unwrap().clips[0].id;
    (p, id)
}

fn sample_catalog() -> PluginCatalog {
    PluginCatalog {
        plugins: vec![
            PluginInfo {
                format: PluginFormat::Vst3,
                id: "3F17183B7D8B56ABA078B160CEDAD317".into(),
                name: "LoudMax".into(),
                vendor: "Thomas Mundt".into(),
                category: "Dynamics".into(),
                version: "1.45".into(),
                path: PathBuf::from("/vst3/LoudMax.vst3"),
                has_editor: true,
                parameters: Vec::new(),
            },
            PluginInfo {
                format: PluginFormat::Clap,
                id: "org.example.eq".into(),
                name: "Clean EQ".into(),
                vendor: "Example".into(),
                category: "EQ".into(),
                version: "1.0".into(),
                path: PathBuf::from("/clap/clean.clap"),
                has_editor: false,
                parameters: Vec::new(),
            },
        ],
        ..PluginCatalog::default()
    }
}

#[test]
fn add_clip_plugin_resolves_name_and_id_into_sequential_slots() {
    let (mut p, cid) = audio_fixture();
    let cat = sample_catalog();
    let lim = resolve(&cat, "LoudMax", None, None).unwrap();
    let eq = resolve(&cat, "org.example.eq", None, None).unwrap();
    let p_sheet = &p.open_sheet();
    assert_eq!(
        serde_json::to_value(add(&mut p, p_sheet, &[cid], &lim, None).unwrap()).unwrap(),
        json!([{"clip": cid, "plugin": 0}])
    );
    let p_sheet = &p.open_sheet();
    assert_eq!(
        serde_json::to_value(add(&mut p, p_sheet, &[cid], &eq, None).unwrap()).unwrap(),
        json!([{"clip": cid, "plugin": 1}])
    );
    let list = &p
        .clip(&p.open_sheet(), cid)
        .unwrap()
        .clip
        .audio
        .as_ref()
        .unwrap()
        .plugins;
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].name, "LoudMax");
    assert_eq!(list[1].name, "Clean EQ");
}

#[test]
fn set_and_shift_clip_plugin_updates_params_state_and_order() {
    let (mut p, cid) = audio_fixture();
    let cat = sample_catalog();
    let lim = resolve(&cat, "LoudMax", None, None).unwrap();
    let eq = resolve(&cat, "org.example.eq", None, None).unwrap();
    let p_sheet = &p.open_sheet();
    add(&mut p, p_sheet, &[cid], &lim, None).unwrap();
    let p_sheet = &p.open_sheet();
    add(&mut p, p_sheet, &[cid], &eq, None).unwrap();
    let p_sheet = &p.open_sheet();
    set(
        &mut p,
        p_sheet,
        cid,
        0,
        &AudioPluginSet {
            params: BTreeMap::from([(0, 0.75)]),
            state: Some("AQID".into()),
            ..AudioPluginSet::default()
        },
    )
    .unwrap();
    let p_sheet = &p.open_sheet();
    shift(&mut p, p_sheet, cid, 1, 0).unwrap();
    let list = &p
        .clip(&p.open_sheet(), cid)
        .unwrap()
        .clip
        .audio
        .as_ref()
        .unwrap()
        .plugins;
    assert_eq!(list[0].name, "Clean EQ");
    assert_eq!(list[1].name, "LoudMax");
    assert_eq!(list[1].params.get(&0), Some(&0.75));
    assert_eq!(list[1].state.as_deref(), Some("AQID"));
}

#[test]
fn render_flatten_omits_bypassed_clip_plugins_and_keeps_active_ones() {
    let (mut p, cid) = audio_fixture();
    let cat = sample_catalog();
    let lim = resolve(&cat, "LoudMax", None, None).unwrap();
    let eq = resolve(&cat, "org.example.eq", None, None).unwrap();
    let p_sheet = &p.open_sheet();
    add(&mut p, p_sheet, &[cid], &eq, None).unwrap();
    let p_sheet = &p.open_sheet();
    add(&mut p, p_sheet, &[cid], &lim, None).unwrap();
    let p_sheet = &p.open_sheet();
    set(
        &mut p,
        p_sheet,
        cid,
        0,
        &AudioPluginSet {
            on: Some(false),
            ..AudioPluginSet::default()
        },
    )
    .unwrap();
    let p_sheet = &p.open_sheet();
    set(
        &mut p,
        p_sheet,
        cid,
        1,
        &AudioPluginSet {
            params: BTreeMap::from([(0, 0.75)]),
            ..AudioPluginSet::default()
        },
    )
    .unwrap();
    let plan = render::flatten(&p, &p.open_sheet(), 0, 48).unwrap();
    let AudioPiece::Source { plugins, .. } = &plan.audio[0][0] else {
        panic!("expected audio source piece");
    };
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0].name, "LoudMax");
    assert_eq!(plugins[0].params.get(&0), Some(&0.75));
}

#[test]
fn reset_and_remove_clip_plugin_clears_state_and_removes_slot() {
    let (mut p, cid) = audio_fixture();
    let cat = sample_catalog();
    let lim = resolve(&cat, "LoudMax", None, None).unwrap();
    let p_sheet = &p.open_sheet();
    add(&mut p, p_sheet, &[cid], &lim, None).unwrap();
    let p_sheet = &p.open_sheet();
    set(
        &mut p,
        p_sheet,
        cid,
        0,
        &AudioPluginSet {
            params: BTreeMap::from([(0, 0.75)]),
            state: Some("AQID".into()),
            ..AudioPluginSet::default()
        },
    )
    .unwrap();
    let p_sheet = &p.open_sheet();
    reset(&mut p, p_sheet, cid, 0).unwrap();
    let after_reset = &p
        .clip(&p.open_sheet(), cid)
        .unwrap()
        .clip
        .audio
        .as_ref()
        .unwrap()
        .plugins[0];
    assert!(after_reset.params.is_empty());
    assert_eq!(after_reset.state, None);
    let p_sheet = &p.open_sheet();
    remove(&mut p, p_sheet, cid, 0).unwrap();
    assert!(
        p.clip(&p.open_sheet(), cid)
            .unwrap()
            .audio
            .as_ref()
            .unwrap()
            .plugins
            .is_empty()
    );
}

#[test]
fn insert_plugin_copies_between_tracks_and_replaces_with_reverb() {
    let (mut p, _) = audio_fixture();
    let cat = sample_catalog();
    let lim = resolve(&cat, "LoudMax", None, None).unwrap();
    let a1 = BusOrTrack::Track(track_id(&p, &p.open_sheet(), "A1").unwrap());
    let p_sheet = &p.open_sheet();
    inserts::add_plugin(&mut p, p_sheet, a1, lim, None).unwrap();
    let p_sheet = &p.open_sheet();
    inserts::set(
        &mut p,
        p_sheet,
        a1,
        1,
        &InsertChange {
            plugin: Some(AudioPluginSet {
                params: BTreeMap::from([(0, 0.5)]),
                ..Default::default()
            }),
            ..InsertChange::default()
        },
        &cat,
    )
    .unwrap();
    let id = p.alloc_track_id();
    p.tracks_mut(&p.open_sheet())
        .push(vidcut_project::model::Track::new(id, TrackKind::Audio));
    let a2 = BusOrTrack::Track(id);
    let p_sheet = &p.open_sheet();
    inserts::moved(&mut p, p_sheet, a1, 1, (Some(a2), None), true).unwrap();
    assert!(matches!(
        track(&p, &p.open_sheet(), "A2").unwrap().inserts[0],
        Insert::Plugin(ref x) if x.params.get(&0) == Some(&0.5)
    ));
    let p_sheet = &p.open_sheet();
    inserts::set(
        &mut p,
        p_sheet,
        a2,
        1,
        &InsertChange {
            effect: Some(InsertEffect::Reverb),
            ..InsertChange::default()
        },
        &cat,
    )
    .unwrap();
    assert!(matches!(
        track(&p, &p.open_sheet(), "A2").unwrap().inserts[0],
        Insert::Reverb(_)
    ));
}

#[test]
fn otio_round_trips_clip_and_track_plugins_and_reports_unheard() {
    let (mut p, cid) = audio_fixture();
    let cat = sample_catalog();
    let lim = resolve(&cat, "LoudMax", None, None).unwrap();
    let p_sheet = &p.open_sheet();
    add(&mut p, p_sheet, &[cid], &lim, None).unwrap();
    let a1 = BusOrTrack::Track(track_id(&p, &p.open_sheet(), "A1").unwrap());
    let p_sheet = &p.open_sheet();
    inserts::add_plugin(&mut p, p_sheet, a1, lim, None).unwrap();
    let p_sheet = &p.open_sheet();
    inserts::set(
        &mut p,
        p_sheet,
        a1,
        1,
        &InsertChange {
            plugin: Some(AudioPluginSet {
                params: BTreeMap::from([(0, 0.5)]),
                ..Default::default()
            }),
            ..InsertChange::default()
        },
        &cat,
    )
    .unwrap();
    let codes: Vec<&str> = otio::unheard(&p, &p.open_sheet(), None)
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert!(codes.contains(&"audio_plugins_kept"));
    assert!(codes.contains(&"track_effects_kept"));
    let doc = otio::export(&p, &p.open_sheet(), "test", None, otio::Locations::Absolute).unwrap();
    let imported = otio::import(&doc, None).unwrap();
    let sound = (imported.clips.iter()).find_map(|c| c.clip.audio.as_ref());
    let plugins = &sound.unwrap().plugins;
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0].name, "LoudMax");
    let a1 = imported.tracks.iter().find(|t| t.id == "A1").unwrap();
    assert!(matches!(
        a1.inserts[0],
        Insert::Plugin(ref x) if x.params.get(&0) == Some(&0.5)
    ));
}
