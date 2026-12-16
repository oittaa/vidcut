use crate::test_support::Fixture;
use serde_json::{Value, json};
use vidcut_project::model::ClipId;

fn req(f: &mut Fixture, method: &str, params: Value) {
    f.ok(json!({"method": method, "params": params}));
}

fn audio_id(f: &Fixture, index: usize) -> ClipId {
    f.editor.project().track(&f.sheet(), "A1").unwrap().clips[index].id
}

#[test]
fn split_at_elastic_wave_off_keeps_sound_and_restores_mode() {
    let mut f = Fixture::new(&[(6.0, true)]);
    let v = f.append("m1", 0, 150);
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": [v], "param": "speed", "at": "120f"}),
    );
    req(
        &mut f,
        "speed.set",
        json!({"clips": [v], "at": "0f", "speed": 2.0}),
    );
    req(
        &mut f,
        "speed.set",
        json!({"clips": [v], "at": "60f", "speed": 0.5}),
    );
    let a = audio_id(&f, 0);
    req(
        &mut f,
        "clip.set",
        json!({"clips": [a], "elastic_wave": "off"}),
    );
    req(
        &mut f,
        "edit.split",
        json!({"clips": [a], "at": "130f", "alone": true}),
    );
    let r_id = audio_id(&f, 1);
    let r = f.editor.project().clip(&f.sheet(), r_id).unwrap();
    assert_eq!((r.start, r.duration, r.source_in), (130, 20, 130));
    assert_eq!(r.heard().sound_at(130.0), 130.0);
    req(
        &mut f,
        "clip.set",
        json!({"clips": [r_id], "elastic_wave": "voice"}),
    );
    let r = f.editor.project().clip(&f.sheet(), r_id).unwrap();
    assert_eq!((r.source_in, r.duration), (130, 40));
    assert!((r.sound_at(130.0) - 130.0).abs() < 1e-6);
    assert!((r.sound_at(170.0) - 150.0).abs() < 1e-6);
}

#[test]
fn head_trim_left_at_elastic_wave_off_keeps_bounds_and_restores_mode() {
    let mut f = Fixture::new(&[(24.0, true)]);
    req(
        &mut f,
        "edit.overwrite",
        json!({"media": "m1", "at": "100f", "range": "100f..250f"}),
    );
    let v = f.editor.project().track(&f.sheet(), "V1").unwrap().clips[0].id;
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": [v], "param": "speed", "at": "160f"}),
    );
    req(
        &mut f,
        "speed.move",
        json!({"clips": [v], "at": "160f", "to": "130f"}),
    );
    let a = audio_id(&f, 0);
    req(
        &mut f,
        "clip.set",
        json!({"clips": [a], "elastic_wave": "off"}),
    );
    req(
        &mut f,
        "edit.trim",
        json!({"clip": a, "edge": "head", "by": "-60f", "alone": true}),
    );
    let c = f.editor.project().clip(&f.sheet(), a).unwrap();
    assert_eq!((c.start, c.duration, c.source_in), (40, 210, 40));
    assert_eq!(c.heard().sound_at(40.0), 40.0);
    req(
        &mut f,
        "clip.set",
        json!({"clips": [a], "elastic_wave": "voice"}),
    );
    let c = f.editor.project().clip(&f.sheet(), a).unwrap();
    assert_eq!((c.source_in, c.duration), (40, 130));
    assert!((c.sound_at(40.0) - 40.0).abs() < 1e-6);
    assert!((c.sound_at(170.0) - 250.0).abs() < 1e-6);
}

#[test]
fn speed_move_on_linked_split_clip_at_off_keeps_audio_source() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let v = f.append("m1", 0, 120);
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": [v], "param": "speed", "at": "60f"}),
    );
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": [v], "param": "speed", "at": "110f"}),
    );
    req(
        &mut f,
        "speed.move",
        json!({"clips": [v], "at": "60f", "to": "80f"}),
    );
    let a = audio_id(&f, 0);
    req(
        &mut f,
        "clip.set",
        json!({"clips": [a], "elastic_wave": "off"}),
    );
    req(&mut f, "edit.split", json!({"clips": [v, a], "at": "100f"}));
    let v_right = f.editor.project().track(&f.sheet(), "V1").unwrap().clips[1].id;
    let a_right = audio_id(&f, 1);
    let r = f.editor.project().clip(&f.sheet(), a_right).unwrap();
    assert_eq!(r.source_in, 100);
    assert_eq!(r.heard().sound_at(100.0), 100.0);
    req(
        &mut f,
        "speed.move",
        json!({"clips": [v_right], "at": "110f", "to": "105f"}),
    );
    let r = f.editor.project().clip(&f.sheet(), a_right).unwrap();
    assert_eq!(r.source_in, 100);
    assert_eq!(r.heard().sound_at(100.0), 100.0);
}

#[test]
fn rate_stretch_tail_doubles_duration_and_halves_speed() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let v = f.append("m1", 0, 100);
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v, "edge": "tail", "to": "200f", "ripple": false}),
    );
    let c = f.editor.project().clip(&f.sheet(), v).unwrap();
    assert_eq!((c.start, c.duration), (0, 200));
    assert!((c.constant_speed().unwrap() - 0.5).abs() < 1e-6);
}

#[test]
fn rate_stretch_head_overwrite_shifts_start_and_keeps_end() {
    let mut f = Fixture::new(&[(10.0, false)]);
    req(
        &mut f,
        "edit.overwrite",
        json!({"media": "m1", "at": "100f", "range": "0f..100f"}),
    );
    let v = f.editor.project().track(&f.sheet(), "V1").unwrap().clips[0].id;
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v, "edge": "head", "to": "50f", "ripple": false}),
    );
    let c = f.editor.project().clip(&f.sheet(), v).unwrap();
    assert_eq!((c.start, c.end(), c.duration), (50, 200, 150));
    assert!((c.constant_speed().unwrap() - (100.0 / 150.0)).abs() < 1e-6);
}

#[test]
fn rate_stretch_ripple_pushes_following_clip() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append("m1", 0, 100);
    let c2 = f.append("m1", 100, 150);
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": c1, "edge": "tail", "to": "150f", "ripple": true}),
    );
    let p = f.editor.project();
    assert_eq!(p.clip(&p.open_sheet(), c1).unwrap().duration, 150);
    let second = p.clip(&p.open_sheet(), c2).unwrap();
    assert_eq!((second.start, second.end()), (150, 200));
}

#[test]
fn rate_stretch_rejects_still_and_locked_track() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let v = f.append("m1", 0, 100);
    f.ok(json!({"method": "track.set", "params": {"track": "V1", "locked": true}}));
    f.err(json!({
        "method": "edit.rate_stretch",
        "params": {"clip": v, "edge": "tail", "to": "150f", "ripple": false}
    }));

    let mut still = Fixture::new(&[]);
    still.env = still.env.with(
        "/media/still.png",
        crate::test_support::still_info(640, 360),
    );
    still.ok(json!({"method": "media.add", "params": {"paths": ["/media/still.png"]}}));
    still.ok(json!({"method": "edit.overwrite", "params": {"media": "m1", "at": "0f"}}));
    let sid = still
        .editor
        .project()
        .track(&still.sheet(), "V1")
        .unwrap()
        .clips[0]
        .id;
    still.err(json!({
        "method": "edit.rate_stretch",
        "params": {"clip": sid, "edge": "tail", "to": "200f"}
    }));
}

#[test]
fn rate_stretch_maintain_and_stretch_keyframes_on_retimed_clip() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let v = f.append("m1", 50, 150);
    let a = audio_id(&f, 0);
    req(
        &mut f,
        "edit.change_speed",
        json!({"clips": [v], "speed": 2.0, "ripple": true}),
    );
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": [v], "param": "zoom", "at": "25f", "value": 1.5}),
    );
    req(
        &mut f,
        "keyframes.add",
        json!({"clips": [a], "param": "volume", "at": "25f", "value": -6.0}),
    );
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v, "edge": "tail", "to": "100f", "ripple": false, "keyframes": "maintain"}),
    );
    let p = f.editor.project();
    let scale = &p
        .clip(&p.open_sheet(), v)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap()
        .zoom_keys;
    let vol = &p
        .clip(&p.open_sheet(), a)
        .unwrap()
        .clip
        .audio
        .as_ref()
        .unwrap()
        .gain_keys;
    assert!((p.clip(&p.open_sheet(), v).unwrap().key_time(scale[0].frame) - 25.0).abs() < 1e-6);
    assert!((p.clip(&p.open_sheet(), a).unwrap().key_time(vol[0].frame) - 25.0).abs() < 1e-6);
    f.ok(json!({"method": "history.undo"}));
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v, "edge": "tail", "to": "100f", "ripple": false, "keyframes": "stretch"}),
    );
    let p = f.editor.project();
    let vc = p.clip(&p.open_sheet(), v).unwrap();
    let ac = p.clip(&p.open_sheet(), a).unwrap();
    assert!((vc.key_time(vc.picture.as_ref().unwrap().zoom_keys[0].frame) - 50.0).abs() < 1e-6);
    assert!((ac.key_time(ac.audio.as_ref().unwrap().gain_keys[0].frame) - 50.0).abs() < 1e-6);
}

#[test]
fn rate_stretch_across_ripples_even_when_ripple_setting_is_off() {
    let mut f = Fixture::new(&[(10.0, false)]);
    f.ok(json!({"method": "project.set", "params": {"ripple_on": false}}));
    let c1 = f.append("m1", 0, 100);
    let c2 = f.append("m1", 100, 150);
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": c1, "edge": "tail", "to": "150f", "across": true}),
    );
    assert_eq!(f.editor.project().clip(&f.sheet(), c2).unwrap().start, 150);
}

#[test]
fn rate_stretch_head_ripple_at_zero_alone_and_linked_lj_cut() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let v = f.append("m1", 0, 100);
    let a = audio_id(&f, 0);
    f.append("m1", 100, 150);
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v, "edge": "head", "to": "-50f", "ripple": true, "alone": true}),
    );
    let p = f.editor.project();
    assert_eq!(
        (
            p.clip(&p.open_sheet(), v).unwrap().start,
            p.clip(&p.open_sheet(), v).unwrap().duration
        ),
        (0, 150)
    );
    assert_eq!(p.clip(&p.open_sheet(), a).unwrap().duration, 100);
    f.ok(json!({"method": "history.undo"}));
    req(
        &mut f,
        "edit.move",
        json!({"clips": [v], "to": "20f", "mode": "overwrite", "alone": false}),
    );
    req(
        &mut f,
        "edit.move",
        json!({"clips": [a], "to": "5f", "mode": "overwrite", "alone": true}),
    );
    req(
        &mut f,
        "edit.trim",
        json!({"clip": a, "edge": "tail", "by": "-20f", "ripple": false, "alone": true}),
    );
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v, "edge": "head", "to": "0f", "ripple": false}),
    );
    let p = f.editor.project();
    assert!(p.clip(&p.open_sheet(), a).unwrap().start >= 0);
    let vs = p
        .clip(&p.open_sheet(), v)
        .unwrap()
        .constant_speed()
        .unwrap();
    let aus = p
        .clip(&p.open_sheet(), a)
        .unwrap()
        .constant_speed()
        .unwrap();
    assert!((vs - aus).abs() < 0.02);
}

#[test]
fn rate_stretch_ripple_j_cut_preserves_linked_audio() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let v = f.append("m1", 0, 100);
    let a = audio_id(&f, 0);
    f.append("m1", 100, 200);
    let a2 = audio_id(&f, 1);
    req(
        &mut f,
        "edit.trim",
        json!({"clip": a, "edge": "head", "by": "60f", "ripple": false, "alone": true}),
    );
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v, "edge": "tail", "to": "80f", "ripple": true}),
    );
    let p = f.editor.project();
    let vc = p.clip(&p.open_sheet(), v).unwrap();
    let ac = p.clip(&p.open_sheet(), a).unwrap();
    let a2c = p.clip(&p.open_sheet(), a2).unwrap();
    assert_eq!((vc.start, vc.duration), (0, 80));
    assert_eq!((ac.start, ac.duration), (48, 32));
    assert_eq!((a2c.start, a2c.duration), (80, 100));
}

#[test]
fn rate_stretch_ripple_l_cut_extend_shifts_downstream_audio() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let v = f.append("m1", 0, 100);
    let a = audio_id(&f, 0);
    let f2 = f.append("m1", 100, 180);
    let a2 = audio_id(&f, 1);
    req(
        &mut f,
        "edit.move",
        json!({"clips": [a2], "to": "120f", "mode": "overwrite", "alone": true}),
    );
    req(
        &mut f,
        "edit.trim",
        json!({"clip": a, "edge": "tail", "by": "20f", "ripple": false, "alone": true}),
    );
    assert_eq!(f.editor.project().clip(&f.sheet(), f2).unwrap().start, 100);
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v, "edge": "tail", "to": "150f", "ripple": true}),
    );
    let p = f.editor.project();
    let vc = p.clip(&p.open_sheet(), v).unwrap();
    let ac = p.clip(&p.open_sheet(), a).unwrap();
    let f2c = p.clip(&p.open_sheet(), f2).unwrap();
    let a2c = p.clip(&p.open_sheet(), a2).unwrap();
    assert_eq!((vc.start, vc.duration), (0, 150));
    assert_eq!((f2c.start, f2c.duration), (150, 80));
    assert_eq!((ac.start, ac.duration), (0, 170));
    assert_eq!((a2c.start, a2c.duration), (170, 80));
}

#[test]
fn rate_stretch_ripple_across_zero_delta_partner_keeps_duration() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let v = f.append("m1", 0, 100);
    let a = audio_id(&f, 0);
    req(
        &mut f,
        "edit.trim",
        json!({"clip": a, "edge": "tail", "by": "-60f", "ripple": false, "alone": true}),
    );
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v, "edge": "tail", "to": "101f", "across": true}),
    );
    let p = f.editor.project();
    let vc = p.clip(&p.open_sheet(), v).unwrap();
    let ac = p.clip(&p.open_sheet(), a).unwrap();
    assert_eq!((vc.start, vc.duration), (0, 101));
    assert_eq!((ac.start, ac.duration), (0, 40));
    assert_eq!(ac.constant_speed(), vc.constant_speed());
}

#[test]
fn rate_stretch_linked_title_and_audio_keeps_title_and_stretches_audio() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    let v1 = f.append("m1", 0, 100);
    let a1 = audio_id(&f, 0);
    let a2 = f.append("m2", 0, 100);
    let a2_aud = audio_id(&f, 1);
    req(&mut f, "clip.unlink", json!({"clips": [v1]}));
    req(
        &mut f,
        "titles.add",
        json!({"text": "Title", "at": "0f", "duration": "100f", "track": "V2"}),
    );
    let t = f.editor.project().track(&f.sheet(), "V2").unwrap().clips[0].id;
    req(&mut f, "clip.link", json!({"clips": [a1, t]}));
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": a1, "edge": "tail", "to": "150f", "across": true}),
    );
    let p = f.editor.project();
    assert_eq!(
        (
            p.clip(&p.open_sheet(), a1).unwrap().start,
            p.clip(&p.open_sheet(), a1).unwrap().duration
        ),
        (0, 150)
    );
    assert_eq!(
        (
            p.clip(&p.open_sheet(), t).unwrap().start,
            p.clip(&p.open_sheet(), t).unwrap().duration
        ),
        (0, 100)
    );
    assert_eq!(p.clip(&p.open_sheet(), a2_aud).unwrap().start, 150);

    req(&mut f, "history.undo", json!({}));
    req(&mut f, "clip.link", json!({"clips": [v1, a1, t]}));
    req(
        &mut f,
        "edit.trim",
        json!({"clip": t, "edge": "tail", "by": "-70f", "ripple": false, "alone": true}),
    );
    req(
        &mut f,
        "edit.rate_stretch",
        json!({"clip": v1, "edge": "tail", "to": "150f", "ripple": true}),
    );
    let p = f.editor.project();
    assert_eq!(
        (
            p.clip(&p.open_sheet(), v1).unwrap().start,
            p.clip(&p.open_sheet(), v1).unwrap().duration
        ),
        (0, 150)
    );
    assert_eq!(
        (
            p.clip(&p.open_sheet(), a1).unwrap().start,
            p.clip(&p.open_sheet(), a1).unwrap().duration
        ),
        (0, 150)
    );
    assert_eq!(
        (
            p.clip(&p.open_sheet(), t).unwrap().start,
            p.clip(&p.open_sheet(), t).unwrap().duration
        ),
        (0, 30)
    );
    assert_eq!(p.clip(&p.open_sheet(), a2).unwrap().start, 150);
    assert_eq!(p.clip(&p.open_sheet(), a2_aud).unwrap().start, 150);
}
