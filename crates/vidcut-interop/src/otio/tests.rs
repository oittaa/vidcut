use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};
use vidcut_interop::otio::{Locations, export, import, used_media};
use vidcut_interop::otio_json::{EDITOR, VIDCUT};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::model::{
    AudioInfo, ClipId, EffectValue, Handle, Keyframe, MediaId, MediaInfo, NamedTrack, Project,
    TrackKind,
};
use vidcut_project::time::Rational;

use crate::test_support::{self, FakeEnv, Fixture, media_info, still_info};

fn req(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

fn editor_style() -> Value {
    let t = |v: f64| json!({"OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": v});
    let r = |s: f64, d: f64| json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": t(s), "duration": t(d)});
    let reference = |file: &str, available: Option<Value>| {
        let mut v = json!({"OTIO_SCHEMA": "ExternalReference.1", "target_url": format!("file:///media/{file}")});
        if let Some(a) = available {
            v["available_range"] = a;
        }
        v
    };
    let clip = |name: &str, range: Value, reference: Value| json!({"OTIO_SCHEMA": "Clip.1", "name": name, "source_range": range, "media_reference": reference});
    let mut a002 = clip("A002", r(10.0, 24.0), reference("A002.mov", None));
    a002["enabled"] = json!(false);
    json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": "Cut",
        "global_start_time": t(86400.0),
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "children": [
                {"OTIO_SCHEMA": "Track.1", "kind": "Video", "name": "Video 1", "children": [
                    clip("A001", r(86448.0, 48.0), reference("A001.mov", Some(r(86400.0, 1000.0)))),
                    {"OTIO_SCHEMA": "Gap.1", "source_range": r(0.0, 12.0)},
                    {"OTIO_SCHEMA": "Transition.1", "name": "Cross Dissolve",
                     "in_offset": t(6.0), "out_offset": t(6.0)},
                    a002,
                    {"OTIO_SCHEMA": "Clip.1", "name": "Title", "source_range": r(0.0, 24.0),
                     "media_reference": {"OTIO_SCHEMA": "GeneratorReference.1"}}
                ]},
                {"OTIO_SCHEMA": "Track.1", "kind": "Video", "name": "Video 2", "children": []},
                {"OTIO_SCHEMA": "Track.1", "kind": "Audio", "name": "Audio 1", "children": [
                    clip("A001", r(86448.0, 54.0), reference("A001.mov", Some(r(86400.0, 1000.0)))),
                    clip("Music", r(0.0, 30.0), reference("music.wav", None))
                ]}
            ],
            "markers": [{"OTIO_SCHEMA": "Marker.2", "name": "look", "color": "RED", "comment": "fix",
                "marked_range": r(30.0, 0.0)}]
        }
    })
}

#[test]
fn files_without_audio_tracks_bring_media_audio() {
    let mut doc = editor_style();
    let tracks = doc["tracks"]["children"].as_array_mut().unwrap();
    tracks.retain(|t| t["kind"] == "Video");
    let fps = Rational::new(24, 1).unwrap();
    let mut f = Fixture::new(&[]);
    f.env = FakeEnv::default()
        .with("/media/A001.mov", media_info(1000.0 / 24.0, fps, true))
        .with("/media/A002.mov", media_info(10.0, fps, false));
    f.ok(req("timeline.delete", json!({ "timeline": "t1" })));
    f.ok(req("timeline.import", json!({ "otio": doc })));
    let v1 = f.v1();
    assert_eq!(f.sound(v1[0].0), Some((0, 48)));
    assert!(f.sound(v1[1].0).is_none(), "A002 has no audio");
    let _ = (AudioInfo::clone, MediaInfo::clone);
}

#[test]
fn a_clip_color_comes_back_from_the_file() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    f.ok(req("media.set", json!({"media": "m1", "color": "teal"})));
    let doc = export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        Locations::Absolute,
    )
    .unwrap();
    f.ok(req(
        "timeline.import",
        json!({"otio": doc, "mode": "replace"}),
    ));
    let p = f.editor.project();
    let c = &p.tracks(&p.open_sheet()).at(0).clips[0];
    assert_eq!(c.shown_color(p.clip_media(c)), Some("teal"));
}

#[test]
fn a_marker_past_the_last_clip_keeps_its_length() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    f.ok(req("markers.add", json!({"at": "40f", "duration": "30f"})));
    let doc = export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        Locations::Absolute,
    )
    .unwrap();
    let range = &doc["tracks"]["markers"][0]["marked_range"];
    assert_eq!(range["duration"]["value"], json!(30.0));
}

fn reopened(f: &Fixture) -> Project {
    let doc = export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        Locations::Absolute,
    )
    .unwrap();
    let opened = FakeEnv::default().open_otio_env(&doc, None).unwrap();
    opened.expect("vidcut's own file").0
}

fn as_saved(p: &Project) -> Value {
    let mut p = p.clone();
    p.rev = 0;
    p.edited = None;
    p.next_id.track = 0;
    p.next_id.subtitle_track = 0;
    serde_json::to_value(p.named()).unwrap()
}

#[test]
fn the_pool_comes_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true), (8.0, false)]);
    f.ok(req("bins.add", json!({"path": "Interviews"})));
    f.ok(req(
        "media.move",
        json!({"media": "m2", "bin": "Interviews"}),
    ));
    f.ok(req("media.set", json!({"media": "m1", "color": "teal"})));
    f.ok(req(
        "media.marks.set",
        json!({"media": "m3", "in": "10f", "out": "40f"}),
    ));
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn the_settings_come_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "project.set",
        json!({"sample_rate": 44100, "channels": 6, "ripple_on": false, "use_proxies": true}),
    ));
    f.ok(req(
        "timeline.set",
        json!({"own": {"fps": "30000/1001", "drop_frame": true, "width": 1280, "height": 720},
               "start_tc": "01:00:00;00"}),
    ));
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn ids_come_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true)]);
    for range in ["0f..20f", "20f..40f", "40f..60f"] {
        f.ok(req("edit.append", json!({"media": "m1", "range": range})));
    }
    f.ok(req("edit.delete", json!({"clips": "c2", "lift": true})));
    f.ok(req("markers.add", json!({"at": "5f", "name": "a"})));
    f.ok(req("markers.add", json!({"at": "45f", "name": "b"})));
    f.ok(req("markers.remove", json!({"marker": "k1"})));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn tape_marks_come_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req(
        "tape.marks.set",
        json!({"in": "10f", "out": "30f", "order": ["m1", "m2"]}),
    ));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn a_timeline_comes_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true), (8.0, false), (6.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req(
        "edit.append",
        json!({"media": "m2", "range": "25f..75f"}),
    ));
    f.ok(req(
        "edit.append",
        json!({"media": "m3", "range": "0f..40f"}),
    ));
    f.ok(req("edit.split", json!({"at": "20f"})));
    f.ok(req(
        "edit.append",
        json!({"media": "m4", "range": "0f..30f", "audio_only": true, "track": "A1"}),
    ));
    f.ok(req(
        "track.set",
        json!({"track": "A1", "volume_db": -6.0, "solo": true}),
    ));
    f.ok(req(
        "clip.set",
        json!({"clips": "c1", "gain_db": -3.0, "color": "pink", "name": "First"}),
    ));
    f.ok(req(
        "edit.change_speed",
        json!({"clips": "c3", "speed": 2.0}),
    ));
    f.ok(req(
        "markers.add",
        json!({"at": "20f", "name": "look", "color": "rose", "note": "fix", "duration": "5f"}),
    ));
    f.ok(req("marks.set", json!({"in": "5f", "out": "80f"})));
    f.ok(req(
        "track.set",
        json!({"track": "V1", "name": "Picture", "locked": true}),
    ));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn a_clips_pan_comes_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req("clip.set", json!({"clips": "c1", "pan": 62.5})));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn a_clips_equalizer_comes_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    let eq = json!({"bands": [{"band": 2, "gain": -6.0, "kind": "notch"}]});
    f.ok(req("clip.set", json!({"clips": "c1", "equalizer": eq})));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn a_clips_dialogue_leveler_comes_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    let l = json!({"reduce_loud": true, "output_gain_db": 2.5});
    f.ok(req(
        "clip.set",
        json!({"clips": "c1", "dialogue_leveler": l}),
    ));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn a_clips_compressor_comes_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    let c = json!({"ratio": 4.0, "threshold_db": -20.0});
    f.ok(req("clip.set", json!({"clips": "c1", "compressor": c})));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn a_clips_noise_reduction_comes_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    let n = json!({"threshold_db": 20.0});
    f.ok(req(
        "clip.set",
        json!({"clips": "c1", "noise_reduction": n}),
    ));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

fn pan_effects(item: &Value) -> Vec<Value> {
    item["effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["metadata"][EDITOR]["Effect Name"] == "Fairlight Clip Pan")
        .cloned()
        .collect()
}

#[test]
fn a_clips_pan_is_written_as_the_pan_effect() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req("clip.set", json!({"clips": "c1", "pan": 62.5})));
    let doc = written(&f);
    let found = &pan_effects(&doc["tracks"]["children"][1]["children"][0])[0];
    assert_eq!(
        found["metadata"][EDITOR]["Parameters"][0]["Parameter Value"],
        62.5
    );
}

#[test]
fn a_centered_pan_is_not_written() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    let doc = written(&f);
    assert!(pan_effects(&doc["tracks"]["children"][1]["children"][0]).is_empty());
}

fn with_pan(value: f64, enabled: bool, keys: Value) -> Value {
    let parameter = json!({
        "Parameter ID": "pan",
        "Parameter Value": value,
        "Default Parameter Value": 0.0,
        "Key Frames": keys,
    });
    json!({"effects": [{
        "OTIO_SCHEMA": "Effect.1",
        "metadata": {EDITOR: {
            "Effect Name": "Fairlight Clip Pan",
            "Enabled": enabled,
            "Name": "Pan",
            "Parameters": [parameter],
            "Type": 72,
        }},
    }]})
}

#[test]
fn the_pan_effect_of_a_file_sets_the_pan() {
    assert_eq!(
        vidcut_interop::otio::clip_effects::pan(&with_pan(-37.5, true, json!({}))),
        Some(-37.5)
    );
}

#[test]
fn pan_keyframes_and_handles_come_from_the_pan_effect() {
    let item = with_pan(
        0.0,
        false,
        json!({
            "0": {"Value": -100.0, "OutBez": {"OutBez": [8.0, 0.0], "Variant Type": "POINTF"}},
            "24": {"Value": 100.0, "InBez": {"InBez": [-8.0, 0.0], "Variant Type": "POINTF"}},
        }),
    );
    assert_eq!(
        vidcut_interop::otio::clip_effects::pan_on(&item),
        Some(false)
    );
    assert_eq!(
        vidcut_interop::otio::clip_effects::pan_keys(&item),
        vec![
            Keyframe {
                frame: 0,
                value: -100.0,
                in_handle: None,
                out_handle: Some(Handle {
                    frames: 8.0,
                    value: 0.0,
                }),
                step: None,
                repeat: None,
            },
            Keyframe {
                frame: 24,
                value: 100.0,
                in_handle: Some(Handle {
                    frames: -8.0,
                    value: 0.0,
                }),
                out_handle: None,
                step: None,
                repeat: None,
            },
        ]
    );
}

#[test]
fn keyed_pan_round_trips_without_vidcut_metadata() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 24, "value": 100.0}),
    ));
    f.ok(req(
        "keyframes.set",
        json!({"clips": "c1", "param": "pan", "at": 0, "ease": "ease_out"}),
    ));
    f.ok(req(
        "keyframes.set",
        json!({"clips": "c1", "param": "pan", "at": 24, "ease": "ease_in"}),
    ));
    let mut doc = written(&f);
    strip_vidcut(&mut doc);
    let mut other = Fixture::new(&[(10.0, true)]);
    let res = other.ok(req("timeline.import", json!({"otio": doc})));
    assert_eq!(res.result["warnings"], json!([]));
    let a = test_support::track(other.editor.project(), &other.sheet(), "A1")
        .unwrap()
        .clips
        .at(0)
        .clip
        .audio
        .as_ref()
        .expect("audio");
    assert_eq!((a.pan_on, a.effects.is_none()), (true, true));
    assert_eq!(a.pan_keys.len(), 2);
    assert_eq!(
        (
            a.pan_keys[0].frame,
            a.pan_keys[0].value,
            a.pan_keys[1].frame,
            a.pan_keys[1].value
        ),
        (0, -100.0, 24, 100.0)
    );
    assert!(a.pan_keys[0].out_handle.is_some() && a.pan_keys[1].in_handle.is_some());
}

#[test]
fn disabled_keyed_pan_round_trips_without_vidcut_metadata() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 5, "value": -50.0}),
    ));
    f.ok(req("clip.set", json!({"clips": "c1", "pan_on": false})));
    let mut doc = written(&f);
    strip_vidcut(&mut doc);
    let mut other = Fixture::new(&[(10.0, true)]);
    let res = other.ok(req("timeline.import", json!({"otio": doc})));
    assert_eq!(res.result["warnings"], json!([]));
    let a = test_support::track(other.editor.project(), &other.sheet(), "A1")
        .unwrap()
        .clips
        .at(0)
        .clip
        .audio
        .as_ref()
        .expect("audio");
    assert!(!a.pan_on && a.effects.is_none());
    assert_eq!(a.pan_keys.len(), 1);
    assert_eq!((a.pan_keys[0].frame, a.pan_keys[0].value), (5, -50.0));
}

#[test]
fn keyed_centered_pan_round_trips_with_vidcut_metadata() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 24, "value": 100.0}),
    ));
    let mut other = Fixture::new(&[(10.0, true)]);
    let res = other.ok(req("timeline.import", json!({"otio": written(&f)})));
    assert_eq!(res.result["warnings"], json!([]));
    let a = test_support::track(other.editor.project(), &other.sheet(), "A1")
        .unwrap()
        .clips
        .at(0)
        .clip
        .audio
        .as_ref()
        .expect("audio");
    assert_eq!(a.pan, 0.0);
    assert_eq!((a.pan_keys[0].value, a.pan_keys[1].value), (-100.0, 100.0));
}

fn eq_effects(item: &Value) -> Vec<Value> {
    item["effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            matches!(
                e["metadata"][EDITOR]["Effect Name"].as_str(),
                Some("Fairlight Clip Equaliser" | "Fairlight Equaliser Band")
            )
        })
        .cloned()
        .collect()
}

fn eq_effect(enabled: bool) -> Value {
    json!({
        "OTIO_SCHEMA": "Effect.1",
        "effect_name": "Resolve Effect",
        "name": "",
        "metadata": {EDITOR: {
            "Display Type": 3,
            "Effect Name": "Fairlight Clip Equaliser",
            "Enabled": enabled,
            "Name": "Equalizer",
            "Parameters": [],
            "Type": 64,
        }},
    })
}

fn eq_band_effect(enabled: bool, parameters: Vec<Value>) -> Value {
    json!({
        "OTIO_SCHEMA": "Effect.1",
        "effect_name": "Resolve Effect",
        "name": "",
        "metadata": {EDITOR: {
            "Display Type": 3,
            "Effect Name": "Fairlight Equaliser Band",
            "Enabled": enabled,
            "Name": "Equalizer Band",
            "Parameters": parameters,
            "Type": 63,
        }},
    })
}

fn eq_param(id: &str, value: i64, default: i64, low: f64, high: f64, keys: Value) -> Value {
    json!({
        "Default Parameter Value": default,
        "Key Frames": keys,
        "Parameter ID": id,
        "Parameter Value": value,
        "Variant Type": "Int",
        "maxValue": high,
        "minValue": low,
    })
}

fn eq_doc(effects: Vec<Value>) -> Value {
    let t = |v: f64| json!({"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": v});
    let r = |s: f64, d: f64| json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": t(s), "duration": t(d)});
    json!({
        "OTIO_SCHEMA": "Timeline.1",
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "children": [{
                "OTIO_SCHEMA": "Track.1",
                "kind": "Audio",
                "name": "Audio 1",
                "children": [{
                    "OTIO_SCHEMA": "Clip.2",
                    "name": "1.mp4",
                    "source_range": r(0.0, 50.0),
                    "effects": effects,
                    "media_references": {
                        "DEFAULT_MEDIA": {
                            "OTIO_SCHEMA": "ExternalReference.1",
                            "target_url": "/media/1.mp4",
                            "available_range": r(0.0, 250.0),
                        }
                    },
                    "active_media_reference_key": "DEFAULT_MEDIA",
                }],
            }],
        },
    })
}

fn strip_vidcut(v: &mut Value) {
    match v {
        Value::Object(map) => {
            if let Some(Value::Object(meta)) = map.get_mut("metadata") {
                meta.remove(VIDCUT);
            }
            for child in map.values_mut() {
                strip_vidcut(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_vidcut(item);
            }
        }
        _ => {}
    }
}

#[test]
fn a_clips_equalizer_is_written_as_the_equalizer_effects() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req(
        "clip.set",
        json!({
            "clips": "c1",
            "equalizer": {
                "on": true,
                "bands": [
                    {"band": 1, "on": true, "freq": 150.0},
                    {"band": 3, "freq": 1000.0, "gain": -6.0, "q": 2.5},
                ],
            },
        }),
    ));
    let doc = written(&f);
    let found = eq_effects(&doc["tracks"]["children"][1]["children"][0]);
    let expected = vec![
        eq_effect(true),
        eq_band_effect(
            true,
            vec![
                eq_param("eq frequency", 150, 0, 0.0, 19000.0, json!({})),
                eq_param("eq band index", 0, 0, -1.0, 5.0, json!({})),
            ],
        ),
        eq_band_effect(
            true,
            vec![eq_param("eq band index", 1, 1, -1.0, 5.0, json!({}))],
        ),
        eq_band_effect(
            true,
            vec![
                eq_param("eq frequency", 1000, 0, 0.0, 19000.0, json!({})),
                eq_param("eq dB gain", -60, 0, -700.0, 240.0, json!({})),
                eq_param("eq qFactor", 2500, 0, 0.0, 100000.0, json!({})),
                eq_param("eq band index", 2, 2, -1.0, 5.0, json!({})),
            ],
        ),
        eq_band_effect(
            true,
            vec![eq_param("eq band index", 3, 3, -1.0, 5.0, json!({}))],
        ),
        eq_band_effect(
            true,
            vec![eq_param("eq band index", 4, 4, -1.0, 5.0, json!({}))],
        ),
        eq_band_effect(
            false,
            vec![eq_param("eq band index", 5, 5, -1.0, 5.0, json!({}))],
        ),
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_usual_off_equalizer_is_not_written() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req(
        "clip.set",
        json!({"clips": "c2", "equalizer": {"on": false}}),
    ));
    let doc = written(&f);
    let children = doc["tracks"]["children"][1]["children"].as_array().unwrap();
    assert!(eq_effects(&children[0]).is_empty());
    assert!(eq_effects(&children[1]).is_empty());
}

#[test]
fn an_equalizer_effect_of_a_file_sets_the_equalizer() {
    use vidcut_project::model::{EqBand, EqKind, Equalizer};
    let p = |id, v| eq_param(id, v, 0, 0.0, 1000.0, json!({}));
    let idx = |i| eq_param("eq band index", i, i, -1.0, 5.0, json!({}));
    let b = |on, kind, freq, gain, q| EqBand {
        on,
        kind,
        freq,
        gain,
        q,
    };
    let doc = eq_doc(vec![
        eq_effect(true),
        eq_band_effect(
            true,
            vec![
                p("eq type", 2),
                p("eq frequency", 120),
                p("eq dB gain", 35),
                p("eq qFactor", 2000),
                idx(0),
            ],
        ),
        eq_band_effect(false, vec![idx(1)]),
        eq_band_effect(true, vec![p("eq type", 4), p("eq frequency", 1000), idx(2)]),
        eq_band_effect(
            true,
            vec![
                p("eq frequency", 2500),
                p("eq dB gain", -45),
                p("eq qFactor", 3200),
                idx(3),
            ],
        ),
        eq_band_effect(
            false,
            vec![
                p("eq type", 1),
                p("eq frequency", 5000),
                p("eq dB gain", 60),
                idx(4),
            ],
        ),
        eq_band_effect(true, vec![p("eq frequency", 14000), idx(5)]),
    ]);
    let mut f = Fixture::new(&[(10.0, true)]);
    let ans = f.ok(req("timeline.import", json!({"otio": doc})));
    let audio = f
        .editor
        .project()
        .tracks(&f.sheet())
        .at(1)
        .clips
        .at(0)
        .clip
        .audio
        .as_ref()
        .unwrap();
    let expected = Equalizer {
        on: true,
        bands: [
            b(true, EqKind::Bell, 120.0, 3.5, 2.0),
            b(false, EqKind::LoShelf, 117.0, 0.0, 1.0),
            b(true, EqKind::Notch, 1000.0, 0.0, 1.0),
            b(true, EqKind::Bell, 2500.0, -4.5, 3.2),
            b(false, EqKind::LoShelf, 5000.0, 6.0, 1.0),
            b(true, EqKind::LoPass, 14000.0, 0.0, 1.0),
        ],
    };
    assert_eq!(
        (
            ans.result["warnings"].clone(),
            audio.effects.clone(),
            audio.equalizer.clone()
        ),
        (json!([]), None, Some(expected))
    );
}

#[test]
fn a_disabled_equalizer_of_a_file_imports_off() {
    let doc = eq_doc(vec![
        eq_effect(false),
        eq_band_effect(
            true,
            vec![
                eq_param("eq dB gain", -60, 0, -700.0, 240.0, json!({})),
                eq_param("eq band index", 2, 2, -1.0, 5.0, json!({})),
            ],
        ),
    ]);
    let mut f = Fixture::new(&[(10.0, true)]);
    let ans = f.ok(req("timeline.import", json!({"otio": doc})));
    let audio = f
        .editor
        .project()
        .tracks(&f.sheet())
        .at(1)
        .clips
        .at(0)
        .clip
        .audio
        .as_ref()
        .unwrap();
    let eq = audio.equalizer.as_ref().unwrap();
    assert_eq!(
        (
            ans.result["warnings"].clone(),
            audio.effects.is_none(),
            eq.on,
            eq.bands[2].gain
        ),
        (json!([]), true, false, -6.0)
    );
}

#[test]
fn a_keyed_equalizer_of_a_file_stays_carried() {
    let doc = eq_doc(vec![
        eq_effect(true),
        eq_band_effect(
            false,
            vec![eq_param("eq band index", 0, 0, -1.0, 5.0, json!({}))],
        ),
        eq_band_effect(
            true,
            vec![
                eq_param(
                    "eq dB gain",
                    60,
                    0,
                    -700.0,
                    240.0,
                    json!({"0": {"Value": 60, "Variant Type": "Int"}}),
                ),
                eq_param("eq band index", 2, 2, -1.0, 5.0, json!({})),
            ],
        ),
    ]);
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req("timeline.import", json!({"otio": doc})));
    let audio = f
        .editor
        .project()
        .tracks(&f.sheet())
        .at(1)
        .clips
        .at(0)
        .clip
        .audio
        .as_ref()
        .unwrap();
    let kept = audio.effects.as_ref().unwrap().list.len();
    let out = written(&f);
    let back = eq_effects(&out["tracks"]["children"][1]["children"][0]).len();
    assert_eq!((audio.equalizer.is_none(), kept, back), (true, 3, 3));
}

#[test]
fn an_equalizer_survives_a_stripped_otio_round_trip() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req(
        "edit.append",
        json!({"media": "m1", "range": "0f..50f"}),
    ));
    f.ok(req(
        "clip.set",
        json!({
            "clips": "c1",
            "equalizer": {
                "on": true,
                "bands": [
                    {"band": 1, "on": true, "kind": "hi_pass", "freq": 120.0},
                    {"band": 2, "on": true, "kind": "lo_shelf", "freq": 200.0, "gain": -3.5},
                    {"band": 3, "on": true, "kind": "notch", "freq": 1000.0},
                    {"band": 4, "on": false, "kind": "bell", "freq": 3000.0, "gain": 4.0, "q": 2.2},
                    {"band": 5, "on": true, "kind": "hi_shelf", "freq": 8000.0, "gain": 2.5},
                    {"band": 6, "on": true, "kind": "lo_pass", "freq": 15000.0},
                ],
            },
        }),
    ));
    let original = test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .clips
        .at(0)
        .audio
        .as_ref()
        .unwrap()
        .equalizer
        .clone();
    let mut doc = written(&f);
    strip_vidcut(&mut doc);
    let mut other = Fixture::new(&[(10.0, true)]);
    let ans = other.ok(req("timeline.import", json!({"otio": doc})));
    let imported = test_support::track(other.editor.project(), &other.sheet(), "A1")
        .unwrap()
        .clips
        .at(0)
        .audio
        .as_ref()
        .unwrap()
        .equalizer
        .clone();
    assert_eq!(
        (ans.result["warnings"].clone(), imported),
        (json!([]), original)
    );
}

fn written(f: &Fixture) -> Value {
    export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        Locations::Absolute,
    )
    .unwrap()
}

#[test]
fn a_vidcut_files_media_come_into_a_bin_named_after_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("bins.add", json!({"path": "Interviews"})));
    f.ok(req(
        "media.move",
        json!({"media": "m1", "bin": "Interviews"}),
    ));
    f.ok(req("media.set", json!({"media": "m1", "color": "teal"})));
    f.append("m1", 0, 50);
    let mut other = Fixture::new(&[]);
    other.ok(req("timeline.import", json!({"otio": written(&f)})));
    let m = other.editor.project().media.iter().next().unwrap();
    assert_eq!(
        (m.bin.as_str(), m.color.as_deref()),
        ("t/Interviews", Some("teal"))
    );
}

#[test]
fn an_effect_keyframe_comes_back_from_the_file() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    f.ok(req(
        "effects.add",
        json!({"clips": "c1", "kind": "gaussian_blur"}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({
            "clips": "c1",
            "param": {"effect": 0, "value": "strength"},
            "at": 10,
            "value": 0.7,
        }),
    ));
    let mut other = Fixture::new(&[]);
    other.ok(req("timeline.import", json!({"otio": written(&f)})));
    let clip = &other.editor.project().tracks(&other.sheet()).at(0).clips[0];
    let effects = &clip.picture.as_ref().expect("a picture").effects;
    assert_eq!(effects[0].keys_of(EffectValue::Strength).len(), 1);
}

#[test]
fn a_file_the_pool_has_keeps_its_pool_item() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("media.set", json!({"media": "m1", "color": "teal"})));
    f.append("m1", 0, 50);
    let mut other = Fixture::new(&[(4.0, true)]);
    other.ok(req("timeline.import", json!({"otio": written(&f)})));
    let p = other.editor.project();
    assert_eq!(
        (
            p.media.len(),
            p.media.iter().next().unwrap().color.as_deref()
        ),
        (1, None)
    );
}

#[test]
fn media_only_brings_the_pool_without_the_timeline() {
    let mut f = Fixture::new(&[(4.0, true), (4.0, true)]);
    f.append("m1", 0, 50);
    let mut other = Fixture::new(&[]);
    other.ok(req(
        "timeline.import",
        json!({"otio": written(&f), "mode": "media"}),
    ));
    let p = other.editor.project();
    assert_eq!((p.media.len(), p.end(&p.open_sheet())), (2, 0));
}

#[test]
fn a_timeline_imports_as_one_compound_clip() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    f.append("m1", 60, 90);
    let mut other = Fixture::new(&[(4.0, true)]);
    other.ok(req(
        "timeline.import",
        json!({"otio": written(&f), "mode": "compound"}),
    ));
    let clips = &other.editor.project().tracks(&other.sheet()).at(0).clips;
    assert_eq!(
        (
            clips.len(),
            clips[0].duration,
            clips[0].compound().is_some()
        ),
        (1, 80, true)
    );
}

fn compound_alone() -> Fixture {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    let mut other = Fixture::new(&[]);
    other.env = FakeEnv::default().with(
        "/media/1.mp4",
        media_info(4.0, Rational::new(25, 1).unwrap(), true),
    );
    other.ok(req(
        "timeline.import",
        json!({"otio": written(&f), "mode": "compound"}),
    ));
    other
}

fn bundled(p: &Project) -> Value {
    let names: HashMap<MediaId, String> = used_media(p, &p.open_sheet(), None)
        .into_iter()
        .map(|id| {
            let file = p.media(id).unwrap().path.file_name().unwrap();
            let to = format!("media/{}", file.to_string_lossy());
            (id, to)
        })
        .collect();
    export(p, &p.open_sheet(), "t", None, Locations::Bundle(&names)).unwrap()
}

fn urls(v: &Value) -> Vec<String> {
    let mut found: Vec<String> = match v {
        Value::Object(o) => o
            .iter()
            .flat_map(|(k, x)| match (k.as_str(), x.as_str()) {
                ("target_url", Some(url)) => vec![url.to_string()],
                _ => urls(x),
            })
            .collect(),
        Value::Array(a) => a.iter().flat_map(urls).collect(),
        _ => Vec::new(),
    };
    found.sort();
    found.dedup();
    found
}

#[test]
fn media_only_inside_a_compound_clip_are_used() {
    let f = compound_alone();
    let p = f.editor.project();
    assert_eq!(
        used_media(p, &p.open_sheet(), None),
        [p.media.iter().next().unwrap().id]
    );
}

#[test]
fn a_bundle_points_a_compound_clips_media_into_it() {
    assert_eq!(
        urls(&bundled(compound_alone().editor.project())),
        ["media/1.mp4"]
    );
}

#[test]
fn media_only_in_a_compound_clips_sound_are_bundled() {
    let mut f = Fixture::new(&[(4.0, false), (4.0, true)]);
    f.append("m1", 0, 50);
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m2", "range": "0f..50f", "at": 0, "track": "A1"}),
    ));
    let fps = Rational::new(25, 1).unwrap();
    let mut other = Fixture::new(&[]);
    other.env = FakeEnv::default()
        .with("/media/1.mp4", media_info(4.0, fps, false))
        .with("/media/2.mp4", media_info(4.0, fps, true));
    other.ok(req(
        "timeline.import",
        json!({"otio": written(&f), "mode": "compound"}),
    ));
    assert_eq!(
        urls(&bundled(other.editor.project())),
        ["media/1.mp4", "media/2.mp4"]
    );
}

#[test]
fn a_compound_clips_missing_file_keeps_its_url_beside_a_bundled_namesake() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    let mut doc = written(&f);
    relink(&mut doc, "/media/1.mp4", "/nowhere/1.mp4");
    let mut other = Fixture::new(&[(4.0, true)]);
    other.append("m1", 0, 50);
    other.ok(req(
        "timeline.import",
        json!({"otio": doc, "mode": "compound"}),
    ));
    assert_eq!(
        urls(&bundled(other.editor.project())),
        ["/nowhere/1.mp4", "media/1.mp4"]
    );
}

#[test]
fn a_plain_file_keeps_a_compound_clips_media_where_they_are() {
    assert_eq!(urls(&written(&compound_alone())), ["/media/1.mp4"]);
}

#[test]
fn a_compound_clip_opened_from_a_bundle_plays_the_bundles_media() {
    let doc = bundled(compound_alone().editor.project());
    let env = FakeEnv::default().with(
        "/away/media/1.mp4",
        media_info(4.0, Rational::new(25, 1).unwrap(), true),
    );
    let (p, _) = env
        .open_otio_env(&doc, Some(Path::new("/away")))
        .unwrap()
        .unwrap();
    let k = p
        .clip_compound(&p.tracks(&p.open_sheet()).at(0).clips[0])
        .unwrap();
    let played: Vec<Option<MediaId>> = k
        .sheet
        .tracks
        .iter()
        .flat_map(|t| t.clips)
        .map(|c| c.media())
        .collect();
    assert_eq!(
        (p.media.len(), played),
        (1, vec![Some(p.media.iter().next().unwrap().id); 2])
    );
}

fn opened_bundle(f: &Fixture) -> Fixture {
    let env = FakeEnv::default().with(
        "/away/media/1.mp4",
        media_info(4.0, Rational::new(25, 1).unwrap(), true),
    );
    let (p, _) = env
        .open_otio_env(&bundled(f.editor.project()), Some(Path::new("/away")))
        .unwrap()
        .unwrap();
    Fixture {
        editor: vidcut_edit::editor::Editor::new(p, vidcut_edit::editor::History::default()),
        env,
    }
}

#[test]
fn a_compound_clip_opened_from_a_bundle_decomposes_into_the_pools_media() {
    let mut f = opened_bundle(&compound_alone());
    let id = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    f.ok(req("edit.decompose", json!({"clips": [id]})));
    let p = f.editor.project();
    assert_eq!(
        (
            p.media.len(),
            p.tracks(&p.open_sheet()).at(0).clips[0].media()
        ),
        (1, Some(p.media.iter().next().unwrap().id))
    );
}

#[test]
fn a_compound_clip_decomposed_out_of_one_from_a_bundle_still_plays() {
    let mut outer = Fixture::new(&[]);
    outer.env = FakeEnv::default().with(
        "/media/1.mp4",
        media_info(4.0, Rational::new(25, 1).unwrap(), true),
    );
    outer.ok(req(
        "timeline.import",
        json!({"otio": written(&compound_alone()), "mode": "compound"}),
    ));
    let mut f = opened_bundle(&outer);
    let id = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    f.ok(req("edit.decompose", json!({"clips": [id]})));
    let p = f.editor.project();
    let k = p
        .clip_compound(&p.tracks(&p.open_sheet()).at(0).clips[0])
        .unwrap();
    assert_eq!(p.compound_files(k), [p.media.iter().next().unwrap().id]);
}

fn relink(v: &mut Value, from: &str, to: &str) {
    match v {
        Value::Object(o) => {
            if o.get("target_url").and_then(Value::as_str) == Some(from) {
                o.insert("target_url".into(), json!(to));
            }
            o.values_mut().for_each(|x| relink(x, from, to));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| relink(x, from, to)),
        _ => {}
    }
}

#[test]
fn a_clip_relinked_in_the_file_takes_the_files_media() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    let mut doc = written(&f);
    relink(&mut doc, "/media/1.mp4", "/media/2.mp4");
    let mut other = Fixture::new(&[(4.0, true), (4.0, true)]);
    other.ok(req("timeline.import", json!({"otio": doc})));
    let p = other.editor.project();
    assert_eq!(
        (
            p.media.len(),
            p.tracks(&p.open_sheet()).at(0).clips[0].media()
        ),
        (2, Some(p.media.iter().nth(1).unwrap().id))
    );
}

#[test]
fn each_audio_track_of_a_file_is_its_own_track() {
    let t = |v: f64| json!({"OTIO_SCHEMA": "RationalTime.1", "rate": 24.0, "value": v});
    let r = |s: f64, d: f64| json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": t(s), "duration": t(d)});
    let music = json!({"OTIO_SCHEMA": "Clip.1", "name": "Music", "source_range": r(0.0, 48.0),
        "media_reference": {"OTIO_SCHEMA": "ExternalReference.1", "target_url": "file:///media/music.wav"}});
    let a1 = |children: Value| {
        json!({"OTIO_SCHEMA": "Track.1", "kind": "Audio",
        "metadata": {"vidcut": {"track": NamedTrack::new("A1".into(), TrackKind::Audio)}}, "children": children})
    };
    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "tracks": {"OTIO_SCHEMA": "Stack.1", "children": [
            a1(json!([music])),
            a1(json!([{"OTIO_SCHEMA": "Gap.1", "source_range": r(0.0, 24.0)}, music])),
        ]},
    });
    let placed: Vec<(String, i64)> = import(&doc, None)
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.track.clone(), c.clip.start))
        .collect();
    assert_eq!(placed, [("A1".to_string(), 0), ("A2".to_string(), 24)]);
}

fn dissolve() -> Value {
    let t = |v: f64| json!({"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": v});
    let r = |s: f64, d: f64| json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": t(s), "duration": t(d)});
    let clip = |s: f64, d: f64| {
        json!({"OTIO_SCHEMA": "Clip.1", "name": "1", "source_range": r(s, d),
        "media_reference": {"OTIO_SCHEMA": "ExternalReference.1", "target_url": "/media/1.mp4"}})
    };
    json!({"OTIO_SCHEMA": "Timeline.1", "tracks": {"OTIO_SCHEMA": "Stack.1", "children": [
        {"OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
            clip(10.0, 40.0),
            {"OTIO_SCHEMA": "Transition.1", "name": "Cross Dissolve",
             "in_offset": t(5.0), "out_offset": t(5.0), "metadata": {}},
            clip(60.0, 30.0),
        ]},
    ]}})
}

#[test]
fn a_split_before_a_dissolve_changes_only_the_dissolve() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req(
        "timeline.import",
        json!({"otio": dissolve(), "mode": "append"}),
    ));
    f.ok(req("edit.split", json!({"at": "20f"})));
    let change = &f.editor.history_view(1).unwrap().0[0].change;
    let timelines = change.timelines.as_ref().unwrap();
    let tl = &timelines
        .modified
        .iter()
        .find(|(id, _)| id.to_string() == "t1")
        .unwrap()
        .1;
    let track = &tl
        .tracks
        .as_ref()
        .unwrap()
        .modified
        .iter()
        .find(|(id, _)| id.to_string() == "tr2")
        .unwrap()
        .1;
    let transitions = track.transitions.as_ref().unwrap();
    assert!(transitions.removed.is_empty() && transitions.added.is_empty());
    assert!(transitions.order.is_none() && transitions.runs.is_empty());
    assert_eq!(transitions.modified.len(), 1);
    let (id, swap) = &transitions.modified[0];
    assert_eq!(id.to_string(), "t1");
    assert_eq!(
        (
            swap.before.from.map(|c| c.to_string()),
            swap.after.from.map(|c| c.to_string()),
        ),
        (Some("c1".to_string()), Some("c5".to_string()))
    );
    let mut expected = swap.before.clone();
    expected.from = swap.after.from;
    assert_eq!(expected, swap.after);
}

#[test]
fn a_dissolve_into_a_still_at_its_source_start_comes_in() {
    let t = |v: f64| json!({"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": v});
    let r = |s: f64, d: f64| json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": t(s), "duration": t(d)});
    let clip = |file: &str, range: Value, available: Value| {
        json!({"OTIO_SCHEMA": "Clip.1", "name": file, "source_range": range,
        "media_reference": {"OTIO_SCHEMA": "ExternalReference.1",
            "target_url": format!("/media/{file}"), "available_range": available}})
    };
    let doc = json!({"OTIO_SCHEMA": "Timeline.1", "tracks": {"OTIO_SCHEMA": "Stack.1", "children": [
        {"OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [
            clip("1.mp4", r(0.0, 50.0), r(0.0, 100.0)),
            {"OTIO_SCHEMA": "Transition.1", "name": "Cross Dissolve",
             "in_offset": t(15.0), "out_offset": t(15.0), "metadata": {}},
            clip("photo.png", r(0.0, 75.0), r(0.0, 1.0)),
        ]},
    ]}});
    let mut f = Fixture::new(&[(4.0, false)]);
    f.env = std::mem::take(&mut f.env).with("/media/photo.png", still_info(4000, 3000));
    f.ok(req("timeline.import", json!({"otio": doc})));
    let x = &f.editor.project().tracks(&f.sheet()).at(0).transitions;
    let kept: Vec<(i64, i64)> = x.iter().map(|x| (x.before, x.after)).collect();
    assert_eq!(kept, [(15, 15)]);
}

#[test]
fn transition_ids_come_back_from_an_otio_file() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("timeline.import", json!({"otio": dissolve()})));
    assert_eq!(as_saved(&reopened(&f)), as_saved(f.editor.project()));
}

#[test]
fn imported_otio_compound_opens_edits_closes_and_keeps_sequence_id() {
    let mut src = Fixture::new(&[(4.0, true)]);
    let a = src.append("m1", 0, 50);
    src.ok(req("edit.compound", json!({"clips": [a]})));
    let mut f = Fixture::new(&[]);
    f.env = FakeEnv::default().with(
        "/media/1.mp4",
        media_info(4.0, Rational::new(25, 1).unwrap(), true),
    );
    f.ok(req("timeline.import", json!({"otio": written(&src)})));
    let id = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    let seq_id = {
        let p = f.editor.project();
        let k = p
            .clip_compound(&p.clip(&p.open_sheet(), id).unwrap())
            .unwrap();
        assert!(k.kept_otio.is_some());
        k.sequence_id.clone()
    };
    f.ok(req("compound.open", json!({"clip": id})));
    f.append("m1", 50, 80);
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    let k = p
        .clip_compound(&p.clip(&p.open_sheet(), id).unwrap())
        .unwrap();
    assert_eq!(k.sequence_id, seq_id);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
    let doc = written(&f);
    let inner = doc["tracks"]["children"][0]["children"][0]["children"][0]["children"]
        .as_array()
        .unwrap();
    assert_eq!(inner.len(), 2);
}

#[test]
fn compound_markers_roundtrip_through_otio_without_becoming_outer_markers() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let r = f.ok(req("edit.compound", json!({"clips": [a]})));
    let id = ClipId::deserialize(&r.result["clips"][0]).unwrap();
    f.ok(req("compound.open", json!({"clip": id})));
    f.ok(req(
        "markers.add",
        json!({"at": "10f", "name": "inner", "color": "blue"}),
    ));
    f.ok(req("compound.close", json!({})));
    let doc = written(&f);
    assert_eq!(
        doc["tracks"]["children"][0]["children"][0]["markers"],
        json!([])
    );
    let mut f2 = Fixture::new(&[]);
    f2.env = FakeEnv::default().with(
        "/media/1.mp4",
        media_info(4.0, Rational::new(25, 1).unwrap(), true),
    );
    f2.ok(req("timeline.import", json!({"otio": doc})));
    assert!(f2.editor.project().markers(&f2.sheet()).is_empty());
    let imported_id = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    let p2 = f2.editor.project();
    let k = p2
        .clip_compound(&p2.clip(&p2.open_sheet(), imported_id).unwrap())
        .unwrap();
    assert_eq!(k.sheet.markers.len(), 1);
    assert_eq!(
        (k.sheet.markers[0].name.as_str(), k.sheet.markers[0].at),
        ("inner", 10)
    );
    f2.ok(req("compound.open", json!({"clip": imported_id})));
    assert_eq!(f2.editor.project().markers(&f2.sheet()).len(), 1);
    assert_eq!(f2.editor.project().markers(&f2.sheet())[0].name, "inner");
    assert_eq!(
        vidcut_edit::validate::violations(f2.editor.project(), &f2.sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn compound_start_tc_round_trips_in_otio_with_zero_based_source_range() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    f.ok(req(
        "edit.compound",
        json!({"clips": [a], "start_tc": "01:02:03:04"}),
    ));
    let doc = written(&f);
    let stack = &doc["tracks"]["children"][0]["children"][0];
    assert_eq!(stack["source_range"]["start_time"]["value"], json!(0.0));
    assert_eq!(
        stack["metadata"]["vidcut"]["compound"]["start_tc"],
        json!(93079)
    );

    let mut f2 = Fixture::new(&[]);
    f2.env = FakeEnv::default().with(
        "/media/1.mp4",
        media_info(4.0, Rational::new(25, 1).unwrap(), true),
    );
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let imported_id = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    assert_eq!(
        f2.editor
            .project()
            .clip_compound(&f2.editor.project().clip(&f2.sheet(), imported_id).unwrap())
            .unwrap()
            .sheet
            .start_tc,
        93079
    );
    f2.ok(req("compound.open", json!({"clip": imported_id})));
    assert_eq!(f2.editor.project().timecode(0), "01:02:03:04");
}

#[test]
fn nested_cross_rate_compounds_round_trip_through_otio() {
    let r25 = Rational::new(25, 1).unwrap();
    let r24 = Rational::new(24, 1).unwrap();
    let mut f = Fixture::new(&[]);
    f.env = FakeEnv::default().with("/media/p25.mp4", media_info(4.0, r25, true));
    f.ok(req("media.add", json!({"paths": ["/media/p25.mp4"]})));
    let inner_src = f.append("m1", 0, 30);
    let b_hosts: Vec<String> = serde_json::from_value(
        f.ok(req("edit.compound", json!({"clips": [inner_src]})))
            .result["clips"]
            .clone(),
    )
    .unwrap();
    let b_id = f.editor.project().compounds[0].id;
    f.ok(req(
        "timeline.new",
        json!({"name": "A24", "own": {"fps": "24"}}),
    ));
    let b_on_24: Vec<String> = serde_json::from_value(
        f.ok(req("edit.append", json!({"compound": b_id}))).result["clips"].clone(),
    )
    .unwrap();
    f.ok(req("edit.compound", json!({"clips": [&b_on_24[0]]})));
    let a_id = f
        .editor
        .project()
        .compounds
        .iter()
        .find(|k| k.id != b_id)
        .unwrap()
        .id;
    f.ok(req(
        "timeline.new",
        json!({"name": "H30", "own": {"fps": "30"}}),
    ));
    f.ok(req("edit.append", json!({"compound": a_id})));
    assert!(!b_hosts.is_empty());
    let doc = written(&f);

    let mut f2 = Fixture::new(&[]);
    f2.env = FakeEnv::default().with("/media/p25.mp4", media_info(4.0, r25, true));
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let p2 = f2.editor.project();
    assert_eq!(
        vidcut_edit::validate::violations(p2, &p2.open_sheet()),
        Vec::<String>::new()
    );
    assert!(p2.compounds.iter().any(|k| k.sheet.fps == r25));
    assert!(p2.compounds.iter().any(|k| k.sheet.fps == r24));
    assert!(
        vidcut_plan::render::flatten(p2, &p2.open_sheet(), 0, p2.end(&p2.open_sheet())).is_ok()
    );

    let mut foreign = doc;
    foreign["metadata"]["vidcut"]
        .as_object_mut()
        .unwrap()
        .remove("project");
    let mut f3 = Fixture::new(&[]);
    f3.env = FakeEnv::default().with("/media/p25.mp4", media_info(4.0, r25, true));
    f3.ok(req("timeline.import", json!({"otio": foreign})));
    let outer_id = f3.editor.project().tracks(&f3.sheet()).at(0).clips[0].id;
    f3.ok(req("compound.open", json!({"clip": outer_id})));
    assert_eq!(f3.editor.project().fps(), r24);
    let inner_id = f3.editor.project().tracks(&f3.sheet()).at(0).clips[0].id;
    f3.ok(req("compound.open", json!({"clip": inner_id})));
    assert_eq!(f3.editor.project().fps(), r25);
    f3.ok(req("compound.close", json!({"to": 0})));
    let p3 = f3.editor.project();
    assert_eq!(
        vidcut_edit::validate::violations(p3, &p3.open_sheet()),
        Vec::<String>::new()
    );
    assert!(
        vidcut_plan::render::flatten(p3, &p3.open_sheet(), 0, p3.end(&p3.open_sheet())).is_ok()
    );
}

#[test]
fn adjustment_clip_round_trips_through_otio() {
    let mut f = Fixture::new(&[(5.0, false)]);
    f.append("m1", 0, 50);
    let added = f.ok(req(
        "adjustment.add",
        json!({"at": "0f", "duration": "50f"}),
    ));
    let id = ClipId::deserialize(&added.result["clip"]).unwrap();
    f.ok(req(
        "picture.set",
        json!({"clips": id, "zoom": 0.5, "crop_left": 0.1, "opacity": 0.5}),
    ));
    f.ok(req(
        "effects.add",
        json!({"clips": id, "kind": "gaussian_blur"}),
    ));
    f.ok(req(
        "grade.set",
        json!({"clips": id, "offset": [0.2, 0.2, 0.2]}),
    ));
    let doc = export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        Locations::Absolute,
    )
    .unwrap();
    let picture = f
        .editor
        .project()
        .clip(&f.sheet(), id)
        .unwrap()
        .picture
        .clone();

    let mut f2 = Fixture::new(&[]);
    f2.env = FakeEnv::default().with(
        "/media/1.mp4",
        media_info(5.0, Rational::new(25, 1).unwrap(), false),
    );
    f2.ok(req(
        "timeline.import",
        json!({"otio": doc, "mode": "replace"}),
    ));
    let imported = &f2.editor.project().tracks(&f2.sheet()).at(1).clips[0];
    assert_eq!(
        (imported.is_adjustment(), &imported.picture),
        (true, &picture)
    );
}

#[test]
fn used_media_and_otio_bundle_include_referenced_project_fonts() {
    let mut f = Fixture::new(&[(5.0, false)]);
    let font = vidcut_project::model::FontFile {
        family: "Brand Sans".into(),
        families: vec!["Brand Display".into()],
        weight: 700,
        italic: false,
        style: "Bold".into(),
    };
    f.env = std::mem::take(&mut f.env).with_font("/fonts/BrandSans-Bold.ttf", font);
    f.ok(req(
        "media.add",
        json!({"paths": ["/fonts/BrandSans-Bold.ttf"]}),
    ));
    let font_id = f
        .editor
        .project()
        .media
        .iter()
        .find(|m| m.is_font())
        .unwrap()
        .id;
    let secondary = vidcut_project::model::FontFile {
        family: "Multi Family".into(),
        families: vec!["Multi Alt".into()],
        weight: 400,
        italic: false,
        style: "Regular".into(),
    };
    f.env = std::mem::take(&mut f.env).with_font("/fonts/Multi.ttc", secondary);
    f.ok(req("media.add", json!({"paths": ["/fonts/Multi.ttc"]})));
    let multi_id = f
        .editor
        .project()
        .media
        .iter()
        .find(|m| m.name == "Multi.ttc")
        .unwrap()
        .id;
    f.ok(req(
        "titles.add",
        json!({"text": "Hi", "at": "0f", "duration": "25f", "style": {"font": "Brand Sans"}}),
    ));
    let v = f.append("m1", 0, 25);
    let added = f.ok(req("comp.add", json!({"clip": v, "tool": "text_plus"})));
    let tp_node = added.result["node"].as_str().unwrap().to_string();
    f.ok(req(
        "comp.set",
        json!({"clip": v, "node": tp_node, "font": "Multi Alt"}),
    ));
    let used = used_media(f.editor.project(), &f.sheet(), None);
    assert!(used.contains(&font_id));
    assert!(used.contains(&multi_id));
    let doc = export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        Locations::Absolute,
    )
    .unwrap();
    let mut f2 = Fixture::new(&[(5.0, false)]);
    f2.ok(req(
        "timeline.import",
        json!({"otio": doc, "mode": "replace"}),
    ));
    assert!(
        f2.editor
            .project()
            .media
            .iter()
            .any(|m| m.is_font() && m.name == "BrandSans-Bold.ttf")
    );
    assert!(
        f2.editor
            .project()
            .media
            .iter()
            .any(|m| m.is_font() && m.name == "Multi.ttc")
    );
}

#[test]
fn used_media_and_otio_roundtrip_include_text_plus_cls_fonts() {
    let mut f = Fixture::new(&[(5.0, false)]);
    let cls_font = vidcut_project::model::FontFile {
        family: "CLS Display".into(),
        families: Vec::new(),
        weight: 400,
        italic: false,
        style: "Regular".into(),
    };
    let key_font = vidcut_project::model::FontFile {
        family: "Ümlaut Sans".into(),
        families: Vec::new(),
        weight: 700,
        italic: false,
        style: "Bold".into(),
    };
    f.env = std::mem::take(&mut f.env)
        .with_font("/fonts/cls.ttf", cls_font)
        .with_font("/fonts/umlaut.ttf", key_font);
    f.ok(req(
        "media.add",
        json!({"paths": ["/fonts/cls.ttf", "/fonts/umlaut.ttf"]}),
    ));
    let id_of = |name: &str| {
        f.editor
            .project()
            .media
            .iter()
            .find(|m| m.name == name)
            .unwrap()
            .id
    };
    let (cls_id, key_id) = (id_of("cls.ttf"), id_of("umlaut.ttf"));
    let v = f.append("m1", 0, 25);
    let added = f.ok(req("comp.add", json!({"clip": v, "tool": "text_plus"})));
    let tp = added.result["node"].as_str().unwrap().to_string();
    f.ok(req(
        "comp.set",
        json!({"clip": v, "node": tp, "text": "Hello", "modifiers": [{"kind": "character_level_styling"}]}),
    ));
    f.ok(req(
        "comp.set",
        json!({"clip": v, "node": tp, "modifier": 1, "char_range": [0, 2], "font": "CLS Display"}),
    ));
    f.ok(req(
        "comp.key",
        json!({"clip": v, "node": tp, "modifier": 1, "frame": 0}),
    ));
    f.ok(req(
        "comp.set",
        json!({"clip": v, "node": tp, "modifier": 1, "frame": 5, "char_range": [2, 5], "font": "ümlaut sans"}),
    ));
    let used = used_media(f.editor.project(), &f.sheet(), None);
    assert!(used.contains(&cls_id));
    assert!(used.contains(&key_id));
    let doc = export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        Locations::Absolute,
    )
    .unwrap();
    let mut f2 = Fixture::new(&[(5.0, false)]);
    f2.ok(req(
        "timeline.import",
        json!({"otio": doc, "mode": "replace"}),
    ));
    assert!(
        f2.editor
            .project()
            .media
            .iter()
            .any(|m| m.is_font() && m.name == "cls.ttf")
    );
    assert!(
        f2.editor
            .project()
            .media
            .iter()
            .any(|m| m.is_font() && m.name == "umlaut.ttf")
    );
}

mod unheard_tests {
    use crate::test_support::{Fixture, track_index};
    use vidcut_interop::otio::unheard;

    #[test]
    fn unheard_emits_clip_track_and_solo_safe_notes_in_order() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 48);
        let mut p = f.editor.project().clone();
        let a1 = track_index(&p, &p.open_sheet(), "A1").unwrap();
        p.tracks_mut(&p.open_sheet()).head_mut(a1).volume_db = -3.0;
        p.tracks_mut(&p.open_sheet()).head_mut(a1).solo_safe = true;
        p.tracks_mut(&p.open_sheet())
            .clip_mut(a1, 0)
            .audio
            .as_mut()
            .unwrap()
            .reverb = Some(vidcut_project::reverb::first());
        let p_sheet = &p.open_sheet();
        let a2_id =
            vidcut_edit::ops::add_track(&mut p, p_sheet, vidcut_project::model::TrackKind::Audio);
        let a2 = track_index(&p, &p.open_sheet(), &a2_id).unwrap();
        p.tracks_mut(&p.open_sheet()).head_mut(a2).solo = true;
        assert_eq!(
            unheard(&p, &p.open_sheet(), None),
            vec![
                (
                    "reverb_kept",
                    "The Reverb stays in vidcut's own metadata, so other editors won't hear it: c2"
                        .into(),
                ),
                (
                    "track_fader_kept",
                    "The track fader stays in vidcut's own metadata, so other editors won't hear it: A1".into(),
                ),
                (
                    "solo_safe_kept",
                    "Solo Safe stays in vidcut's own metadata, so other editors won't hear it: A1".into(),
                ),
            ]
        );
    }

    #[test]
    fn unheard_skips_clips_outside_export_span() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 48);
        let mut p = f.editor.project().clone();
        let a1 = track_index(&p, &p.open_sheet(), "A1").unwrap();
        p.tracks_mut(&p.open_sheet()).head_mut(a1).volume_db = -6.0;
        assert!(unheard(&p, &p.open_sheet(), Some((48, 96))).is_empty());
    }
}
