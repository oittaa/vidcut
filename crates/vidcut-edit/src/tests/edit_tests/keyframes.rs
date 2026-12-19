use crate::test_support::Fixture;
use serde_json::json;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{ClipId, Effect, EffectValue};

fn req(method: &str, params: serde_json::Value) -> serde_json::Value {
    json!({ "method": method, "params": params })
}

fn v1_id(f: &Fixture) -> ClipId {
    f.v1()[0].0
}

fn a1_id(f: &Fixture) -> ClipId {
    f.track("A1")[0].0
}

#[test]
fn linear_zoom_through_keyframes_add_is_a_quarter_at_frame_15() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "zoom", "at": 0, "value": 0.1}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "zoom", "at": 30, "value": 0.4}),
    ));
    let picture = f
        .editor
        .project()
        .clip(&f.sheet(), v1_id(&f))
        .and_then(|c| c.picture.clone())
        .unwrap_or_default();
    assert_eq!(picture.scale_at(15.0), [0.25, 0.25]);
    assert!(picture.has_keys(PictureValue::Zoom));
}

fn blurred() -> Fixture {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "effects.add",
        json!({"clips": "c1", "kind": "gaussian_blur"}),
    ));
    f
}

fn strength() -> serde_json::Value {
    json!({"effect": 0, "value": "strength"})
}

fn effect(f: &Fixture) -> Effect {
    f.editor
        .project()
        .clip(&f.sheet(), v1_id(f))
        .and_then(|c| c.picture.clone())
        .map(|p| p.effects[0].clone())
        .expect("an effect")
}

#[test]
fn keyframes_add_keys_an_effect_value() {
    let mut f = blurred();
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": strength(), "at": 10, "value": 0.7}),
    ));
    assert_eq!(effect(&f).value_at(EffectValue::Strength, 10.0), 0.7);
}

#[test]
fn a_keyframe_out_of_range_is_refused() {
    let mut f = blurred();
    let got = f.err(req(
        "keyframes.add",
        json!({"clips": "c1", "param": strength(), "at": 10, "value": 7.0}),
    ));
    assert!(got.message.contains("from 0 to 1"), "{}", got.message);
}

#[test]
fn keyframes_add_refuses_a_value_of_another_kind() {
    let mut f = blurred();
    let got = f.err(req(
        "keyframes.add",
        json!({"clips": "c1", "param": {"effect": 0, "value": "gamma"}, "at": 10}),
    ));
    assert!(got.message.contains("that value"), "{}", got.message);
}

#[test]
fn removing_the_last_key_leaves_no_list() {
    let mut f = blurred();
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": strength(), "at": 10}),
    ));
    f.ok(req(
        "keyframes.remove",
        json!({"clips": "c1", "param": strength()}),
    ));
    assert_eq!(effect(&f).keys, vec![]);
}

#[test]
fn effects_set_at_puts_a_key_and_keeps_the_plain_value() {
    let mut f = blurred();
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": strength(), "at": 10, "value": 0.2}),
    ));
    f.ok(req(
        "effects.set",
        json!({"clip": "c1", "effect": 0, "at": 20, "strength": 0.9}),
    ));
    let e = effect(&f);
    assert_eq!(
        (
            e.value_at(EffectValue::Strength, 20.0),
            e.plain(EffectValue::Strength)
        ),
        (0.9, 0.4)
    );
}

#[test]
fn effects_set_of_a_keyed_value_needs_at() {
    let mut f = blurred();
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": strength(), "at": 10}),
    ));
    let got = f.err(req(
        "effects.set",
        json!({"clip": "c1", "effect": 0, "strength": 0.9}),
    ));
    assert!(got.message.contains("give `at`"), "{}", got.message);
}

#[test]
fn effects_key_keys_each_value_of_the_effect() {
    let mut f = blurred();
    f.ok(req(
        "effects.key",
        json!({"clip": "c1", "effect": 0, "at": 10}),
    ));
    assert_eq!(effect(&f).keys.len(), 11);
}

#[test]
fn effects_set_keys_only_the_number_that_changes() {
    let mut f = blurred();
    f.ok(req(
        "effects.key",
        json!({"clip": "c1", "effect": 0, "at": 0}),
    ));
    f.ok(req(
        "effects.set",
        json!({"clip": "c1", "effect": 0, "at": 10, "horizontal_channels": [0.5, 1.0, 1.0, 1.0]}),
    ));
    assert_eq!(effect(&f).keys_of(EffectValue::HorizontalGreen).len(), 1);
}

#[test]
fn a_retime_keeps_an_effect_key_at_its_place_in_the_clip() {
    let mut f = blurred();
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": strength(), "at": 10}),
    ));
    let old = f
        .editor
        .project()
        .clip(&f.sheet(), v1_id(&f))
        .expect("a clip")
        .cloned();
    let mut new = old.clone();
    new.source_in = 30;
    let mut e = effect(&f);
    e.renumber(&vidcut_project::renumber::Moved::between(
        old.view(),
        new.view(),
    ));
    assert_eq!(e.keys_of(EffectValue::Strength)[0].frame, 40);
}

#[test]
fn keyframes_paste_refuses_an_effect_of_another_kind() {
    let mut f = blurred();
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": {"effect": 0, "value": "blend"}, "at": 10}),
    ));
    let copied = f.ok(req("keyframes.copy", json!({"clip": "c1"}))).result;
    f.ok(req("effects.add", json!({"clips": "c1", "kind": "glow"})));
    f.ok(req(
        "effects.move",
        json!({"clip": "c1", "effect": 1, "to": 0}),
    ));
    let got = f.err(req(
        "keyframes.paste",
        json!({"clips": "c1", "at": 40, "keyframes": copied["keyframes"]}),
    ));
    assert!(got.message.contains("kind"), "{}", got.message);
}

#[test]
fn effects_key_on_a_keyed_frame_removes_its_keys() {
    let mut f = blurred();
    let key = json!({"clip": "c1", "effect": 0, "at": 10});
    f.ok(req("effects.key", key.clone()));
    f.ok(req("effects.key", key));
    assert_eq!(effect(&f).keys, vec![]);
}

#[test]
fn effects_key_with_an_ease_needs_a_key_there() {
    let mut f = blurred();
    let got = f.err(req(
        "effects.key",
        json!({"clip": "c1", "effect": 0, "at": 10, "ease": "ease_in"}),
    ));
    assert!(got.message.contains("no keyframes"), "{}", got.message);
}

#[test]
fn a_list_names_the_effect_and_its_value() {
    let mut f = blurred();
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": strength(), "at": 10}),
    ));
    let got = f.ok(req("keyframes.list", json!({"clips": "c1"}))).result;
    assert_eq!(got["clips"][0]["param"], strength());
}

#[test]
fn a_copied_effect_key_pastes_later() {
    let mut f = blurred();
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": strength(), "at": 10, "value": 0.7}),
    ));
    let copied = f.ok(req("keyframes.copy", json!({"clip": "c1"}))).result;
    f.ok(req(
        "keyframes.paste",
        json!({"clips": "c1", "at": 40, "keyframes": copied["keyframes"]}),
    ));
    assert_eq!(effect(&f).value_at(EffectValue::Strength, 40.0), 0.7);
}

#[test]
fn a_reset_removes_the_keys() {
    let mut f = blurred();
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": strength(), "at": 10}),
    ));
    f.ok(req("effects.reset", json!({"clip": "c1", "effect": 0})));
    assert_eq!(effect(&f).keys, vec![]);
}

#[test]
fn pan_keyframes_add_and_interpolate() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c2", "param": "pan", "at": 0, "value": -50.0}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c2", "param": "pan", "at": 20, "value": 50.0}),
    ));
    let clip = f
        .editor
        .project()
        .clip(&f.sheet(), a1_id(&f))
        .expect("a clip");
    assert_eq!(clip.pan_at(10.0), Some(0.0));
}

#[test]
fn pan_keyframes_set_changes_value() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c2", "param": "pan", "at": 20, "value": 50.0}),
    ));
    f.ok(req(
        "keyframes.set",
        json!({"clips": "c2", "param": "pan", "at": 20, "by": 25.0}),
    ));
    let listed = f.ok(req("keyframes.list", json!({"clips": "c2"}))).result;
    assert_eq!(listed["clips"][0]["param"], "pan");
    assert_eq!(listed["clips"][0]["keyframes"][0]["value"], 75.0);
}

#[test]
fn pan_keyframes_move_shifts_frame() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c2", "param": "pan", "at": 20, "value": 50.0}),
    ));
    f.ok(req(
        "keyframes.move",
        json!({"clips": "c2", "param": "pan", "frames": 20, "to": 30}),
    ));
    let listed = f.ok(req("keyframes.list", json!({"clips": "c2"}))).result;
    assert_eq!(listed["clips"][0]["keyframes"][0]["at"], 30);
}

#[test]
fn pan_keyframes_copy_and_paste() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c2", "param": "pan", "at": 0, "value": -50.0}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c2", "param": "pan", "at": 20, "value": 50.0}),
    ));
    let copied = f.ok(req("keyframes.copy", json!({"clip": "c2"}))).result;
    f.ok(req(
        "keyframes.paste",
        json!({"clips": "c2", "at": 40, "keyframes": copied["keyframes"]}),
    ));
    let clip = f
        .editor
        .project()
        .clip(&f.sheet(), a1_id(&f))
        .expect("a clip");
    assert_eq!(
        (clip.pan_at(40.0), clip.pan_at(60.0)),
        (Some(-50.0), Some(50.0))
    );
}

#[test]
fn pan_keyframes_set_adds_ease_handle() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 0, "value": -50.0}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 20, "value": 50.0}),
    ));
    f.ok(req(
        "keyframes.set",
        json!({"clips": "c1", "param": "pan", "at": 0, "ease": "ease_out"}),
    ));
    let a = f
        .editor
        .project()
        .clip(&f.sheet(), a1_id(&f))
        .unwrap()
        .clip
        .audio
        .as_ref()
        .unwrap();
    assert!(a.pan_keys[0].out_handle.is_some());
}

#[test]
fn pan_keyframes_remove_clears_all_keys() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 0, "value": -50.0}),
    ));
    f.ok(req(
        "keyframes.remove",
        json!({"clips": "c1", "param": "pan"}),
    ));
    assert!(
        f.editor
            .project()
            .clip(&f.sheet(), a1_id(&f))
            .and_then(|c| c.clip.audio.as_ref())
            .is_some_and(|a| a.pan_keys.is_empty())
    );
}

#[test]
fn a_pan_keyframe_past_the_edge_goes_to_the_edge() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c2", "param": "pan", "at": 0, "value": 120.0}),
    ));
    let clip = f
        .editor
        .project()
        .clip(&f.sheet(), a1_id(&f))
        .expect("a clip");
    assert_eq!(clip.pan_at(0.0), Some(100.0));
}

#[test]
fn clip_set_pan_on_keyed_clip_needs_at() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
    ));
    let err = f.err(req("clip.set", json!({"clips": "c1", "pan": 50.0})));
    assert!(err.message.contains("give `at`"), "{}", err.message);
}

#[test]
fn clip_set_pan_with_at_adds_keyframe_without_overwriting_pan() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req("clip.set", json!({"clips": "c1", "pan": -20.0})));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
    ));
    f.ok(req(
        "clip.set",
        json!({"clips": "c1", "pan": 100.0, "at": 20}),
    ));
    let c = f
        .editor
        .project()
        .clip(&f.sheet(), a1_id(&f))
        .expect("a clip");
    let a = c.audio.as_ref().expect("audio");
    assert_eq!((a.pan, c.pan_at(10.0)), (-20.0, Some(0.0)));
}

#[test]
fn clip_set_gain_db_with_at_places_keyframe_on_content_frame() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(req(
        "edit.change_speed",
        json!({"clips": "c1", "speed": 2.0}),
    ));
    f.ok(req(
        "keyframes.add",
        json!({"clips": "c1", "at": 0, "value": 0.0}),
    ));
    f.ok(req(
        "clip.set",
        json!({"clips": "c1", "gain_db": -6.0, "at": 10}),
    ));
    let keys = &f
        .editor
        .project()
        .clip(&f.sheet(), a1_id(&f))
        .unwrap()
        .clip
        .audio
        .as_ref()
        .unwrap()
        .gain_keys;
    assert_eq!((keys[1].frame, keys[1].value), (10, -6.0));
}

#[test]
fn scale_skew_bilinearly_maps_keys_and_handles_and_rejects_collisions() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    for (at, value) in [(10, 0.0), (20, 0.5), (30, 1.0)] {
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": "opacity", "at": at, "value": value}),
        ));
    }
    f.ok(req(
        "keyframes.set",
        json!({"clips": "c1", "param": "opacity", "at": 20, "out": {"frames": 4.0, "value": 0.2}}),
    ));
    f.ok(req(
        "keyframes.scale",
        json!({
            "clip": "c1",
            "keys": [{"param": "opacity", "frames": [10, 20, 30]}],
            "skew": {
                "from_t": [10.0, 30.0],
                "from_v": [0.0, 1.0],
                "corners": [[10.0, 1.0], [50.0, 0.6], [10.0, 0.0], [30.0, 0.0]]
            }
        }),
    ));
    let keys = &f
        .editor
        .project()
        .clip(&f.sheet(), v1_id(&f))
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .opacity_keys;
    assert_eq!(keys.len(), 3);
    assert_eq!((keys[0].frame, keys[1].frame, keys[2].frame), (10, 25, 50));
    assert!((keys[0].value - 0.0).abs() < 1e-6);
    assert!((keys[1].value - 0.4).abs() < 1e-6);
    assert!((keys[2].value - 0.6).abs() < 1e-6);
    let out = keys[1].out_handle.unwrap();
    assert!((out.frames - 8.0).abs() < 1e-6);
    assert!((out.value - 0.12).abs() < 1e-6);
    let err = f.err(req(
        "keyframes.scale",
        json!({
            "clip": "c1",
            "keys": [{"param": "opacity", "frames": [10, 25, 50]}],
            "skew": {
                "from_t": [10.0, 50.0],
                "from_v": [0.0, 1.0],
                "corners": [[10.0, 1.0], [10.0, 1.0], [10.0, 0.0], [10.0, 0.0]]
            }
        }),
    ));
    assert!(err.message.contains("one frame"), "{}", err.message);
}
