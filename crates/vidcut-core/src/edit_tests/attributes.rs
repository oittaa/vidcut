use crate::test_support::Fixture;
use serde_json::json;
use vidcut_commands::{ClipAttribute, PasteKeyTiming};
use vidcut_edit::ops::attributes::*;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::model::ElasticWave;
use vidcut_project::model::MediaId;

#[test]
fn flags_attribute_picked_pasted_and_removed() {
    let mut f = Fixture::new(&[(5.0, false), (5.0, false)]);
    let c1 = f.append("m1", 0, 60);
    let c2 = f.append("m2", 0, 60);
    let p = f.editor.project();
    let before = picked_at_open(p, &[p.clip(&p.open_sheet(), c1).unwrap().cloned()]);
    assert!(!before.contains(&ClipAttribute::Flags));

    f.ok(json!({ "method": "media.flags.add", "params": { "media": ["m1"], "color": "blue" } }));
    f.ok(json!({ "method": "media.flags.add", "params": { "media": ["m1"], "color": "red" } }));
    f.ok(json!({ "method": "media.flags.add", "params": { "media": ["m2"], "color": "green" } }));
    let p = f.editor.project();
    let after = picked_at_open(p, &[p.clip(&p.open_sheet(), c1).unwrap().cloned()]);
    assert!(after.contains(&ClipAttribute::Flags));

    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": { "clips": [c2], "from": c1, "attributes": ["flags"] }
    }));
    assert_eq!(
        f.editor.project().media(MediaId::new(2)).unwrap().flags,
        vec!["blue", "red"]
    );

    f.ok(json!({
        "method": "clip.remove_attributes",
        "params": { "clips": [c2], "attributes": ["flags"] }
    }));
    assert!(
        f.editor
            .project()
            .media(MediaId::new(2))
            .unwrap()
            .flags
            .is_empty()
    );
}

#[test]
fn paste_keyed_speed_maintain_timing_and_ripple() {
    let mut f = Fixture::new(&[(12.0, false), (12.0, false), (4.0, false)]);
    let c1 = f.append("m1", 0, 100);
    let c2 = f.append("m2", 0, 120);
    let c3 = f.append("m3", 0, 40);
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [c1], "param": "speed", "at": "40f" }
    }));
    f.ok(json!({
        "method": "speed.set",
        "params": { "clips": [c1], "at": "40f", "speed": 2.0, "ripple": false }
    }));

    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": {
            "clips": [c2],
            "from": c1,
            "attributes": ["speed"],
            "keyframes": "maintain",
            "ripple": false
        }
    }));
    let p = f.editor.project();
    let g2 = p.clip(&p.open_sheet(), c2).unwrap();
    assert_eq!(g2.duration, 120);
    assert_eq!(g2.speed_at(g2.start + 10), 1.0);
    assert_eq!(g2.speed_at(g2.start + 40), 2.0);
    assert_eq!(p.clip(&p.open_sheet(), c3).unwrap().start, 220);

    f.ok(json!({ "method": "history.undo", "params": {} }));
    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": {
            "clips": [c2],
            "from": c1,
            "attributes": ["speed"],
            "keyframes": "maintain",
            "ripple": true
        }
    }));
    let p = f.editor.project();
    let g2 = p.clip(&p.open_sheet(), c2).unwrap();
    assert_eq!(g2.duration, 80);
    assert_eq!(g2.speed_at(g2.start + 39), 1.0);
    assert_eq!(g2.speed_at(g2.start + 40), 2.0);
    assert_eq!(p.clip(&p.open_sheet(), c3).unwrap().start, 180);
}

#[test]
fn paste_keyed_speed_stretch_to_fit_and_ripple() {
    let mut f = Fixture::new(&[(12.0, false), (20.0, false), (4.0, false)]);
    let c1 = f.append("m1", 0, 100);
    let c2 = f.append("m2", 0, 200);
    let c3 = f.append("m3", 0, 40);
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [c1], "param": "speed", "at": "50f" }
    }));
    f.ok(json!({
        "method": "speed.set",
        "params": { "clips": [c1], "at": "50f", "speed": 2.0, "ripple": false }
    }));

    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": {
            "clips": [c2],
            "from": c1,
            "attributes": ["speed"],
            "keyframes": "stretch",
            "ripple": false
        }
    }));
    let p = f.editor.project();
    let g2 = p.clip(&p.open_sheet(), c2).unwrap();
    assert_eq!(g2.duration, 200);
    assert_eq!(g2.speed_at(g2.start + 99), 1.0);
    assert_eq!(g2.speed_at(g2.start + 100), 2.0);
    assert_eq!(p.clip(&p.open_sheet(), c3).unwrap().start, 300);

    f.ok(json!({ "method": "history.undo", "params": {} }));
    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": {
            "clips": [c2],
            "from": c1,
            "attributes": ["speed"],
            "keyframes": "stretch",
            "ripple": true
        }
    }));
    let p = f.editor.project();
    let g2 = p.clip(&p.open_sheet(), c2).unwrap();
    assert_eq!(g2.duration, 134);
    assert_eq!(g2.speed_at(g2.start + 66), 1.0);
    assert_eq!(g2.speed_at(g2.start + 67), 2.0);
    assert_eq!(p.clip(&p.open_sheet(), c3).unwrap().start, 234);
}

#[test]
fn paste_keyed_speed_updates_linked_audio_and_elastic_wave() {
    let mut f = Fixture::new(&[(12.0, true), (12.0, true)]);
    let v1 = f.append("m1", 0, 100);
    let v2 = f.append("m2", 0, 100);
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [v1], "param": "speed", "at": "40f" }
    }));
    f.ok(json!({
        "method": "speed.set",
        "params": { "clips": [v1], "at": "40f", "speed": 2.0, "ripple": false }
    }));
    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": {
            "clips": [v2],
            "from": v1,
            "attributes": ["speed"],
            "keyframes": "maintain",
            "ripple": true
        }
    }));
    let p = f.editor.project();
    assert!(vidcut_edit::validate::violations(p, &p.open_sheet()).is_empty());
    let a2 = &p.track(&p.open_sheet(), "A1").unwrap().clips[1];
    assert_eq!(a2.duration, 70);
    assert_eq!(a2.audio.as_ref().unwrap().elastic_wave, ElasticWave::Voice);
}

#[test]
fn paste_keyed_speed_forward_curve_onto_reversed_clip_uses_low_source_in() {
    let mut f = Fixture::new(&[(6.0, false), (6.0, false)]);
    let c1 = f.append("m1", 0, 100);
    let c2 = f.append("m2", 0, 100);
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [c1], "param": "speed", "at": "40f" }
    }));
    f.ok(json!({
        "method": "speed.set",
        "params": { "clips": [c1], "at": "40f", "speed": 2.0, "ripple": false }
    }));
    f.ok(json!({
        "method": "edit.change_speed",
        "params": { "clips": [c2], "speed": -1.0 }
    }));
    assert_eq!(
        f.editor.project().clip(&f.sheet(), c2).unwrap().source_in,
        100
    );
    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": {
            "clips": [c2],
            "from": c1,
            "attributes": ["speed"],
            "keyframes": "maintain",
            "ripple": true
        }
    }));
    let p = f.editor.project();
    assert!(vidcut_edit::validate::violations(p, &p.open_sheet()).is_empty());
    let g2 = p.clip(&p.open_sheet(), c2).unwrap();
    assert_eq!((g2.source_in, g2.duration), (0, 70));
    assert_eq!(g2.speed_at(g2.start + 10), 1.0);
    assert_eq!(g2.speed_at(g2.start + 40), 2.0);
    assert_eq!(g2.source_at(g2.start), 0);
    assert_eq!(g2.source_at(g2.end() - 1), 98);
}

#[test]
fn paste_keyed_speed_with_linked_audio_starting_before_video_keeps_sync() {
    let mut f = Fixture::new(&[(12.0, true), (12.0, true)]);
    let v1 = f.append("m1", 0, 100);
    f.ok(json!({
        "method": "edit.overwrite",
        "params": { "media": "m2", "at": "120f", "range": "20f..120f" }
    }));
    let v2 = f.editor.project().track(&f.sheet(), "V1").unwrap().clips[1].id;
    let a2 = f.editor.project().track(&f.sheet(), "A1").unwrap().clips[1].id;
    f.ok(json!({
        "method": "edit.move",
        "params": { "clips": [a2], "to": "100f", "alone": true }
    }));
    assert_eq!(f.editor.project().clip(&f.sheet(), a2).unwrap().start, 100);
    assert_eq!(f.editor.project().clip(&f.sheet(), v2).unwrap().start, 120);
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [v1], "param": "speed", "at": "50f" }
    }));
    f.ok(json!({
        "method": "speed.set",
        "params": { "clips": [v1], "at": "50f", "speed": 2.0, "ripple": false }
    }));
    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": {
            "clips": [v2],
            "from": v1,
            "attributes": ["speed"],
            "keyframes": "stretch",
            "ripple": true
        }
    }));
    let p = f.editor.project();
    assert!(vidcut_edit::validate::violations(p, &p.open_sheet()).is_empty());
    let gv = p.clip(&p.open_sheet(), v2).unwrap();
    let ga = p.clip(&p.open_sheet(), a2).unwrap();
    assert_eq!((gv.start, gv.duration), (120, 67));
    assert_eq!((ga.start, ga.duration), (100, 77));
    assert_eq!((gv.speed_at(153), gv.speed_at(154)), (1.0, 2.0));
    assert_eq!((ga.speed_at(153), ga.speed_at(154)), (1.0, 2.0));
}

#[test]
fn paste_with_key_timing_none_bakes_static_values_without_keyframes() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    let a = f.append("m1", 0, 100);
    let a1 = f.editor.project().track(&f.sheet(), "A1").unwrap().clips[0].id;
    let b = f.append("m2", 0, 100);
    f.ok(json!({
        "method": "clip.set",
        "params": { "clips": [a], "gain_db": -6.0 }
    }));
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [a], "param": "opacity", "at": "0f", "value": 0.4 }
    }));
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [a], "param": "opacity", "at": "50f", "value": 0.9 }
    }));
    f.ok(json!({
        "method": "keyframes.add_audio",
        "params": { "clips": [a1], "at": "0f" }
    }));
    f.ok(json!({
        "method": "keyframes.add_audio",
        "params": { "clips": [a1], "at": "50f" }
    }));
    f.ok(json!({
        "method": "clip.set",
        "params": { "clips": [a], "at": "50f", "gain_db": 3.0 }
    }));
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": [a], "param": "speed", "at": "50f" }
    }));
    f.ok(json!({
        "method": "speed.set",
        "params": { "clips": [a], "at": "0f", "speed": 1.5, "ripple": false }
    }));
    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": {
            "clips": [b],
            "from": a,
            "attributes": ["opacity", "volume", "speed"],
            "keyframes": "none"
        }
    }));
    let p = f.editor.project();
    let gb = p.clip(&p.open_sheet(), b).unwrap();
    let pic = gb.picture.as_ref().unwrap();
    assert_eq!(pic.opacity, Some(0.4));
    assert!(pic.opacity_keys.is_empty());
    let aud = p
        .track(&p.open_sheet(), "A1")
        .unwrap()
        .clips
        .at(1)
        .clip
        .audio
        .as_ref()
        .unwrap();
    assert_eq!(aud.gain_db, -6.0);
    assert!(aud.gain_keys.is_empty());
    assert_eq!(gb.constant_speed(), Some(1.5));
}

#[test]
fn paste_none_bakes_split_clip_comp_at_source_in_and_unshares_grade() {
    let mut f = Fixture::new(&[(10.0, false), (10.0, false)]);
    let _first = f.append("m1", 0, 100);
    f.ok(json!({ "method": "edit.split", "params": { "at": "30f" } }));
    let a = f.editor.project().track(&f.sheet(), "V1").unwrap().clips[1].id;
    let b = f.append("m2", 0, 60);

    let added = f.ok(json!({
        "method": "comp.add",
        "params": { "clip": a, "tool": "blur" }
    }));
    let xf = added.result["node"].as_str().unwrap().to_string();
    f.ok(json!({
        "method": "comp.set",
        "params": { "clip": a, "node": xf, "blend": 0.25 }
    }));
    f.ok(json!({
        "method": "comp.key",
        "params": { "clip": a, "node": xf, "frame": 0, "value": "blend" }
    }));
    f.ok(json!({
        "method": "comp.set",
        "params": { "clip": a, "node": xf, "frame": 20, "blend": 0.75 }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": [a], "node": 1, "gain": [1.4, 1.0, 1.0, 1.0] }
    }));
    f.ok(json!({
        "method": "grade.share",
        "params": { "clip": a, "node": 1 }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": [a], "node": 1, "locked": false }
    }));

    f.ok(json!({
        "method": "clip.paste_attributes",
        "params": {
            "clips": [b],
            "from": a,
            "attributes": ["composition", "grade"],
            "keyframes": "none"
        }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": [a], "node": 1, "gain": [0.7, 1.0, 1.0, 1.0] }
    }));

    let p = f.editor.project();
    assert!(vidcut_edit::validate::violations(p, &p.open_sheet()).is_empty());
    let gb = p
        .clip(&p.open_sheet(), b)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap();
    let node = gb.composition.as_ref().unwrap().node(&xf).unwrap();
    assert!(!node.has_keys());
    assert_eq!(
        node.read(vidcut_project::model::EffectValue::Blend)
            .map(|(v, _)| v),
        Some(0.25)
    );
    let grade = gb.grade.as_ref().unwrap();
    assert!(grade.nodes[0].shared.is_none());
    assert_eq!(grade.nodes[0].corrector_at(0.0).unwrap().gain[0], 1.4);
}

#[test]
fn global_register_fits_layers_and_clears_matte_and_shared_in_smaller_project() {
    let mut f1 = Fixture::new(&[(5.0, false), (5.0, false)]);
    let c1 = f1.append("m1", 0, 50);
    f1.ok(json!({
        "method": "project.set",
        "params": { "node_stack_layers": ["L1", "L2"] }
    }));
    f1.ok(json!({ "method": "grade.share", "params": { "clip": c1, "node": 1 } }));
    f1.ok(json!({
        "method": "grade.add",
        "params": { "clip": c1, "add": "matte", "matte": "m1" }
    }));
    f1.ok(json!({
        "method": "grade.add",
        "params": { "clip": c1, "layer": 2, "add": "serial", "node": 1 }
    }));
    let reg = vidcut_edit::registers::capture(
        f1.editor.project(),
        &f1.sheet(),
        c1,
        None,
        Some(vec![ClipAttribute::Grade]),
        PasteKeyTiming::Maintain,
        false,
        vidcut_commands::RegisterScope::Global,
        Some(1),
    )
    .unwrap();

    let mut f2 = Fixture::new(&[(5.0, false)]);
    let c2 = f2.append("m1", 0, 50);
    let mut p2 = f2.editor.project().clone();
    let src = vidcut_edit::ops::attributes::source(&reg.clips);
    let p2_sheet = &p2.open_sheet();
    paste_with_flags(
        &mut p2,
        p2_sheet,
        &src,
        std::slice::from_ref(&c2),
        &reg.attributes,
        PasteKeyTiming::Maintain,
        false,
        Some(&reg.flags),
    )
    .unwrap();

    assert!(vidcut_edit::validate::violations(&p2, &p2.open_sheet()).is_empty());
    let grade = p2
        .clip(&p2.open_sheet(), c2)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .grade
        .as_ref()
        .unwrap();
    assert!(grade.layers.is_empty());
    assert!(!grade.kept_layers.is_empty());
    assert!(grade.nodes[0].shared.is_none());
    assert!(grade.nodes[1].tool.matte().unwrap().media.is_none());
}

#[test]
fn empty_register_flags_clear_target_without_fallback_and_reject_invalid_flag() {
    let mut f = Fixture::new(&[(5.0, false), (5.0, false)]);
    let c1 = f.append("m1", 0, 40);
    let c2 = f.append("m2", 0, 40);
    let reg = vidcut_edit::registers::capture(
        f.editor.project(),
        &f.sheet(),
        c2,
        None,
        Some(vec![ClipAttribute::Flags]),
        PasteKeyTiming::Maintain,
        false,
        vidcut_commands::RegisterScope::Global,
        Some(1),
    )
    .unwrap();
    assert!(reg.flags.is_empty());
    assert!(reg.clips[0].clip.media().is_none());

    f.ok(json!({
        "method": "media.flags.add",
        "params": { "media": ["m1"], "color": "blue" }
    }));
    let mut p = f.editor.project().clone();
    let src = vidcut_edit::ops::attributes::source(&reg.clips);
    let p_sheet = &p.open_sheet();
    let err = paste_with_flags(
        &mut p,
        p_sheet,
        &src,
        std::slice::from_ref(&c1),
        &reg.attributes,
        PasteKeyTiming::Maintain,
        false,
        Some(&["Blue".into()]),
    )
    .unwrap_err();
    assert_eq!(err.code, vidcut_project::error::ErrorCode::InvalidEdit);
    assert_eq!(p.media(MediaId::new(1)).unwrap().flags, vec!["blue"]);

    let p_sheet = &p.open_sheet();
    paste_with_flags(
        &mut p,
        p_sheet,
        &src,
        &[c1],
        &reg.attributes,
        PasteKeyTiming::Maintain,
        false,
        Some(&reg.flags),
    )
    .unwrap();
    assert!(p.media(MediaId::new(1)).unwrap().flags.is_empty());
}

#[test]
fn capture_and_paste_retimed_clip_composition_preserves_opening_and_keyframes() {
    use vidcut_commands::RegisterScope::Global;
    use vidcut_project::effect_keys::Keyed;
    use vidcut_project::model::EffectValue::Blend;

    let mut f = Fixture::new(&[(8.0, false), (4.0, false)]);
    let a = f.append("m1", 30, 80);
    let b = f.append("m2", 0, 50);
    f.ok(json!({ "method": "speed.set", "params": { "clips": [a], "at": "0f", "speed": 2.0, "ripple": false } }));
    let xf = f
        .ok(json!({ "method": "comp.add", "params": { "clip": a, "tool": "blur" } }))
        .result["node"]
        .as_str()
        .unwrap()
        .to_string();
    f.ok(json!({ "method": "comp.set", "params": { "clip": a, "node": xf, "blend": 0.25 } }));
    f.ok(json!({ "method": "comp.key", "params": { "clip": a, "node": xf, "frame": 0, "value": "blend" } }));
    f.ok(json!({ "method": "comp.set", "params": { "clip": a, "node": xf, "frame": 10, "blend": 0.75 } }));
    let reg = vidcut_edit::registers::capture(
        f.editor.project(),
        &f.sheet(),
        a,
        None,
        Some(vec![ClipAttribute::Composition]),
        PasteKeyTiming::Maintain,
        false,
        Global,
        Some(1),
    )
    .unwrap();
    let src = source(&reg.clips);
    let mut p_keep = f.editor.project().clone();
    let p_keep_sheet = &p_keep.open_sheet();
    paste_with_flags(
        &mut p_keep,
        p_keep_sheet,
        &src,
        std::slice::from_ref(&b),
        &reg.attributes,
        PasteKeyTiming::Maintain,
        false,
        None,
    )
    .unwrap();
    let comp = p_keep
        .clip(&p_keep.open_sheet(), b)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap();
    let nk = comp.node(&xf).unwrap();
    assert_eq!(nk.value_at(Blend, comp.start as f64), 0.25);
    assert_eq!(nk.value_at(Blend, comp.start as f64 + 10.0), 0.75);

    let mut p_none = f.editor.project().clone();
    let p_none_sheet = &p_none.open_sheet();
    paste_with_flags(
        &mut p_none,
        p_none_sheet,
        &src,
        std::slice::from_ref(&b),
        &reg.attributes,
        PasteKeyTiming::None,
        false,
        None,
    )
    .unwrap();
    let nn = p_none
        .clip(&p_none.open_sheet(), b)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .composition
        .as_ref()
        .unwrap()
        .node(&xf)
        .unwrap();
    assert!(!nn.has_keys());
    assert_eq!(nn.read(Blend).map(|(v, _)| v), Some(0.25));
}
