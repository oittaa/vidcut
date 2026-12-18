use crate::test_support::{self, Fixture};
use serde_json::{Value, json};
use vidcut_project::{lookup, model};

fn fixture() -> Fixture {
    Fixture::new(&[(10.0, true), (4.0, true)])
}

fn req(f: &mut Fixture, method: &str, params: Value) -> Value {
    f.ok(json!({"method": method, "params": params})).result
}

fn made(r: &Value) -> Vec<(bool, i64, i64, i64)> {
    r["transitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            let n = |k: &str| t[k].as_i64().unwrap();
            (
                t["sound"].as_bool().unwrap(),
                n("cut"),
                n("before"),
                n("after"),
            )
        })
        .collect()
}

#[test]
fn a_dissolve_goes_on_the_nearest_edit_as_long_as_the_media_allow() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let r = req(&mut f, "edit.dissolve", json!({"at": 48}));
    assert_eq!(made(&r), [(false, 50, 10, 12), (true, 50, 10, 12)]);
}

#[test]
fn a_wipe_from_the_left_reads_back_as_that_wipe() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let wipe = json!({"type": "wipe", "angle": 90});
    req(
        &mut f,
        "edit.dissolve",
        json!({"at": 50, "transition": wipe}),
    );
    let p = f.editor.project();
    let t = test_support::track(p, &p.open_sheet(), "V1")
        .unwrap()
        .head
        .transitions
        .first();
    assert_eq!(
        t.and_then(vidcut_project::transitions::kind_of),
        Some(vidcut_project::model::PictureTransition::Wipe {
            wipe: vidcut_project::model::EdgeWipe {
                angle: 90,
                ..vidcut_project::model::EdgeWipe::PLAIN
            }
        })
    );
}

#[test]
fn a_red_dip_reads_back_as_that_dip() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let dip = json!({"type": "dip_to_color", "color": "#ff0000"});
    req(
        &mut f,
        "edit.dissolve",
        json!({"at": 50, "transition": dip}),
    );
    let p = f.editor.project();
    let t = test_support::track(p, &p.open_sheet(), "V1")
        .unwrap()
        .head
        .transitions
        .first();
    assert_eq!(
        t.and_then(vidcut_project::transitions::kind_of),
        Some(vidcut_project::model::PictureTransition::DipToColor { color: [255, 0, 0] })
    );
}

fn kinds_after_a_dissolve() -> Vec<Option<vidcut_project::model::PictureTransition>> {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(&mut f, "edit.dissolve", json!({"at": 50}));
    let p = f.editor.project();
    let mut all = Vec::new();
    for t in p.tracks(&p.open_sheet()) {
        all.extend(
            t.transitions
                .iter()
                .map(vidcut_project::transitions::kind_of),
        );
    }
    all
}

#[test]
fn a_cross_dissolve_reads_back_as_a_dissolve() {
    assert!(
        kinds_after_a_dissolve()
            .contains(&Some(vidcut_project::model::PictureTransition::Dissolve))
    );
}

#[test]
fn a_cross_fade_has_no_picture_type() {
    assert!(kinds_after_a_dissolve().contains(&None));
}

#[test]
fn a_centered_picture_transition_at_the_timeline_start_goes_after_it() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    let shape = lookup::transition::Shape::Length(20, model::Align::Center);
    let v1 = test_support::track_id(f.editor.project(), &f.sheet(), "V1").unwrap();
    assert_eq!(
        vidcut_edit::ops::dissolve_sides(f.editor.project(), &f.sheet(), v1, 0, shape),
        Some((0, 20))
    );
}

fn one_clip_on_v2(f: &mut Fixture) {
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    f.append("m1", 0, 50);
    f.ok(json!({"method": "edit.move", "params": {"clips": "c3", "to": "20f", "track": "V2"}}));
}

fn transitions(f: &Fixture, track: &str) -> usize {
    test_support::track(f.editor.project(), &f.sheet(), track)
        .unwrap()
        .transitions
        .len()
}

fn cuts(r: &Value) -> Vec<(bool, i64)> {
    made(r).iter().map(|m| (m.0, m.1)).collect()
}

#[test]
fn the_dissolve_button_takes_track_1s_edit_though_another_tracks_is_nearer() {
    let mut f = fixture();
    one_clip_on_v2(&mut f);
    let r = req(&mut f, "edit.dissolve", json!({"at": 68}));
    assert_eq!((made(&r)[0].1, transitions(&f, "V2")), (50, 0));
}

#[test]
fn the_cut_button_takes_track_1s_edit_though_another_tracks_is_nearer() {
    let mut f = fixture();
    one_clip_on_v2(&mut f);
    req(&mut f, "edit.dissolve", json!({"at": 48}));
    req(&mut f, "edit.dissolve", json!({"at": 70, "track": "V2"}));
    req(&mut f, "edit.remove_transition", json!({"at": 68}));
    assert_eq!(
        (transitions(&f, "V1"), transitions(&f, "V2") > 0),
        (0, true)
    );
}

#[test]
fn ctrl_t_with_a_clip_selected_dissolves_each_of_its_edges() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    f.append("m1", 100, 150);
    let r = req(&mut f, "edit.dissolve", json!({"at": 0, "clips": ["c3"]}));
    assert_eq!(
        cuts(&r),
        [(false, 50), (true, 50), (false, 100), (true, 100)]
    );
}

#[test]
fn ctrl_t_with_two_clips_selected_dissolves_the_edit_between_them_once() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let r = req(&mut f, "edit.dissolve", json!({"clips": ["c1", "c3"]}));
    assert_eq!(
        cuts(&r),
        [
            (false, 0),
            (true, 0),
            (false, 50),
            (true, 50),
            (false, 100),
            (true, 100)
        ]
    );
}

#[test]
fn ctrl_t_with_a_clip_selected_on_v2_dissolves_it_there() {
    let mut f = fixture();
    one_clip_on_v2(&mut f);
    let r = req(&mut f, "edit.dissolve", json!({"at": 55, "clips": ["c3"]}));
    assert_eq!(
        (cuts(&r), transitions(&f, "V1")),
        (vec![(false, 20), (true, 20), (false, 70), (true, 70)], 0)
    );
}

#[test]
fn dissolves_on_clips_take_no_track() {
    let mut f = fixture();
    one_clip_on_v2(&mut f);
    f.err(json!({"method": "edit.dissolve", "params": {"clips": ["c3"], "track": "V1"}}));
}

#[test]
fn a_dissolve_starting_on_a_clip_after_a_gap_fades_it_from_black() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m1", 50, 100);
    f.ok(json!({"method": "edit.delete", "params": {"clips": "c1", "lift": true}}));
    let r = req(&mut f, "edit.dissolve", json!({"at": 50, "align": "start"}));
    assert_eq!(made(&r), [(false, 50, 0, 25), (true, 50, 0, 25)]);
}

#[test]
fn an_edit_without_media_past_it_takes_no_dissolve() {
    let mut f = fixture();
    f.append("m1", 0, 250);
    f.append("m2", 0, 100);
    f.err(json!({"method": "edit.dissolve", "params": {"at": 250}}));
}

#[test]
fn the_cut_button_takes_the_edits_transitions_away() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(&mut f, "edit.dissolve", json!({"at": 50}));
    let r = req(&mut f, "edit.remove_transition", json!({"at": 52}));
    assert_eq!(r["removed"], json!(["t1", "t2"]));
}

#[test]
fn dissolves_go_on_all_edits_between_clips() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    f.append("m1", 100, 150);
    let r = req(
        &mut f,
        "edit.dissolve",
        json!({"all": true, "length": "4f", "sound": false}),
    );
    assert_eq!(made(&r), [(false, 50, 2, 2), (false, 100, 2, 2)]);
}

#[test]
fn a_dissolve_on_the_last_clips_end_fades_it_out_inside_it() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    let r = req(&mut f, "edit.dissolve", json!({"at": 50, "length": "10f"}));
    assert_eq!(made(&r), [(false, 50, 10, 0), (true, 50, 10, 0)]);
}

#[test]
fn a_dissolve_at_the_timeline_start_goes_inside_the_first_clip_though_it_has_media_before() {
    let mut f = fixture();
    f.append("m1", 20, 70);
    let r = req(&mut f, "edit.dissolve", json!({"at": 10}));
    assert_eq!(made(&r), [(false, 0, 0, 25), (true, 0, 0, 25)]);
}

#[test]
fn ctrl_t_on_a_clip_with_empty_track_around_it_dissolves_inside_its_edges() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m1", 100, 150);
    f.ok(json!({"method": "edit.move", "params": {"clips": "c3", "to": "20f", "track": "V2"}}));
    let r = req(
        &mut f,
        "edit.dissolve",
        json!({"clips": ["c3"], "sound": false}),
    );
    assert_eq!(made(&r), [(false, 20, 0, 25), (false, 70, 25, 0)]);
}

#[test]
fn a_dissolve_toward_the_empty_side_of_a_clips_end_is_refused() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    let e = f.err(json!({"method": "edit.dissolve", "params": {"at": 50, "align": "start"}}));
    assert_eq!(
        e.to_string(),
        "the edit has no clip on that side to dissolve"
    );
}

#[test]
fn dissolves_on_all_edits_stop_where_the_one_before_ends() {
    let mut f = fixture();
    f.append("m1", 0, 20);
    f.append("m1", 100, 120);
    f.append("m1", 200, 220);
    let r = req(
        &mut f,
        "edit.dissolve",
        json!({"all": true, "sound": false}),
    );
    assert_eq!(made(&r), [(false, 20, 13, 12), (false, 40, 8, 12)]);
}

#[test]
fn the_cut_button_takes_a_sound_fade_with_the_picture_left_alone() {
    let mut f = Fixture::new(&[(10.0, true), (4.0, true), (8.0, false)]);
    f.append("m1", 0, 50);
    f.append("m3", 0, 50);
    req(&mut f, "edit.dissolve", json!({"at": 50, "picture": false}));
    let r = req(
        &mut f,
        "edit.remove_transition",
        json!({"at": 50, "picture": false}),
    );
    assert_eq!(r["removed"], json!(["t1"]));
}

fn c2_compound() -> vidcut_project::model::Project {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let mut p = f.editor.project().clone();
    let inner = p.tracks(&p.open_sheet()).at(0).to_track();
    let cid = p.alloc_compound_id();
    let (fps, drop_frame) = (p.fps(), p.counts_drop_frame());
    p.compounds.push(vidcut_project::model::Compound {
        id: cid,
        name: "Compound Clip 1".into(),
        bin: String::new(),
        removed: false,
        sequence_id: "{test-c2-compound}".into(),
        frames: 100,
        sheet: vidcut_project::model::Sheet::new(fps, drop_frame, 0, vec![inner].into()),
        kept_otio: None,
        kept: None,
        multicam: false,
        multicam_audio: Default::default(),
    });
    p.tracks_mut(&p.open_sheet()).clip_mut(0, 1).source =
        vidcut_project::model::ClipSource::Timeline {
            id: cid,
            angle: None,
        };
    p
}

#[test]
fn a_compound_clips_edge_dissolves_with_its_hidden_frames() {
    let mut p = c2_compound();
    let v1 = test_support::track_id(&p, &p.open_sheet(), "V1").unwrap();
    let p_sheet = &p.open_sheet();
    let made = vidcut_edit::ops::dissolve(
        &mut p,
        p_sheet,
        v1,
        50,
        lookup::transition::Shape::Length(25, model::Align::Center),
        true,
        false,
        false,
        &vidcut_project::model::PictureTransition::Dissolve,
        None,
    )
    .unwrap();
    assert_eq!((made[0].before, made[0].after), (10, 12));
}

#[test]
fn a_dissolve_longer_than_both_clips_fills_both() {
    let mut f = Fixture::new(&[(60.0, true)]);
    f.append("m1", 100, 400);
    f.append("m1", 700, 1000);
    let r = req(
        &mut f,
        "edit.dissolve",
        json!({"at": 300, "length": "999f"}),
    );
    assert_eq!(made(&r), [(false, 300, 300, 300), (true, 300, 300, 300)]);
}

#[test]
fn a_dissolves_sides_are_each_shortened_to_their_own_media() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let r = req(
        &mut f,
        "edit.dissolve",
        json!({"at": 50, "before": "12f", "after": "17f", "sound": false}),
    );
    assert_eq!(made(&r), [(false, 50, 10, 17)]);
}

#[test]
fn a_dissolve_takes_its_sides_or_a_length_not_both() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    f.err(json!({"method": "edit.dissolve", "params": {"at": 50, "before": "5f", "after": "5f", "length": "10f"}}));
}

#[test]
fn a_dissolve_request_can_make_a_left_wipe() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(
        &mut f,
        "edit.dissolve",
        json!({"at": 50, "transition": {"type": "wipe", "angle": 90}}),
    );
    let p = f.editor.project();
    let t = test_support::track(p, &p.open_sheet(), "V1")
        .unwrap()
        .head
        .transitions
        .first()
        .unwrap();
    assert_eq!(
        vidcut_project::transitions::wipe_of(t).map(|w| w.angle),
        Some(90)
    );
}

#[test]
fn a_transition_request_turns_a_dissolve_into_a_left_wipe() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(&mut f, "edit.dissolve", json!({"at": 50, "sound": false}));
    let (before, after) = {
        let p = f.editor.project();
        let t = &test_support::track(p, &p.open_sheet(), "V1")
            .unwrap()
            .transitions[0];
        (t.before, t.after)
    };
    req(
        &mut f,
        "edit.transition",
        json!({"at": 50, "transition": {"type": "wipe", "angle": 90}}),
    );
    let p = f.editor.project();
    let t = &test_support::track(p, &p.open_sheet(), "V1")
        .unwrap()
        .transitions[0];
    assert_eq!(
        (
            t.before,
            t.after,
            vidcut_project::transitions::wipe_of(t).map(|w| w.angle)
        ),
        (before, after, Some(90))
    );
}

#[test]
fn a_transition_request_turns_a_wipe_into_a_dissolve() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(
        &mut f,
        "edit.dissolve",
        json!({"at": 50, "sound": false, "transition": {"type": "wipe", "angle": -90}}),
    );
    let (before, after) = {
        let p = f.editor.project();
        let t = &test_support::track(p, &p.open_sheet(), "V1")
            .unwrap()
            .transitions[0];
        (t.before, t.after)
    };
    req(
        &mut f,
        "edit.transition",
        json!({"at": 50, "transition": {"type": "dissolve"}}),
    );
    let p = f.editor.project();
    let t = &test_support::track(p, &p.open_sheet(), "V1")
        .unwrap()
        .transitions[0];
    assert_eq!(
        (
            t.before,
            t.after,
            vidcut_project::transitions::dissolves(t),
            vidcut_project::transitions::wipe_of(t)
        ),
        (before, after, true, None)
    );
}

#[test]
fn a_sound_dissolve_at_an_l_cut_has_the_frames_of_the_moved_sound() {
    let mut f = crate::test_support::Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 40, 90);
    f.append("m1", 0, 40);
    let roll = serde_json::json!({"clip": a, "edge": "tail", "by": 10});
    f.ok(serde_json::json!({"method": "edit.audio_roll", "params": roll}));
    let at = serde_json::json!({"at": "60f", "picture": false});
    f.ok(serde_json::json!({"method": "edit.dissolve", "params": at}));
    let t = &test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .transitions;
    assert_eq!((t.len(), t[0].before, t[0].after), (1, 10, 0));
}

#[test]
fn an_audio_dissolve_puts_the_chosen_cross_fade_on_an_audio_track() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    let r = req(
        &mut f,
        "edit.dissolve",
        json!({
            "at": 50,
            "track": "A1",
            "picture": false,
            "sound": true,
            "audio_transition": {"type": "cross_fade", "curve": "minus_3_db"}
        }),
    );
    assert_eq!(made(&r), [(true, 50, 10, 12)]);
    let p = f.editor.project();
    assert!(
        test_support::track(p, &p.open_sheet(), "V1")
            .unwrap()
            .transitions
            .is_empty()
    );
    let t = &test_support::track(p, &p.open_sheet(), "A1")
        .unwrap()
        .transitions[0];
    assert_eq!(
        vidcut_project::transitions::audio_kind_of(t),
        Some(vidcut_project::model::AudioTransition::cross_fade(
            vidcut_project::model::FadeGain::Minus3Db
        ))
    );
}

#[test]
fn edit_transition_changes_an_audio_cross_fade_and_keeps_its_length() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(
        &mut f,
        "edit.dissolve",
        json!({"at": 50, "track": "A1", "picture": false, "sound": true}),
    );
    let (before, after) = {
        let t = &test_support::track(f.editor.project(), &f.sheet(), "A1")
            .unwrap()
            .transitions[0];
        (t.before, t.after)
    };
    req(
        &mut f,
        "edit.transition",
        json!({
            "at": 50,
            "audio_transition": {
                "type": "cross_fade",
                "curve": "plus_3_db",
                "fade_in": "zero_db",
                "fade_out": "minus_3_db"
            }
        }),
    );
    let t = &test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .transitions[0];
    assert_eq!((t.before, t.after), (before, after));
    assert_eq!(
        vidcut_project::transitions::cross_fade_curves(t),
        Some((
            vidcut_project::fades::Curve::Minus3Db,
            vidcut_project::fades::Curve::ZeroDb
        ))
    );
}

#[test]
fn edit_transition_refuses_audio_transition_on_video_and_refuses_both() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(&mut f, "edit.dissolve", json!({"at": 50}));
    f.err(json!({
        "method": "edit.transition",
        "params": {
            "at": 50,
            "track": "V1",
            "audio_transition": {"type": "cross_fade", "curve": "zero_db"}
        }
    }));
    f.err(json!({
        "method": "edit.transition",
        "params": {
            "at": 50,
            "transition": {"type": "dissolve"},
            "audio_transition": {"type": "cross_fade", "curve": "zero_db"}
        }
    }));
}

#[test]
fn resizing_or_realigning_paired_video_transition_preserves_custom_audio_cross_fade() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(&mut f, "edit.dissolve", json!({"at": 50, "length": "12f"}));
    req(
        &mut f,
        "edit.transition",
        json!({
            "at": 50,
            "track": "A1",
            "audio_transition": {
                "type": "cross_fade",
                "curve": "plus_3_db",
                "fade_in": "zero_db",
                "fade_out": "minus_3_db"
            }
        }),
    );
    req(
        &mut f,
        "edit.dissolve",
        json!({
            "at": 50,
            "track": "V1",
            "before": "8f",
            "after": "8f",
            "sound": true,
            "transition": {"type": "dissolve"}
        }),
    );
    let a1 = &test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .transitions[0];
    assert_eq!((a1.before, a1.after), (8, 8));
    assert_eq!(
        vidcut_project::transitions::cross_fade_curves(a1),
        Some((
            vidcut_project::fades::Curve::Minus3Db,
            vidcut_project::fades::Curve::ZeroDb
        ))
    );
    req(
        &mut f,
        "edit.dissolve",
        json!({
            "at": 50,
            "track": "V1",
            "length": "10f",
            "align": "start",
            "sound": true,
            "transition": {"type": "dissolve"}
        }),
    );
    let a1 = &test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .transitions[0];
    assert_eq!((a1.before, a1.after), (0, 10));
    assert_eq!(
        vidcut_project::transitions::cross_fade_curves(a1),
        Some((
            vidcut_project::fades::Curve::Minus3Db,
            vidcut_project::fades::Curve::ZeroDb
        ))
    );
}

#[test]
fn locked_tracks_refuse_transition_edits_and_paired_dissolve_skips_locked_audio() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    req(&mut f, "edit.dissolve", json!({"at": 50, "length": "12f"}));
    req(&mut f, "track.set", json!({"track": "A1", "locked": true}));
    f.err(json!({
        "method": "edit.dissolve",
        "params": {"at": 50, "track": "A1", "picture": false, "sound": true, "length": "8f"}
    }));
    f.err(json!({
        "method": "edit.transition",
        "params": {
            "at": 50,
            "track": "A1",
            "audio_transition": {"type": "cross_fade", "curve": "zero_db"}
        }
    }));
    f.err(json!({
        "method": "edit.remove_transition",
        "params": {"at": 50, "track": "A1"}
    }));
    req(
        &mut f,
        "edit.dissolve",
        json!({"at": 50, "track": "V1", "length": "8f", "sound": true}),
    );
    let v1 = &test_support::track(f.editor.project(), &f.sheet(), "V1")
        .unwrap()
        .transitions[0];
    let a1 = &test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .transitions[0];
    assert_eq!((v1.before, v1.after), (4, 4));
    assert_eq!((a1.before, a1.after), (6, 6));
}
