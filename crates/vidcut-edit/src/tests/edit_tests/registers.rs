use crate::test_support::Fixture;
use serde_json::json;
use vidcut_commands::{ClipAttribute, PasteKeyTiming, RegisterScope};
use vidcut_edit::registers::*;

#[test]
fn capture_bakes_media_color_and_flags_and_roundtrips_global() {
    let mut f = Fixture::new(&[(5.0, true)]);
    let a = f.append("m1", 0, 50);
    f.ok(json!({
        "method": "media.set",
        "params": { "media": "m1", "color": "teal" }
    }));
    f.ok(json!({
        "method": "media.flags.add",
        "params": { "media": ["m1"], "color": "blue" }
    }));
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [a], "param": "opacity", "at": "0f", "value": 0.6 }
    }));
    let p = f.editor.project();
    let reg = capture(
        p,
        &p.open_sheet(),
        a,
        Some("Grade Look".into()),
        Some(vec![
            ClipAttribute::Opacity,
            ClipAttribute::ClipColor,
            ClipAttribute::Flags,
        ]),
        PasteKeyTiming::None,
        false,
        RegisterScope::Global,
        Some(1234),
    )
    .unwrap();
    assert_eq!(reg.name, "Grade Look");
    assert_eq!(reg.clips[0].clip.color.as_deref(), Some("teal"));
    assert!(reg.clips[0].clip.media().is_none());
    assert_eq!(reg.flags, vec!["blue"]);
    assert_eq!(reg.keyframes, PasteKeyTiming::None);

    let raw = [
        serde_json::Value::Null,
        serde_json::to_value(&reg).unwrap(),
        serde_json::Value::Null,
        serde_json::Value::Null,
        serde_json::Value::Null,
    ];
    let text = String::from_utf8(encode_raw(&raw).unwrap()).unwrap();
    let reloaded = slots_from_raw(parse_raw(&text).unwrap());
    assert_eq!(reloaded[1].register(), Some(&reg));
    let mut cleared = raw;
    cleared[1] = serde_json::Value::Null;
    let cleared_text = String::from_utf8(encode_raw(&cleared).unwrap()).unwrap();
    assert_eq!(
        slots_from_raw(parse_raw(&cleared_text).unwrap())[1],
        Slot::Empty
    );
}

#[test]
fn capture_includes_speed_when_retimed_and_rejects_remove_only_attributes() {
    let mut f = Fixture::new(&[(8.0, false), (5.0, false)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m2", 0, 50);
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [b], "param": "opacity", "at": "0f", "value": 0.5 }
    }));
    let normal = capture(
        f.editor.project(),
        &f.sheet(),
        b,
        None,
        None,
        PasteKeyTiming::Maintain,
        false,
        RegisterScope::Project,
        Some(1),
    )
    .unwrap();
    assert!(!normal.attributes.contains(&ClipAttribute::Speed));

    f.ok(json!({
        "method": "speed.set",
        "params": { "clips": [a], "at": "0f", "speed": 2.0, "ripple": false }
    }));
    let retimed = capture(
        f.editor.project(),
        &f.sheet(),
        a,
        None,
        None,
        PasteKeyTiming::Maintain,
        true,
        RegisterScope::Project,
        Some(2),
    )
    .unwrap();
    assert!(retimed.attributes.contains(&ClipAttribute::Speed));

    for bad in [
        ClipAttribute::VoiceIsolation,
        ClipAttribute::DialogueLeveler,
    ] {
        let err = capture(
            f.editor.project(),
            &f.sheet(),
            b,
            None,
            Some(vec![bad]),
            PasteKeyTiming::Maintain,
            false,
            RegisterScope::Global,
            Some(3),
        )
        .unwrap_err();
        assert_eq!(err.code, vidcut_base::error::ErrorCode::Usage);
    }
}
