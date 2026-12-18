use crate::test_support::{Fixture, track};
use serde::Deserialize;
use serde_json::{Value, json};
use vidcut_project::model::ClipId;
use vidcut_project::model::TimelineId;

fn req(method: &str, params: Value) -> Value {
    json!({"method": method, "params": params})
}

fn nest(f: &mut Fixture, ids: &[ClipId]) -> Vec<ClipId> {
    let r = f.ok(req("edit.compound", json!({"clips": ids})));
    serde_json::from_value(r.result["clips"].clone()).unwrap()
}

fn l_cut(f: &mut Fixture, id: ClipId, by: i64) {
    f.ok(req(
        "edit.audio_roll",
        json!({"clip": id, "edge": "tail", "by": by}),
    ));
}

#[test]
fn a_decompose_ends_an_l_cut_at_the_trimmed_end_of_the_compound_clip() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    l_cut(&mut f, a, 10);
    let hosts = nest(&mut f, &[a]);
    let trim = json!({"clip": hosts[0], "edge": "tail", "to": "55f", "ripple": false});
    f.ok(req("edit.trim", trim));
    f.append("m1", 0, 15);
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    let range = f.sound(a);
    assert_eq!(range, Some((0, 55)));
}

#[test]
fn a_decompose_keeps_an_l_cut_longer_than_the_first_clip_back() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let short = f.append("m1", 50, 55);
    let long = f.append("m1", 55, 100);
    let hosts = nest(&mut f, &[short, long]);
    l_cut(&mut f, a, 10);
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    let range = f.sound(a);
    assert_eq!(range, Some((0, 60)));
}

#[test]
fn a_decompose_between_an_l_cut_and_a_j_cut_that_meet_keeps_both() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let short = f.append("m1", 50, 58);
    let c = f.append("m1", 58, 98);
    let hosts = nest(&mut f, &[short]);
    l_cut(&mut f, a, 5);
    let j_cut = json!({"clip": c, "edge": "head", "by": -3});
    f.ok(req("edit.audio_roll", j_cut));
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    let range = |id: ClipId| f.sound(id);
    assert_eq!(
        [range(a), range(short), range(c)],
        [Some((0, 55)), Some((55, 56)), Some((56, 98))]
    );
}

#[test]
fn a_media_replace_takes_the_sound_of_the_compound_clip() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    nest(&mut f, &[a]);
    let replace = json!({"media": "m1", "range": "0f..10f", "at": 5});
    f.ok(req("edit.ripple_overwrite", replace));
    let a1 = f.track("A1");
    assert_eq!(a1.len(), 1);
    assert_eq!(a1[0].0.to_string(), "c6");
    assert_eq!(a1, vec![crate::test_support::row(a1[0].0, 0, 10, 0)]);
}

#[test]
fn a_new_compound_clip_leaves_a_clip_on_a_locked_track_out_whole() {
    let mut f = Fixture::new(&[(8.0, false)]);
    let a = f.append("m1", 0, 100);
    f.ok(req("track.add", json!({"kind": "video"})));
    let b = f.append_on("m1", "V2", 0, 150);
    f.ok(req("track.set", json!({"track": "V2", "locked": true})));
    let hosts = nest(&mut f, &[a, b]);
    assert_eq!(
        (f.v1(), f.track("V2")),
        (
            vec![crate::test_support::row(hosts[0], 0, 100, 0)],
            vec![crate::test_support::row(b, 0, 150, 0)]
        )
    );
}

#[test]
fn a_new_compound_clip_of_only_locked_clips_is_refused() {
    let mut f = Fixture::new(&[(8.0, false)]);
    let a = f.append("m1", 0, 100);
    f.ok(req("track.set", json!({"track": "V1", "locked": true})));
    let e = f.err(req("edit.compound", json!({"clips": [a]})));
    assert_eq!(e.message, "the clips are on locked tracks");
}

#[test]
fn a_decompose_keeps_the_l_cut_of_the_clip_before_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m1", 50, 100);
    let hosts = nest(&mut f, &[b]);
    l_cut(&mut f, a, 10);
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    let ranges = (f.sound(a), f.sound(b));
    assert_eq!(ranges, (Some((0, 60)), Some((60, 100))));
}

#[test]
fn a_range_cuts_each_track_at_the_marks_and_nests_what_is_between() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 60);
    let upper = f.append("m1", 0, 60);
    let moved = json!({"clips": [upper], "to": 0, "mode": "overwrite", "track": "V2"});
    f.ok(req("edit.move", moved));
    f.ok(req("edit.compound_range", json!({"range": "10f..40f"})));
    let host = track(f.editor.project(), &f.sheet(), "V1")
        .unwrap()
        .clips
        .at(1)
        .cloned();
    assert_eq!((host.start, host.duration), (10, 30));
    assert_eq!(f.track("V2").len(), 2);
}

#[test]
fn a_range_leaves_a_clip_on_a_locked_track_out_whole() {
    let mut f = Fixture::new(&[(8.0, false)]);
    f.append("m1", 0, 150);
    f.ok(req("track.add", json!({"kind": "video"})));
    let b = f.append_on("m1", "V2", 0, 140);
    f.ok(req("track.set", json!({"track": "V2", "locked": true})));
    f.ok(req("edit.compound_range", json!({"range": "70f..121f"})));
    let host = track(f.editor.project(), &f.sheet(), "V1")
        .unwrap()
        .clips
        .at(1)
        .cloned();
    assert_eq!(
        ((host.start, host.duration), f.track("V2")),
        ((70, 51), vec![crate::test_support::row(b, 0, 140, 0)])
    );
}

#[test]
fn a_range_of_only_locked_clips_is_refused() {
    let mut f = Fixture::new(&[(8.0, false)]);
    f.append("m1", 0, 150);
    f.ok(req("track.set", json!({"track": "V1", "locked": true})));
    let e = f.err(req("edit.compound_range", json!({"range": "70f..121f"})));
    assert_eq!(
        e.message,
        "the clips between In and Out are on locked tracks"
    );
}

#[test]
fn create_compound_clip_leaves_the_timeline_and_fills_the_pool() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 60);
    let before = f.editor.project().tracks(&f.sheet()).clone();
    f.ok(req("media.compound", json!({"range": "10f..40f"})));
    assert_eq!(f.editor.project().tracks(&f.sheet()), &before);
    assert_eq!(f.editor.project().compounds[0].frames, 30);
}

#[test]
fn a_replace_by_a_pooled_compound_clip_leaves_the_clip_above_where_it_is() {
    let mut f = Fixture::new(&[(8.0, true)]);
    let _ = f.append("m1", 0, 40);
    let _ = f.append("m1", 0, 40);
    let _ = f.append("m1", 0, 30);
    let above = f.append("m1", 0, 20);
    let moved = json!({"clips": [above], "to": 50, "mode": "overwrite", "track": "V2"});
    f.ok(req("edit.move", moved));
    f.ok(req("media.compound", json!({"range": "0f..12f"})));
    let id = f.editor.project().compounds[0].id;
    let place = json!({"compound": id, "at": "45f", "use_marks": false});
    f.ok(req("edit.ripple_overwrite", place));
    assert_eq!(
        f.editor.project().clip(&f.sheet(), above).unwrap().start,
        50
    );
}

#[test]
fn a_pooled_compound_clip_inserts_at_an_edit_and_moves_the_clips_after_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let _ = f.append("m1", 0, 30);
    let after = f.append("m1", 30, 60);
    f.ok(req("media.compound", json!({"range": "0f..12f"})));
    let id = f.editor.project().compounds[0].id;
    let place = json!({"compound": id, "at": "30f"});
    f.ok(req("edit.insert", place));
    assert_eq!(
        f.editor.project().clip(&f.sheet(), after).unwrap().start,
        42
    );
}

#[test]
fn a_longer_speed_edit_moves_the_sound_of_the_next_compound_clip() {
    let mut f = Fixture::new(&[(8.0, true)]);
    let a = f.append("m1", 0, 60);
    let b = f.append("m1", 60, 100);
    let first = nest(&mut f, &[a]);
    let second = nest(&mut f, &[b]);
    let slower = json!({"clips": [first[0]], "speed": 0.5});
    f.ok(req("edit.change_speed", slower));
    let start = |id: ClipId| f.editor.project().clip(&f.sheet(), id).map(|c| c.start);
    assert_eq!((start(second[0]), start(second[1])), (Some(120), Some(120)));
}

#[test]
fn a_speed_keyframe_goes_on_both_blocks_of_a_compound_clip() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 60);
    let parts = nest(&mut f, &[a]);
    let key = json!({"clips": [parts[0]], "param": "speed", "at": "30f"});
    f.ok(req("keyframes.add", key));
    let sections = |id: ClipId| {
        let c = f
            .editor
            .project()
            .clip(&f.sheet(), id)
            .unwrap()
            .clip
            .clone();
        c.speed.map(|s| s.sections.len())
    };
    assert_eq!((sections(parts[0]), sections(parts[1])), (Some(2), Some(2)));
}

#[test]
fn a_pooled_compound_clip_lands_on_v1_and_a1_linked() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 60);
    f.ok(req("media.compound", json!({"range": "10f..40f"})));
    let id = f.editor.project().compounds[0].id;
    let r = f.ok(req("edit.append", json!({"compound": id})));
    let hosts = r.result["clips"].as_array().unwrap().len();
    assert_eq!((hosts, f.track("V1")[1].1), (2, 60));
}

#[test]
fn a_range_goes_on_the_lowest_track_with_clips_in_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 10);
    let upper = f.append("m1", 0, 60);
    let moved = json!({"clips": [upper], "to": 20, "mode": "overwrite", "track": "V2"});
    f.ok(req("edit.move", moved));
    f.ok(req("edit.compound_range", json!({"range": "30f..40f"})));
    let p = f.editor.project();
    let v2 = track(p, &p.open_sheet(), "V2").unwrap();
    assert_eq!(
        p.clip_compound(&v2.clips[1])
            .unwrap()
            .sheet
            .tracks
            .at(0)
            .place(),
        "V1"
    );
    assert_eq!(f.track("V1").len(), 1);
}

#[test]
fn a_nest_and_a_decompose_restore_the_clips_and_their_edits() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m1", 50, 100);
    f.ok(req("clip.set", json!({"clips": a, "pan": 40.0})));
    f.ok(req("picture.set", json!({"clips": b, "zoom": 1.5})));
    l_cut(&mut f, a, -5);
    let before = f.editor.project().tracks(&f.sheet()).at(0).clips.to_vec();
    let hosts = nest(&mut f, &[a, b]);
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    assert_eq!(
        f.editor.project().tracks(&f.sheet()).at(0).clips.to_vec(),
        before
    );
}

#[test]
fn a_track_between_selected_tracks_stays_inside_as_an_empty_track() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m1", 50, 100);
    for track in ["V2", "V3", "V4", "V3"] {
        let moved = json!({"clips": [b], "to": 0, "mode": "overwrite", "track": track});
        f.ok(req("edit.move", moved));
    }
    let hosts = nest(&mut f, &[a, b]);
    let p = f.editor.project();
    let host = p.clip(&p.open_sheet(), hosts[0]).unwrap();
    let tracks = &p.clip_compound(&host).unwrap().sheet.tracks;
    let shape: Vec<(String, usize)> = tracks.iter().map(|t| (t.place(), t.clips.len())).collect();
    let shape: Vec<(&str, usize)> = shape.iter().map(|(t, n)| (t.as_str(), *n)).collect();
    assert_eq!(
        shape,
        [
            ("V1", 1),
            ("V2", 0),
            ("V3", 1),
            ("A1", 1),
            ("A2", 0),
            ("A3", 1)
        ]
    );
}

#[test]
fn a_clip_in_the_way_of_a_decompose_moves_up_on_a_new_track() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m1", 50, 100);
    let c = f.append("m1", 0, 50);
    let moved = json!({"clips": [b], "to": 0, "mode": "overwrite", "track": "V2"});
    f.ok(req("edit.move", moved));
    let hosts = nest(&mut f, &[a, b]);
    let moved = json!({"clips": [c], "to": 0, "mode": "overwrite", "track": "V2"});
    f.ok(req("edit.move", moved));
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    assert_eq!(f.track("V2")[0].0, b);
    assert_eq!(f.track("V3")[0].0, c);
}

#[test]
fn a_neighbours_l_cut_stays_on_its_track_after_a_decompose() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m1", 50, 100);
    l_cut(&mut f, a, 10);
    let hosts = nest(&mut f, &[b]);
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    assert_eq!(f.track("V1")[0].0, a);
}

#[test]
fn a_compound_clip_runs_to_the_end_of_an_l_cut() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    l_cut(&mut f, a, 10);
    let hosts = nest(&mut f, &[a]);
    let host = f.editor.project().clip(&f.sheet(), hosts[0]).unwrap();
    assert_eq!((host.start, host.duration), (0, 60));
}

#[test]
fn a_skipped_clip_puts_the_compound_clip_on_a_new_track_above_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 25);
    let b = f.append("m1", 25, 50);
    let c = f.append("m1", 50, 75);
    let hosts = nest(&mut f, &[a, c]);
    assert_eq!(f.track("V1").len(), 1);
    assert_eq!(f.track("V1")[0].0, b);
    assert_eq!(f.track("V2")[0].0, hosts[0]);
}

#[test]
fn a_sound_block_holds_an_l_cuts_sound_at_its_own_length() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 10, 60);
    l_cut(&mut f, a, 5);
    let hosts = nest(&mut f, &[a]);
    let p = f.editor.project();
    let host = p.clip(&p.open_sheet(), hosts[1]).unwrap();
    let sound_tracks =
        vidcut_edit::ops::compound::sound_tracks(&p.clip_compound(&host).unwrap().sheet.tracks);
    let sound = sound_tracks.at(0).clips.at(0);
    assert_eq!((sound.start, sound.duration, sound.source_in), (0, 55, 10));
}

fn keyed_clip(f: &mut Fixture) -> ClipId {
    let a = f.append("m1", 20, 70);
    for (at, value) in [("10f", 0.0), ("30f", 1.0)] {
        let key = json!({"clips": a, "param": "opacity", "at": at, "value": value});
        f.ok(req("keyframes.add", key));
    }
    a
}

fn opacity_keys(f: &Fixture, id: ClipId) -> Vec<(i64, f64)> {
    let c = f.editor.project().clip(&f.sheet(), id).unwrap();
    let keys = &c.picture.as_ref().unwrap().opacity_keys;
    keys.iter().map(|k| (k.frame, k.value)).collect()
}

fn opacity_key_frames(f: &Fixture, id: ClipId) -> Vec<i64> {
    let c = f.editor.project().clip(&f.sheet(), id).unwrap();
    let keys = &c.picture.as_ref().unwrap().opacity_keys;
    keys.iter().map(|k| k.frame).collect()
}

#[test]
fn a_faster_compound_clip_plays_the_keyframes_in_it_faster() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = keyed_clip(&mut f);
    let hosts = nest(&mut f, &[a]);
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [hosts[0]], "speed": 2.0}),
    ));
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    assert_eq!(opacity_key_frames(&f, a), vec![5, 15]);
}

#[test]
fn a_reversed_compound_clip_plays_the_keyframes_in_it_backward() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = keyed_clip(&mut f);
    let hosts = nest(&mut f, &[a]);
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [hosts[0]], "speed": -1.0}),
    ));
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    assert_eq!(opacity_key_frames(&f, a), vec![19, 39]);
}

#[test]
fn a_ramped_compound_clip_moves_each_keyframe_by_the_speed_of_its_section() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = keyed_clip(&mut f);
    let hosts = nest(&mut f, &[a]);
    let key = json!({"clips": [hosts[0]], "param": "speed", "at": "20f"});
    f.ok(req("keyframes.add", key));
    let fast = json!({"clips": [hosts[0]], "at": "0f", "speed": 2.0});
    f.ok(req("speed.set", fast));
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    assert_eq!(opacity_keys(&f, a), vec![(5, 0.0), (10, 0.5), (20, 1.0)]);
}

#[test]
fn a_freeze_inside_a_compound_clip_holds_the_value_of_its_frame() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = keyed_clip(&mut f);
    let hosts = nest(&mut f, &[a]);
    f.ok(req(
        "speed.freeze",
        json!({"clips": [hosts[0]], "at": "20f"}),
    ));
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    let held = vec![(10, 0.0), (20, 0.5), (70, 0.5), (80, 1.0)];
    assert_eq!(opacity_keys(&f, a), held);
}

#[test]
fn a_freeze_at_the_head_of_a_compound_clip_keeps_the_keyframes_in_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = keyed_clip(&mut f);
    let hosts = nest(&mut f, &[a]);
    f.ok(req(
        "speed.freeze",
        json!({"clips": [hosts[0]], "at": "0f"}),
    ));
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    assert_eq!(opacity_key_frames(&f, a), vec![60, 80]);
}

#[test]
fn a_frozen_compound_clip_holds_the_value_of_the_keyframes_in_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = keyed_clip(&mut f);
    let hosts = nest(&mut f, &[a]);
    let trim = json!({"clip": hosts[0], "edge": "head", "to": "20f", "ripple": false});
    f.ok(req("edit.trim", trim));
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [hosts[0]], "speed": 0.0}),
    ));
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    let c = f.editor.project().clip(&f.sheet(), a).unwrap();
    let picture = c.picture.as_ref().unwrap();
    assert_eq!(
        (picture.opacity, picture.opacity_keys.len()),
        (Some(0.5), 0)
    );
}

#[test]
fn a_frozen_compound_clip_holds_the_level_of_its_frame_in_a_dissolve() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 10, 50);
    let b = f.append("m1", 50, 90);
    f.ok(req("edit.dissolve", json!({"at": 40})));
    let host = nest(&mut f, &[a, b]).remove(0);
    let trim = json!({"clip": host, "edge": "head", "to": "35f", "ripple": false});
    f.ok(req("edit.trim", trim));
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [host], "speed": 0.0}),
    ));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 35, 80).unwrap();
    let vidcut_plan::render::VideoPiece::Mix { over, .. } = &plan.video[0] else {
        panic!("the frozen frame is a mix");
    };
    let ramp = over[0].ramp.unwrap();
    assert_eq!((ramp.at, ramp.of, ramp.held), (8, 25, true));
}

#[test]
fn a_dissolve_between_nested_clips_returns_with_a_decompose() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let b = f.append("m1", 50, 100);
    f.ok(req("edit.dissolve", json!({"at": 50})));
    let before = f
        .editor
        .project()
        .tracks(&f.sheet())
        .at(0)
        .transitions
        .clone();
    let hosts = nest(&mut f, &[a, b]);
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    assert_eq!(
        f.editor.project().tracks(&f.sheet()).at(0).transitions,
        before
    );
}

#[test]
fn media_used_by_lists_the_compound_clip_that_holds_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let hosts = nest(&mut f, &[a]);
    let r = f.ok(req("media.get", json!({"media": "m1"})));
    let pooled = f.editor.project().compounds[0].id;
    assert_eq!(r.result["used_by"], json!([hosts[0], hosts[1], pooled]));
}

#[test]
fn a_new_subclip_start_moves_the_clips_of_compound_clips() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let sub = json!({"media": "m1", "range": "10f..60f", "name": "s"});
    f.ok(req("media.subclip", sub));
    let sub = f.editor.project().media.last().unwrap().id;
    let a = f.append(&sub.to_string(), 0, 20);
    let hosts = nest(&mut f, &[a]);
    f.ok(req(
        "media.subclip_set",
        json!({"media": sub, "range": "5f..60f"}),
    ));
    let p = f.editor.project();
    let k = p
        .clip_compound(&p.clip(&p.open_sheet(), hosts[0]).unwrap())
        .unwrap();
    assert_eq!(k.sheet.tracks.at(0).clips[0].source_in, 5);
    assert_eq!(p.compounds[0].sheet.tracks.at(0).clips[0].source_in, 5);
}

#[test]
fn a_subclip_cannot_lose_frames_only_a_pooled_compound_clip_uses() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let sub = json!({"media": "m1", "range": "10f..60f", "name": "s"});
    f.ok(req("media.subclip", sub));
    let sub = f.editor.project().media.last().unwrap().id;
    let a = f.append(&sub.to_string(), 0, 40);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("edit.delete", json!({"clips": hosts})));
    f.err(req(
        "media.subclip_set",
        json!({"media": sub, "range": "10f..30f"}),
    ));
}

#[test]
fn a_renamed_bin_keeps_its_compound_clip() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 60);
    f.ok(req("bins.add", json!({"path": "X"})));
    let made = json!({"range": "10f..40f", "bin": "X"});
    f.ok(req("media.compound", made));
    f.ok(req("bins.rename", json!({"path": "X", "to": "Y"})));
    assert_eq!(f.editor.project().compounds[0].bin, "Y");
}

#[test]
fn a_removed_bin_deletes_its_compound_clip() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 60);
    f.ok(req("bins.add", json!({"path": "X"})));
    let made = json!({"range": "10f..40f", "bin": "X"});
    f.ok(req("media.compound", made));
    f.ok(req("bins.remove", json!({"path": "X"})));
    assert!(f.editor.project().compounds.is_empty());
}

#[test]
fn a_pooled_compound_clip_keeps_the_frame_rate() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("edit.delete", json!({"clips": hosts})));
    f.ok(req("project.set", json!({"fps": "30"})));
    let k = f.editor.project().compounds.iter().next().unwrap();
    assert_eq!(
        k.sheet.fps,
        vidcut_project::time::Rational::new(25, 1).unwrap()
    );
}

#[test]
fn opening_a_compound_clip_edits_inside_and_unlocks_outer_tail_trim() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    assert_eq!(f.editor.project().compound_path.len(), 1);
    f.ok(req("picture.set", json!({"clips": [a], "zoom": 1.5})));
    let b = f.append("m1", 50, 80);
    assert_eq!(f.v1().len(), 2);
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    assert!(p.compound_path.is_empty());
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
    let outer = p.clip(&p.open_sheet(), hosts[0]).unwrap();
    let k = p.clip_compound(&outer).unwrap();
    assert_eq!(
        (outer.duration, k.frames, k.sheet.tracks.at(0).clips.len()),
        (50, 80, 2)
    );
    assert_eq!(
        k.sheet.tracks.at(0).clips[0].picture.as_ref().unwrap().zoom,
        Some([1.5, 1.5])
    );
    assert_eq!(k.sheet.tracks.at(0).clips[1].id, b);
    let trim = json!({"clip": hosts[0], "edge": "tail", "to": "75f", "ripple": false});
    f.ok(req("edit.trim", trim));
    let p = f.editor.project();
    assert_eq!(p.clip(&p.open_sheet(), hosts[0]).unwrap().duration, 75);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn shortening_inner_clips_preserves_outer_duration_and_plays_black_past_end() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 60);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req(
        "edit.trim",
        json!({"clip": a, "edge": "tail", "to": "20f", "ripple": false}),
    ));
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
    let outer = p.clip(&p.open_sheet(), hosts[0]).unwrap();
    let k = p.clip_compound(&outer).unwrap();
    assert_eq!(
        (
            outer.duration,
            k.frames,
            k.sheet.tracks.at(0).clips[0].duration
        ),
        (60, 60, 20)
    );
    let plan = vidcut_plan::render::flatten(p, &p.open_sheet(), 25, 30).unwrap();
    assert!(matches!(
        plan.video.as_slice(),
        [vidcut_plan::render::VideoPiece::Black { frames: 5 }]
    ));
    assert!(
        plan.audio
            .iter()
            .flatten()
            .all(|p| matches!(p, vidcut_plan::render::AudioPiece::Silence { .. }))
    );
}

#[test]
fn editing_one_compound_updates_siblings_other_timelines_and_pool() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    let pool = f.editor.project().compounds[0].id;
    let placed: Vec<ClipId> = serde_json::from_value(
        f.ok(req("edit.append", json!({"compound": pool}))).result["clips"].clone(),
    )
    .unwrap();
    let r = f.ok(req(
        "timeline.new",
        json!({"name": "T2", "own": {"fps": "50"}}),
    ));
    let _t2 = r.result["id"].as_str().unwrap().to_string();
    let on_t2: Vec<ClipId> = serde_json::from_value(
        f.ok(req("edit.append", json!({"compound": pool}))).result["clips"].clone(),
    )
    .unwrap();
    f.ok(req("compound.open", json!({"clip": on_t2[0]})));
    f.append("m1", 0, 20);
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    assert_eq!(
        p.compound_frames(
            p.clip_compound(&p.clip(&p.open_sheet(), on_t2[0]).unwrap())
                .unwrap()
        ),
        120
    );
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
    f.ok(req("timeline.open", json!({"timeline": "t1"})));
    let p = f.editor.project();
    assert_eq!(
        p.compound_frames(
            p.clip_compound(&p.clip(&p.open_sheet(), hosts[0]).unwrap())
                .unwrap()
        ),
        60
    );
    assert_eq!(
        p.compound_frames(
            p.clip_compound(&p.clip(&p.open_sheet(), placed[0]).unwrap())
                .unwrap()
        ),
        60
    );
    assert_eq!(p.compounds[0].frames, 60);
    assert_eq!(p.compounds[0].sheet.tracks.at(0).clips.len(), 2);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn opening_audio_block_opens_whole_compound_and_updates_both_blocks() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[1]})));
    assert_eq!(f.v1().len(), 1);
    f.append("m1", 40, 60);
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    assert_eq!(
        p.clip_compound(&p.clip(&p.open_sheet(), hosts[0]).unwrap())
            .unwrap()
            .frames,
        60
    );
    assert_eq!(
        p.clip_compound(&p.clip(&p.open_sheet(), hosts[1]).unwrap())
            .unwrap()
            .frames,
        60
    );
}

#[test]
fn audio_only_compound_gets_temporary_v1_and_drops_empty_v1_on_close() {
    let mut f = Fixture::new(&[]);
    let mut info = crate::test_support::media_info(
        4.0,
        vidcut_project::time::Rational::new(25, 1).unwrap(),
        true,
    );
    info.video = None;
    f.env = crate::test_support::FakeEnv::default().with("/media/a.wav", info);
    f.ok(req("media.add", json!({"paths": ["/media/a.wav"]})));
    let ac = f.append_on("m1", "A1", 0, 30);
    let ah = nest(&mut f, &[ac]);
    f.ok(req("compound.open", json!({"clip": ah[0]})));
    assert!(track(f.editor.project(), &f.sheet(), "V1").is_some());
    f.append_on("m1", "A1", 30, 50);
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    assert!(!p.compounds[0].has_picture());
    assert!(p.compounds[0].has_sound());
    assert_eq!(p.compounds[0].sheet.tracks.at(0).clips.len(), 2);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn opening_pooled_compound_with_timeline_updates_placement() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    let pool = f.editor.project().compounds[0].id;
    f.ok(req("compound.open", json!({"compound": pool})));
    f.ok(req("picture.set", json!({"clips": [a], "zoom": 2.0})));
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    let outer = p.clip(&p.open_sheet(), hosts[0]).unwrap();
    assert_eq!(
        p.clip_compound(&outer).unwrap().sheet.tracks.at(0).clips[0]
            .picture
            .as_ref()
            .unwrap()
            .zoom,
        Some([2.0, 2.0])
    );
}

#[test]
fn opening_pooled_compound_without_timelines_saves_to_pool() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    let pool = f.editor.project().compounds[0].id;
    f.ok(req("edit.delete", json!({"clips": hosts})));
    f.ok(req("timeline.delete", json!({"timeline": "t1"})));
    assert!(f.editor.project().timelines.is_empty());
    f.ok(req("compound.open", json!({"compound": pool})));
    assert_eq!(
        vidcut_edit::validate::violations(f.editor.project(), &f.sheet()),
        Vec::<String>::new()
    );
    let cid = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    f.ok(req("picture.set", json!({"clips": [cid], "zoom": 1.25})));
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    assert!(p.timelines.is_empty());
    assert!(p.is_fresh_sheet(&p.open_sheet()));
    assert_eq!(
        p.compounds[0].sheet.tracks.at(0).clips[0]
            .picture
            .as_ref()
            .unwrap()
            .zoom,
        Some([1.25, 1.25])
    );
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn nested_two_level_compounds_step_up_and_close_to_root() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let inner = nest(&mut f, &[a]);
    let b = f.append("m1", 30, 60);
    let outer = nest(&mut f, &[inner[0], b]);
    f.ok(req("compound.open", json!({"clip": outer[0]})));
    assert_eq!(f.editor.project().compound_path.len(), 1);
    let nested_id = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    f.ok(req("compound.open", json!({"clip": nested_id})));
    assert_eq!(f.editor.project().compound_path.len(), 2);
    let leaf = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    f.ok(req("picture.set", json!({"clips": [leaf], "zoom": 1.4})));
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    assert_eq!(p.compound_path.len(), 1);
    let k = p
        .clip_compound(&p.clip(&p.open_sheet(), nested_id).unwrap())
        .unwrap();
    assert_eq!(
        k.sheet.tracks.at(0).clips[0].picture.as_ref().unwrap().zoom,
        Some([1.4, 1.4])
    );
    f.ok(req("compound.open", json!({"clip": nested_id})));
    let leaf2 = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    f.ok(req("picture.set", json!({"clips": [leaf2], "zoom": 1.8})));
    f.ok(req("compound.close", json!({"to": 0})));
    let p = f.editor.project();
    assert!(p.compound_path.is_empty());
    let outer_k = p
        .clip_compound(&p.clip(&p.open_sheet(), outer[0]).unwrap())
        .unwrap();
    let ok_zoom = p
        .clip_compound(&outer_k.sheet.tracks.at(0).clips[0])
        .unwrap()
        .sheet
        .tracks
        .at(0)
        .clips[0]
        .picture
        .as_ref()
        .unwrap()
        .zoom;
    assert_eq!(ok_zoom, Some([1.8, 1.8]));
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn placing_or_pasting_a_compound_inside_itself_is_refused() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let hosts = nest(&mut f, &[a]);
    let pool = f.editor.project().compounds[0].id;
    let copied = f.ok(req("edit.copy", json!({"clips": hosts}))).result["clips"].clone();
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    let e1 = f.err(req("edit.append", json!({"compound": pool})));
    let e2 = f.err(req("edit.paste", json!({"clips": copied, "at": "0f"})));
    let e3 = f.err(req(
        "edit.paste",
        json!({"clips": copied, "at": "0f", "insert": true}),
    ));
    assert!(e1.message.contains("hold itself"));
    assert!(e2.message.contains("hold itself"));
    assert!(e3.message.contains("hold itself"));
}

#[test]
fn project_file_roundtrip_preserves_open_compound() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req("picture.set", json!({"clips": [a], "zoom": 1.5})));
    let saved = serde_json::to_string(f.editor.project()).unwrap();
    let pf: vidcut_project::model::ProjectFile = serde_json::from_str(&saved).unwrap();
    let loaded = vidcut_project::model::Project::from(pf);
    assert_eq!(loaded.compound_path.len(), 1);
    assert_eq!(
        loaded.tracks(&loaded.open_sheet()).at(0).clips[0]
            .picture
            .as_ref()
            .unwrap()
            .zoom,
        Some([1.5, 1.5])
    );
    assert_eq!(
        vidcut_edit::validate::violations(&loaded, &loaded.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn undo_and_redo_work_across_open_edit_and_close() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req("picture.set", json!({"clips": [a], "zoom": 1.5})));
    f.ok(req("compound.close", json!({})));
    f.ok(req("history.undo", json!({"steps": 1})));
    assert_eq!(f.editor.project().compound_path.len(), 1);
    assert_eq!(
        f.editor.project().tracks(&f.sheet()).at(0).clips[0]
            .picture
            .as_ref()
            .unwrap()
            .zoom,
        Some([1.5, 1.5])
    );
    f.ok(req("history.undo", json!({"steps": 1})));
    assert_eq!(f.editor.project().compound_path.len(), 1);
    assert!(
        f.editor.project().tracks(&f.sheet()).at(0).clips[0]
            .picture
            .is_none()
    );
    f.ok(req("history.undo", json!({"steps": 1})));
    assert!(f.editor.project().compound_path.is_empty());
    f.ok(req("history.redo", json!({"steps": 3})));
    let p = f.editor.project();
    assert!(p.compound_path.is_empty());
    assert_eq!(
        p.clip_compound(&p.clip(&p.open_sheet(), hosts[0]).unwrap())
            .unwrap()
            .sheet
            .tracks
            .at(0)
            .clips[0]
            .picture
            .as_ref()
            .unwrap()
            .zoom,
        Some([1.5, 1.5])
    );
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn subtitles_and_timeline_grade_are_refused_inside_compound() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.err(req("subtitles.add", json!({"text": "hi"})));
    f.err(req(
        "grade.set",
        json!({"timeline": true, "gain": [1.1, 1.1, 1.1, 1.1]}),
    ));
}

#[test]
fn timeline_new_auto_closes_and_saves_open_compound() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req("picture.set", json!({"clips": [a], "zoom": 1.6})));
    f.ok(req("timeline.new", json!({})));
    let p = f.editor.project();
    assert!(p.compound_path.is_empty());
    assert_eq!(
        p.compounds[0].sheet.tracks.at(0).clips[0]
            .picture
            .as_ref()
            .unwrap()
            .zoom,
        Some([1.6, 1.6])
    );
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn removing_open_pooled_compound_auto_closes_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let _hosts = nest(&mut f, &[a]);
    let pool = f.editor.project().compounds[0].id;
    f.ok(req("compound.open", json!({"compound": pool})));
    f.ok(req("media.compound_remove", json!({"compound": pool})));
    let p = f.editor.project();
    assert!(p.compound_path.is_empty());
    assert_eq!(p.pool_compounds().count(), 0);
    assert!(p.compounds[0].removed);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn nested_copy_updates_even_when_clip_id_matches_top_level_clip() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let x_hosts = nest(&mut f, &[a]);
    let pool_x = f.editor.project().compounds[0].id;
    let x_placed: Vec<ClipId> = serde_json::from_value(
        f.ok(req("edit.append", json!({"compound": pool_x}))).result["clips"].clone(),
    )
    .unwrap();
    let y_hosts = nest(&mut f, &[x_placed[0]]);
    f.ok(req("edit.delete", json!({"clips": x_hosts})));
    f.ok(req("edit.decompose", json!({"clips": [y_hosts[0]]})));
    f.ok(req("compound.open", json!({"clip": x_placed[0]})));
    f.append("m1", 30, 50);
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    let nested_x = p
        .clip_compound(&p.compounds[1].sheet.tracks.at(0).clips[0])
        .unwrap();
    assert_eq!(nested_x.frames, 50);
    assert_eq!(nested_x.sheet.tracks.at(0).clips.len(), 2);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn shortening_inner_clips_preserves_edge_dissolve_on_trimmed_placement() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    let hosts = nest(&mut f, &[a]);
    let _b = f.append("m1", 50, 90);
    f.ok(req(
        "edit.trim",
        json!({"clip": hosts[0], "edge": "tail", "to": "30f", "ripple": true}),
    ));
    f.ok(req(
        "edit.dissolve",
        json!({"track": "V1", "at": "30f", "before": "5f", "after": "5f"}),
    ));
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req(
        "edit.trim",
        json!({"clip": a, "edge": "tail", "to": "25f", "ripple": false}),
    ));
    let closed = f.ok(req("compound.close", json!({})));
    assert!(closed.warnings.is_empty());
    let p = f.editor.project();
    assert_eq!(
        track(p, &p.open_sheet(), "V1").unwrap().transitions.len(),
        1
    );
    assert_eq!(
        p.clip_compound(&p.clip(&p.open_sheet(), hosts[0]).unwrap())
            .unwrap()
            .frames,
        50
    );
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn opening_and_closing_wider_range_pooled_compound_keeps_original_frames() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 20);
    let made = f.ok(req("media.compound", json!({"range": "0f..50f"})));
    let pool = made.result["compound"].as_str().unwrap().to_string();
    assert_eq!(f.editor.project().compounds[0].frames, 50);
    f.ok(req("compound.open", json!({"compound": pool})));
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    assert_eq!(p.compounds[0].frames, 50);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn timeline_import_append_refuses_compound_holding_open_compound() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let hosts = nest(&mut f, &[a]);
    let doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "T1",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    let e = f.err(req(
        "timeline.import",
        json!({"otio": doc, "mode": "append"}),
    ));
    assert!(e.message.contains("hold itself"));
}

#[test]
fn open_clip_refuses_already_open_sequence_id() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let hosts = nest(&mut f, &[a]);
    let mut inner = f
        .editor
        .project()
        .clip(&f.sheet(), hosts[0])
        .unwrap()
        .cloned();
    inner.start = 40;
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    let mut proj = f.editor.project().clone();
    let inner_id = proj.alloc_clip_id();
    inner.id = inner_id;
    proj.tracks_mut(&proj.open_sheet()).clips_mut(0).push(inner);
    let proj_sheet = &proj.open_sheet();
    let e = vidcut_edit::ops::compound::open_clip(&mut proj, proj_sheet, inner_id).unwrap_err();
    assert!(e.message.contains("already open"));
}

#[test]
fn compound_sound_is_a_mix_under_the_outer_fader() {
    let mut f = Fixture::new(&[]);
    let mut info = crate::test_support::media_info(
        4.0,
        vidcut_project::time::Rational::new(25, 1).unwrap(),
        true,
    );
    info.video = None;
    f.env = crate::test_support::FakeEnv::default().with("/media/a.wav", info);
    f.ok(req("media.add", json!({"paths": ["/media/a.wav"]})));
    let a = f.append_on("m1", "A1", 0, 30);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req("track.set", json!({"track": "A1", "volume_db": -6.0})));
    f.ok(req("compound.close", json!({})));
    f.ok(req("track.set", json!({"track": "A1", "volume_db": -3.0})));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 10).unwrap();
    let faders = |strips: &[vidcut_plan::render::Strip]| -> Vec<_> {
        (strips.iter().map(|s| (s.lanes.clone(), s.gain_db))).collect()
    };
    let inner = plan.audio[0][0].mix().expect("an inner mix");
    assert_eq!(faders(&plan.strips), [(vec![0], -3.0)]);
    assert_eq!(faders(&inner.strips), [(vec![0], -6.0)]);
}

#[test]
fn compound_sound_keeps_silent_when_inner_fader_is_at_bottom() {
    let mut f = Fixture::new(&[]);
    let mut info = crate::test_support::media_info(
        4.0,
        vidcut_project::time::Rational::new(25, 1).unwrap(),
        true,
    );
    info.video = None;
    f.env = crate::test_support::FakeEnv::default().with("/media/a.wav", info);
    f.ok(req("media.add", json!({"paths": ["/media/a.wav"]})));
    let a = f.append_on("m1", "A1", 0, 30);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req(
        "track.set",
        json!({"track": "A1", "volume_db": -100.0}),
    ));
    f.ok(req("compound.close", json!({})));
    f.ok(req("track.set", json!({"track": "A1", "volume_db": 6.0})));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 10).unwrap();
    let inner = plan.audio[0][0].mix().expect("an inner mix");
    assert!(matches!(
        inner.audio[0][0],
        vidcut_plan::render::AudioPiece::Source { silent: true, .. }
    ));
}

#[test]
fn compound_sound_honors_inner_track_solo() {
    let mut f = Fixture::new(&[]);
    let mut info = crate::test_support::media_info(
        4.0,
        vidcut_project::time::Rational::new(25, 1).unwrap(),
        true,
    );
    info.video = None;
    f.env = crate::test_support::FakeEnv::default()
        .with("/media/a1.wav", info.clone())
        .with("/media/a2.wav", info);
    f.ok(req(
        "media.add",
        json!({"paths": ["/media/a1.wav", "/media/a2.wav"]}),
    ));
    f.ok(req("track.add", json!({"kind": "audio"})));
    let a = f.append_on("m1", "A1", 0, 30);
    let b = ClipId::deserialize(
        &f.ok(req(
            "edit.append",
            json!({"media": "m2", "track": "A2", "range": "0f..30f"}),
        ))
        .result["clip"],
    )
    .unwrap();
    let hosts = nest(&mut f, &[a, b]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req("track.set", json!({"track": "A1", "solo": true})));
    f.ok(req("compound.close", json!({})));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 10).unwrap();
    let inner = plan.audio[0][0].mix().expect("an inner mix");
    assert_eq!(inner.audio.len(), 1);
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    assert_eq!(inner.audio[0][0].file().map(|f| f.media), Some(m1));
}

#[test]
fn steps_since_sees_edits_inside_open_compound_before_close() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    let before = f.editor.project().clone();
    f.ok(req("picture.set", json!({"clips": [a], "zoom": 1.5})));
    let s = vidcut_commands::steps::since(&before, f.editor.project());
    assert_eq!(s.clips.changed, 1);
}

#[test]
fn compound_open_gives_a_specific_error_and_project_set_keeps_it_open() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let hosts = nest(&mut f, &[a]);
    let e1 = f.err(req("compound.open", json!({})));
    assert_eq!(e1.message, "give `clip` or `compound`");
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req("project.set", json!({"fps": "30"})));
    assert_eq!(f.editor.project().compound_path.len(), 1);
}

#[test]
fn new_compound_defaults_to_zero_start_tc() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("timeline.set", json!({"start_tc": "01:00:00:00"})));
    let a = f.append("m1", 0, 30);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    assert_eq!(f.editor.project().start_tc(), 0);
    assert_eq!(f.editor.project().timecode(0), "00:00:00:00");
}

#[test]
fn new_compound_stores_custom_start_tc_and_opens_at_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let r = f.ok(req(
        "edit.compound",
        json!({"clips": [a], "start_tc": "01:02:03:04"}),
    ));
    let hosts: Vec<String> = serde_json::from_value(r.result["clips"].clone()).unwrap();
    let opened = f.ok(req("compound.open", json!({"clip": hosts[0]})));
    assert_eq!(opened.result["start_tc"], json!("01:02:03:04"));
    assert_eq!(f.editor.project().timecode(0), "01:02:03:04");
    assert_eq!(f.editor.project().compounds[0].sheet.start_tc, 93079);
}

#[test]
fn edit_compound_range_stores_custom_start_tc() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    let r = f.ok(req(
        "edit.compound_range",
        json!({"range": "10f..40f", "start_tc": "02:00:00:00"}),
    ));
    let hosts: Vec<String> = serde_json::from_value(r.result["clips"].clone()).unwrap();
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    assert_eq!(f.editor.project().timecode(0), "02:00:00:00");
}

#[test]
fn media_compound_stores_custom_start_tc() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    let r = f.ok(req(
        "media.compound",
        json!({"range": "10f..40f", "start_tc": "03:00:00:00"}),
    ));
    let kid = r.result["compound"].as_str().unwrap().to_string();
    f.ok(req("compound.open", json!({"compound": kid})));
    assert_eq!(f.editor.project().timecode(0), "03:00:00:00");
}

fn ntsc_fixture(drop_frame: bool) -> Fixture {
    let mut f = Fixture::new(&[]);
    let ntsc = vidcut_project::time::Rational::new(30000, 1001).unwrap();
    let info = crate::test_support::media_info(4.0, ntsc, true);
    f.env = crate::test_support::FakeEnv::default().with("/media/ntsc.mp4", info);
    f.ok(req(
        "timeline.set",
        json!({"own": {"fps": "30000/1001", "drop_frame": drop_frame}}),
    ));
    f.ok(req("media.add", json!({"paths": ["/media/ntsc.mp4"]})));
    f
}

#[test]
fn compound_set_from_media_pool_updates_placed_copies() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    let placed = f.ok(req("edit.overwrite", json!({"compound": kid, "at": 60})));
    let placed_id = ClipId::deserialize(&placed.result["clip"]).unwrap();
    let r = f.ok(req(
        "compound.set",
        json!({"compound": kid, "start_tc": "05:00:00:00"}),
    ));
    assert_eq!(r.result["start_tc"], json!("05:00:00:00"));
    assert_eq!(f.editor.project().compounds[0].sheet.start_tc, 450_000);
    f.ok(req("compound.open", json!({"clip": placed_id})));
    assert_eq!(f.editor.project().timecode(0), "05:00:00:00");
}

#[test]
fn compound_set_keeps_placed_position_and_trim() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    let placed = f.ok(req("edit.overwrite", json!({"compound": kid, "at": 50})));
    let placed_id = ClipId::deserialize(&placed.result["clip"]).unwrap();
    f.ok(req(
        "edit.trim",
        json!({"clip": &placed_id, "edge": "head", "by": 10, "ripple": false}),
    ));
    f.ok(req(
        "compound.set",
        json!({"compound": kid, "start_tc": "05:00:00:00"}),
    ));
    let clip = f.editor.project().clip(&f.sheet(), placed_id).unwrap();
    assert_eq!((clip.start, clip.source_in), (60, 10));
}

#[test]
fn compound_set_while_open_updates_ruler_and_undoes_cleanly() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let hosts = nest(&mut f, &[a]);
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    f.ok(req("compound.set", json!({"start_tc": "04:00:00:00"})));
    assert_eq!(f.editor.project().timecode(0), "04:00:00:00");
    f.ok(req("history.undo", json!({})));
    assert_eq!(f.editor.project().timecode(0), "00:00:00:00");
    f.ok(req("history.redo", json!({})));
    assert_eq!(f.editor.project().timecode(0), "04:00:00:00");
    f.ok(req("compound.close", json!({})));
    let p = f.editor.project();
    assert_eq!(
        p.clip_compound(&p.clip(&p.open_sheet(), hosts[0]).unwrap())
            .unwrap()
            .sheet
            .start_tc,
        360_000
    );
}

#[test]
fn compound_set_updates_already_open_compound_when_targeted_by_pool_id() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req("compound.open", json!({"compound": kid})));
    f.ok(req(
        "compound.set",
        json!({"compound": kid, "start_tc": "01:00:00:00"}),
    ));
    assert_eq!(f.editor.project().timecode(0), "01:00:00:00");
    f.ok(req("compound.close", json!({})));
    assert_eq!(f.editor.project().compounds[0].sheet.start_tc, 90_000);
}

#[test]
fn compound_start_tc_rejects_negative_values() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let err = f.err(req("edit.compound", json!({"clips": [a], "start_tc": -1})));
    assert_eq!(err.message, "a start timecode is 00:00:00:00 or later");
}

#[test]
fn compound_start_tc_accepts_drop_frame_labels_at_ntsc() {
    let mut f = ntsc_fixture(true);
    let a = f.append("m1", 0, 30);
    let hosts = f
        .ok(req(
            "edit.compound",
            json!({"clips": [a], "start_tc": "01:02:03;04"}),
        ))
        .result["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    f.ok(req("compound.open", json!({"clip": hosts[0]})));
    assert_eq!(f.editor.project().timecode(0), "01:02:03;04");
    let bad = f.err(req("compound.set", json!({"start_tc": "01:01:00;00"})));
    assert!(bad.message.contains("drop-frame"));
}

#[test]
fn compound_start_tc_preserves_canonical_rate_when_placed_on_different_fps_timeline() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 25);
    nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req(
        "compound.set",
        json!({"compound": kid, "start_tc": "01:00:00:00"}),
    ));
    f.ok(req(
        "timeline.new",
        json!({"name": "30fps", "own": {"fps": "30"}}),
    ));
    let r = f.ok(req("edit.append", json!({"compound": kid})));
    let clip_id = ClipId::deserialize(&r.result["clip"]).unwrap();
    let p = f.editor.project();
    let k = p
        .clip_compound(&p.clip(&p.open_sheet(), clip_id).unwrap())
        .unwrap();
    assert_eq!(k.sheet.start_tc, 90_000);
    assert_eq!(k.sheet.fps.to_string(), "25");
    f.ok(req("compound.open", json!({"clip": clip_id})));
    assert_eq!(f.editor.project().timecode(0), "01:00:00:00");
}

#[test]
fn compound_set_updates_nested_compound_start_tc_in_parent_otio_stack() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let inner_hosts = nest(&mut f, &[a]);
    let inner_kid = f.editor.project().compounds[0].id;
    nest(&mut f, &[inner_hosts[0]]);
    f.ok(req(
        "compound.set",
        json!({"compound": inner_kid, "start_tc": "02:00:00:00"}),
    ));
    let doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "T1",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let mut f2 = Fixture::new(&[(4.0, true)]);
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let outer_id = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    f2.ok(req("compound.open", json!({"clip": outer_id})));
    let imported_inner = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    f2.ok(req("compound.open", json!({"clip": imported_inner})));
    assert_eq!(f2.editor.project().timecode(0), "02:00:00:00");
}

#[test]
fn compound_set_updates_nested_start_tc_inside_imported_otio_compound() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let inner_hosts = nest(&mut f, &[a]);
    let inner_kid = f.editor.project().compounds[0].id;
    nest(&mut f, &[inner_hosts[0]]);
    f.ok(req("edit.append", json!({"compound": inner_kid})));
    let doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "T1",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let mut f2 = Fixture::new(&[(4.0, true)]);
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let outer_id = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    let copy_id = f2.editor.project().tracks(&f2.sheet()).at(0).clips[1].id;
    let p2 = f2.editor.project();
    let outer_k = p2
        .clip_compound(&p2.clip(&p2.open_sheet(), outer_id).unwrap())
        .unwrap();
    assert!(outer_k.kept_otio.is_some());
    f2.ok(req(
        "compound.set",
        json!({"clip": copy_id, "start_tc": "02:30:00:00"}),
    ));
    f2.ok(req("compound.open", json!({"clip": outer_id})));
    let inner_id = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    f2.ok(req("compound.open", json!({"clip": inner_id})));
    assert_eq!(f2.editor.project().timecode(0), "02:30:00:00");
}

#[test]
fn pooled_drop_frame_compound_opens_as_drop_frame_from_non_drop_timeline() {
    let mut f = ntsc_fixture(true);
    let a = f.append("m1", 0, 30);
    f.ok(req(
        "edit.compound",
        json!({"clips": [a], "start_tc": "01:00:00;00"}),
    ));
    let kid = f.editor.project().compounds[0].id;
    f.ok(req(
        "timeline.new",
        json!({"name": "NDF", "own": {"fps": "30000/1001", "drop_frame": false}}),
    ));
    f.ok(req("compound.open", json!({"compound": kid})));
    assert_eq!(f.editor.project().timecode(0), "01:00:00;00");
}

#[test]
fn placing_drop_frame_compound_on_non_drop_timeline_preserves_drop_frame() {
    let mut f = ntsc_fixture(true);
    let a = f.append("m1", 0, 30);
    f.ok(req(
        "edit.compound",
        json!({"clips": [a], "start_tc": "01:00:00;00"}),
    ));
    let kid = f.editor.project().compounds[0].id;
    assert_eq!(f.editor.project().compounds[0].sheet.start_tc, 107_892);
    f.ok(req(
        "timeline.new",
        json!({"name": "NDF", "own": {"fps": "30000/1001", "drop_frame": false}}),
    ));
    let r = f.ok(req("edit.append", json!({"compound": kid})));
    let cid = ClipId::deserialize(&r.result["clip"]).unwrap();
    let p = f.editor.project();
    let k = p
        .clip_compound(&p.clip(&p.open_sheet(), cid).unwrap())
        .unwrap();
    assert_eq!((k.sheet.start_tc, k.sheet.drop_frame), (107_892, true));
    f.ok(req("compound.open", json!({"clip": cid})));
    assert_eq!(f.editor.project().timecode(0), "01:00:00;00");
}

#[test]
fn placing_drop_frame_compound_on_different_fps_preserves_drop_frame() {
    let mut f = ntsc_fixture(true);
    let a = f.append("m1", 0, 30);
    f.ok(req(
        "edit.compound",
        json!({"clips": [a], "start_tc": "01:00:00;00"}),
    ));
    let kid = f.editor.project().compounds[0].id;
    f.ok(req(
        "timeline.new",
        json!({"name": "PAL", "own": {"fps": "25"}}),
    ));
    let r = f.ok(req("edit.append", json!({"compound": kid})));
    let cid = ClipId::deserialize(&r.result["clip"]).unwrap();
    let p = f.editor.project();
    let k = p
        .clip_compound(&p.clip(&p.open_sheet(), cid).unwrap())
        .unwrap();
    assert_eq!((k.sheet.start_tc, k.sheet.drop_frame), (107_892, true));
    f.ok(req("compound.open", json!({"clip": cid})));
    assert_eq!(f.editor.project().timecode(0), "01:00:00;00");
}

#[test]
fn closing_compound_from_drop_frame_timeline_preserves_non_drop_start_tc() {
    let mut f = ntsc_fixture(false);
    let a = f.append("m1", 0, 30);
    let t1_hosts = f
        .ok(req(
            "edit.compound",
            json!({"clips": [a], "start_tc": "01:00:00:00"}),
        ))
        .result["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    let kid = f.editor.project().compounds[0].id;
    let t1_id = f.editor.project().open_id().unwrap();
    f.ok(req(
        "timeline.new",
        json!({"name": "DF", "own": {"fps": "30000/1001", "drop_frame": true}}),
    ));
    let placed = f.ok(req("edit.append", json!({"compound": kid})));
    let t2_clip = ClipId::deserialize(&placed.result["clip"]).unwrap();
    f.ok(req("compound.open", json!({"clip": t2_clip})));
    f.ok(req("compound.close", json!({})));
    let k = &f.editor.project().compounds[0];
    assert_eq!((k.sheet.start_tc, k.sheet.drop_frame), (108_000, false));
    f.ok(req("timeline.open", json!({"timeline": t1_id})));
    f.ok(req("compound.open", json!({"clip": t1_hosts[0]})));
    assert_eq!(f.editor.project().timecode(0), "01:00:00:00");
}

#[test]
fn compound_set_from_pool_uses_compounds_own_drop_frame() {
    let mut f = ntsc_fixture(true);
    let a = f.append("m1", 0, 30);
    nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req(
        "timeline.new",
        json!({"name": "NDF", "own": {"fps": "30000/1001", "drop_frame": false}}),
    ));
    let placed = f.ok(req("edit.append", json!({"compound": kid})));
    let ndf_clip = ClipId::deserialize(&placed.result["clip"]).unwrap();
    f.ok(req(
        "compound.set",
        json!({"compound": kid, "start_tc": "01:00:00;00"}),
    ));
    let p = f.editor.project();
    assert_eq!(p.compounds[0].sheet.start_tc, 107_892);
    assert_eq!(
        p.clip_compound(&p.clip(&p.open_sheet(), ndf_clip).unwrap())
            .unwrap()
            .sheet
            .start_tc,
        107_892
    );
    f.ok(req("compound.open", json!({"clip": ndf_clip})));
    assert_eq!(f.editor.project().timecode(0), "01:00:00;00");
}

#[test]
fn removing_placed_compound_from_pool_keeps_playback_and_drops_when_last_copy_goes() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req("media.compound_remove", json!({"compound": kid})));
    let p = f.editor.project();
    assert_eq!(p.pool_compounds().count(), 0);
    assert!(p.compounds[0].removed);
    let plan = vidcut_plan::render::flatten(p, &p.open_sheet(), 0, 40).unwrap();
    assert!(!matches!(
        plan.video.as_slice(),
        [vidcut_plan::render::VideoPiece::Black { .. }]
    ));
    f.ok(req("edit.decompose", json!({"clips": [hosts[0]]})));
    let p = f.editor.project();
    assert!(p.compounds.is_empty());
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn cross_rate_compound_conforms_on_playback_and_decompose() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 25);
    nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req(
        "timeline.new",
        json!({"name": "50fps", "own": {"fps": "50"}}),
    ));
    let placed = f.ok(req("edit.append", json!({"compound": kid})));
    let host = ClipId::deserialize(&placed.result["clip"]).unwrap();
    let p = f.editor.project();
    assert_eq!(p.clip(&p.open_sheet(), host).unwrap().duration, 50);
    let plan = vidcut_plan::render::flatten(p, &p.open_sheet(), 0, 50).unwrap();
    assert_eq!(plan.frames, 50);
    assert!(!matches!(
        plan.video.as_slice(),
        [vidcut_plan::render::VideoPiece::Black { .. }]
    ));
    f.ok(req("edit.decompose", json!({"clips": [host]})));
    let p = f.editor.project();
    assert_eq!(p.tracks(&p.open_sheet()).at(0).clips.len(), 1);
    let m1 = p.media.iter().next().unwrap().id;
    assert_eq!(p.tracks(&p.open_sheet()).at(0).clips[0].media(), Some(m1));
    assert_eq!(p.tracks(&p.open_sheet()).at(0).clips[0].duration, 50);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn cut_and_paste_of_removed_compound_restores_definition() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let hosts = nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req("media.compound_remove", json!({"compound": kid})));
    let cut = f.ok(req("edit.cut", json!({"clips": [hosts[0]]})));
    assert!(f.editor.project().compounds.is_empty());
    let pasted = f.ok(req(
        "edit.paste",
        json!({
            "clips": cut.result["clips"],
            "compounds": cut.result["compounds"],
            "fps": cut.result["fps"],
            "at": 0,
        }),
    ));
    let p = f.editor.project();
    let pasted_id = ClipId::deserialize(&pasted.result["clips"][0]).unwrap();
    assert_eq!(p.compounds.len(), 1);
    assert!(p.compounds[0].removed && p.compounds[0].bin.is_empty());
    assert_ne!(p.compounds[0].id, kid);
    assert_eq!(
        p.clip(&p.open_sheet(), pasted_id).unwrap().compound(),
        Some(p.compounds[0].id)
    );
    assert_eq!(p.pool_compounds().count(), 0);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
    f.ok(req("history.undo", json!({})));
    f.ok(req("history.undo", json!({})));
    let p = f.editor.project();
    assert_eq!(p.compounds.len(), 1);
    assert_eq!(p.compounds[0].id, kid);
    assert!(p.clip(&p.open_sheet(), hosts[0]).is_some());
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn cut_and_paste_of_nested_removed_compounds_restores_hierarchy() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let inner_hosts = nest(&mut f, &[a]);
    let outer_hosts = nest(&mut f, &[inner_hosts[0]]);
    let ids: Vec<TimelineId> = f.editor.project().compounds.iter().map(|k| k.id).collect();
    for kid in &ids {
        f.ok(req("media.compound_remove", json!({"compound": kid})));
    }
    let cut = f.ok(req("edit.cut", json!({"clips": [outer_hosts[0]]})));
    assert!(f.editor.project().compounds.is_empty());
    f.ok(req(
        "edit.paste",
        json!({
            "clips": cut.result["clips"],
            "compounds": cut.result["compounds"],
            "fps": cut.result["fps"],
            "at": 0,
        }),
    ));
    let p = f.editor.project();
    assert_eq!(p.compounds.len(), 2);
    assert!(p.compounds.iter().all(|k| k.removed && k.bin.is_empty()));
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn cut_and_paste_of_otio_imported_compound_restores_definition() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    nest(&mut f, &[a]);
    let pooled = f.editor.project().compounds[0].id;
    f.ok(req("media.compound_remove", json!({"compound": pooled})));
    let doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "T1",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let mut f2 = Fixture::new(&[(4.0, true)]);
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let imported = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    let cut = f2.ok(req("edit.cut", json!({"clips": [imported]})));
    assert!(f2.editor.project().compounds.is_empty());
    f2.ok(req(
        "edit.paste",
        json!({
            "clips": cut.result["clips"],
            "compounds": cut.result["compounds"],
            "fps": cut.result["fps"],
            "at": 0,
        }),
    ));
    let p2 = f2.editor.project();
    assert_eq!(p2.compounds.len(), 1);
    assert!(p2.compounds[0].removed && p2.compounds[0].bin.is_empty());
    assert_eq!(
        vidcut_edit::validate::violations(p2, &p2.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn cross_rate_paste_holds_edge_on_full_compound_rounding_overshoot() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 12);
    nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req(
        "timeline.new",
        json!({"name": "24fps", "own": {"fps": "24"}}),
    ));
    let r = f.ok(req("edit.append", json!({"compound": kid})));
    let on_24 = ClipId::deserialize(&r.result["clip"]).unwrap();
    assert_eq!(
        f.editor.project().clip(&f.sheet(), on_24).unwrap().duration,
        12
    );
    let copied = f.ok(req("edit.copy", json!({"clips": [on_24]})));
    let t1 = f.editor.project().timelines[0].id;
    f.ok(req("timeline.open", json!({"timeline": t1})));
    let pasted = f.ok(req(
        "edit.paste",
        json!({
            "clips": copied.result["clips"],
            "compounds": copied.result["compounds"],
            "fps": copied.result["fps"],
            "at": 20,
        }),
    ));
    let pasted_id = ClipId::deserialize(&pasted.result["clips"][0]).unwrap();
    let p = f.editor.project();
    let c = p.clip(&p.open_sheet(), pasted_id).unwrap();
    let shown = vidcut_project::pace::ClipPlay::of(p, &c).shown_range(c.duration, Some(12));
    assert_eq!((c.duration, shown), (13, (0, 12)));
    let plan = vidcut_plan::render::flatten(p, &p.open_sheet(), 20, 33).unwrap();
    assert!(
        plan.video
            .iter()
            .all(|v| !matches!(v, vidcut_plan::render::VideoPiece::Black { .. }))
    );
    let last = plan.video.last().unwrap();
    let top = last.layers().into_iter().last().unwrap().0;
    assert_eq!((plan.frames, top.position(last.frames() - 1)), (13, 11));
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn cross_rate_paste_clamps_trimmed_compound_rounding_overshoot() {
    let mut f = Fixture::new(&[]);
    let r30 = vidcut_project::time::Rational::new(30, 1).unwrap();
    let info = crate::test_support::media_info(5.0, r30, true);
    f.env = crate::test_support::FakeEnv::default().with("/media/r30.mp4", info);
    f.ok(req("timeline.set", json!({"own": {"fps": "30"}})));
    f.ok(req("media.add", json!({"paths": ["/media/r30.mp4"]})));
    let a = f.append("m1", 0, 100);
    nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    let t1 = f.editor.project().timelines[0].id;
    f.ok(req(
        "timeline.new",
        json!({"name": "24fps", "own": {"fps": "24"}}),
    ));
    let r = f.ok(req("edit.append", json!({"compound": kid})));
    let on_24 = ClipId::deserialize(&r.result["clip"]).unwrap();
    f.ok(req(
        "edit.trim",
        json!({"clip": on_24, "edge": "head", "by": 79, "ripple": true}),
    ));
    f.ok(req(
        "edit.move",
        json!({"clips": [on_24], "to": "1f", "track": "V1"}),
    ));
    let copied = f.ok(req("edit.copy", json!({"clips": [on_24]})));
    f.ok(req("timeline.open", json!({"timeline": t1})));
    let pasted = f.ok(req(
        "edit.paste",
        json!({
            "clips": copied.result["clips"],
            "compounds": copied.result["compounds"],
            "fps": copied.result["fps"],
            "at": 110,
        }),
    ));
    let pasted_id = ClipId::deserialize(&pasted.result["clips"][0]).unwrap();
    let p = f.editor.project();
    let (lo, hi) = p.clip(&p.open_sheet(), pasted_id).unwrap().shown();
    assert!(lo >= 0 && hi <= 100);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn nested_cross_rate_decompose_holds_edge_on_inner_compound_rounding_overshoot() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 12);
    nest(&mut f, &[a]);
    let kid_b = f.editor.project().compounds[0].id;
    let t1 = f.editor.project().timelines[0].id;
    f.ok(req(
        "timeline.new",
        json!({"name": "24fps", "own": {"fps": "24"}}),
    ));
    let r_b = f.ok(req("edit.append", json!({"compound": kid_b})));
    let c_b = ClipId::deserialize(&r_b.result["clip"]).unwrap();
    nest(&mut f, &[c_b]);
    let kid_a = f
        .editor
        .project()
        .compounds
        .iter()
        .find(|k| k.id != kid_b)
        .unwrap()
        .id;
    f.ok(req("timeline.open", json!({"timeline": t1})));
    let r_a = f.ok(req("edit.overwrite", json!({"compound": kid_a, "at": 20})));
    let c_a = ClipId::deserialize(&r_a.result["clip"]).unwrap();
    let dec = f.ok(req("edit.decompose", json!({"clips": [c_a]})));
    let out_b = ClipId::deserialize(&dec.result["clips"][0]).unwrap();
    let p = f.editor.project();
    let c = p.clip(&p.open_sheet(), out_b).unwrap();
    assert_eq!(c.compound(), Some(kid_b));
    let shown = vidcut_project::pace::ClipPlay::of(p, &c).shown_range(c.duration, Some(12));
    assert_eq!((c.duration, shown), (13, (0, 12)));
    let plan = vidcut_plan::render::flatten(p, &p.open_sheet(), 20, 33).unwrap();
    assert!(
        plan.video
            .iter()
            .all(|v| !matches!(v, vidcut_plan::render::VideoPiece::Black { .. }))
    );
    let last = plan.video.last().unwrap();
    let top = last.layers().into_iter().last().unwrap().0;
    assert_eq!((plan.frames, top.position(last.frames() - 1)), (13, 11));
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn placing_one_frame_high_fps_compound_on_lower_fps_refuses_zero_duration() {
    let mut f = Fixture::new(&[]);
    let r60 = vidcut_project::time::Rational::new(60, 1).unwrap();
    let info = crate::test_support::media_info(1.0, r60, true);
    f.env = crate::test_support::FakeEnv::default().with("/media/r60.mp4", info);
    f.ok(req("timeline.set", json!({"own": {"fps": "60"}})));
    f.ok(req("media.add", json!({"paths": ["/media/r60.mp4"]})));
    let a = f.append("m1", 0, 1);
    nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req(
        "timeline.new",
        json!({"name": "24fps", "own": {"fps": "24"}}),
    ));
    let err = f.err(req("edit.append", json!({"compound": kid})));
    assert!(err.message.contains("shorter than one timeline frame"));
    assert_eq!(
        vidcut_edit::validate::violations(f.editor.project(), &f.sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn cross_project_paste_allocates_fresh_compound_id_without_future_collision() {
    let mut a = Fixture::new(&[(4.0, true)]);
    let mut last = a.append("m1", 0, 10);
    for _ in 1..11 {
        last = a.append("m1", 0, 10);
    }
    let hosts = nest(&mut a, &[last]);
    let src_kid = a.editor.project().compounds[0].id;
    assert_eq!(src_kid.to_string(), "t2");
    let copied = a.ok(req("edit.copy", json!({"clips": [hosts[0]]})));

    let mut b = Fixture::new(&[(4.0, true)]);
    b.ok(req(
        "edit.paste",
        json!({
            "clips": copied.result["clips"],
            "compounds": copied.result["compounds"],
            "fps": copied.result["fps"],
            "at": 0,
        }),
    ));
    for _ in 0..4 {
        let clip_id = b.append("m1", 0, 10);
        nest(&mut b, &[clip_id]);
    }
    let p = b.editor.project();
    assert_eq!(p.compounds.len(), 5);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn cross_project_paste_with_same_compound_id_keeps_both_definitions() {
    let mut a = Fixture::new(&[(4.0, true)]);
    let ca = a.append("m1", 0, 20);
    let hosts_a = serde_json::from_value::<Vec<String>>(
        a.ok(req(
            "edit.compound",
            json!({"clips": [ca], "name": "From A"}),
        ))
        .result["clips"]
            .clone(),
    )
    .unwrap();
    let kid_a = a.editor.project().compounds[0].id;
    let copied = a.ok(req("edit.copy", json!({"clips": [hosts_a[0]]})));

    let mut b = Fixture::new(&[(4.0, true)]);
    let cb = b.append("m1", 0, 50);
    b.ok(req(
        "edit.compound",
        json!({"clips": [cb], "name": "From B"}),
    ));
    let kid_b = b.editor.project().compounds[0].id;
    assert_eq!(kid_b, kid_a);

    let pasted = b.ok(req(
        "edit.paste",
        json!({
            "clips": copied.result["clips"],
            "compounds": copied.result["compounds"],
            "fps": copied.result["fps"],
            "at": 60,
        }),
    ));
    let pasted_id = ClipId::deserialize(&pasted.result["clips"][0]).unwrap();
    let p = b.editor.project();
    assert_eq!(p.compounds.len(), 2);
    let b_def = p.compound(kid_b).unwrap();
    assert_eq!(
        (b_def.name.as_str(), b_def.frames, b_def.removed),
        ("From B", 50, false)
    );
    let pasted_clip = p.clip(&p.open_sheet(), pasted_id).unwrap();
    let pasted_kid = pasted_clip.compound().unwrap();
    assert_ne!(pasted_kid, kid_b);
    let a_def = p.compound(pasted_kid).unwrap();
    assert_eq!(
        (a_def.name.as_str(), a_def.frames, a_def.removed),
        ("From A", 20, true)
    );
    assert_eq!(pasted_clip.duration, 20);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn repeated_paste_of_removed_compound_shares_restored_definition() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 20);
    let hosts = nest(&mut f, &[a]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req("media.compound_remove", json!({"compound": kid})));
    let cut = f.ok(req("edit.cut", json!({"clips": [hosts[0]]})));
    let p1 = f.ok(req(
        "edit.paste",
        json!({
            "clips": cut.result["clips"],
            "compounds": cut.result["compounds"],
            "fps": cut.result["fps"],
            "at": 0,
        }),
    ));
    let p2 = f.ok(req(
        "edit.paste",
        json!({
            "clips": cut.result["clips"],
            "compounds": cut.result["compounds"],
            "fps": cut.result["fps"],
            "at": 50,
        }),
    ));
    let c1 = ClipId::deserialize(&p1.result["clips"][0]).unwrap();
    let c2 = ClipId::deserialize(&p2.result["clips"][0]).unwrap();
    let p = f.editor.project();
    assert_eq!(p.compounds.len(), 1);
    assert_eq!(
        p.clip(&p.open_sheet(), c1).unwrap().compound(),
        p.clip(&p.open_sheet(), c2).unwrap().compound()
    );
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

fn strip_otio_ids(doc: &mut Value) {
    doc.as_object_mut().unwrap().remove("metadata");
    for track in doc["tracks"]["children"].as_array_mut().unwrap() {
        for item in track["children"].as_array_mut().unwrap() {
            if let Some(meta) = item["metadata"].as_object_mut() {
                meta.remove("vidcut");
                if let Some(ed) = meta.get_mut("Resolve_OTIO").and_then(Value::as_object_mut) {
                    ed.remove("Sequence ID");
                }
            }
        }
    }
}

fn audio_only_fixture() -> Fixture {
    let mut f = Fixture::new(&[]);
    let mut info = crate::test_support::media_info(
        4.0,
        vidcut_project::time::Rational::new(25, 1).unwrap(),
        true,
    );
    info.video = None;
    f.env = crate::test_support::FakeEnv::default().with("/media/a.wav", info);
    f.ok(req("media.add", json!({"paths": ["/media/a.wav"]})));
    f
}

#[test]
fn pasting_copied_foreign_compound_into_itself_while_open_is_refused() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    nest(&mut f, &[a]);
    let mut doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "T1",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    strip_otio_ids(&mut doc);
    let mut f2 = Fixture::new(&[(4.0, true)]);
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let imported = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    assert!(!f2.editor.project().compounds[0].sequence_id.is_empty());
    let copied = f2.ok(req("edit.copy", json!({"clips": [imported]})));
    f2.ok(req("compound.open", json!({"clip": imported})));
    let inner = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    f2.ok(req("picture.set", json!({"clips": [inner], "zoom": 1.5})));
    let err = f2.err(req(
        "edit.paste",
        json!({
            "clips": copied.result["clips"],
            "compounds": copied.result["compounds"],
            "fps": copied.result["fps"],
            "at": 0,
        }),
    ));
    assert!(err.message.contains("cannot hold itself"));
    let p2 = f2.editor.project();
    assert_eq!(p2.compounds.len(), 1);
    assert_eq!(
        vidcut_edit::validate::violations(p2, &p2.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn pasting_copied_audio_only_foreign_compound_into_itself_while_open_is_refused() {
    let mut f = audio_only_fixture();
    let ac = f.append_on("m1", "A1", 0, 30);
    nest(&mut f, &[ac]);
    let mut doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "T1",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    strip_otio_ids(&mut doc);
    let mut f2 = audio_only_fixture();
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let imported = f2
        .editor
        .project()
        .tracks(&f2.sheet())
        .iter()
        .flat_map(|t| t.clips)
        .find(|c| c.compound().is_some())
        .unwrap()
        .id;
    let copied = f2.ok(req("edit.copy", json!({"clips": [imported]})));
    f2.ok(req("compound.open", json!({"clip": imported})));
    let err = f2.err(req(
        "edit.paste",
        json!({
            "clips": copied.result["clips"],
            "compounds": copied.result["compounds"],
            "fps": copied.result["fps"],
            "at": 0,
        }),
    ));
    assert!(err.message.contains("cannot hold itself"));
    let p2 = f2.editor.project();
    assert_eq!(p2.compounds.len(), 1);
    assert_eq!(
        vidcut_edit::validate::violations(p2, &p2.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn timeline_import_append_refuses_foreign_compound_without_sequence_id_while_open() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    nest(&mut f, &[a]);
    let mut doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "T1",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    strip_otio_ids(&mut doc);
    let mut f2 = Fixture::new(&[(4.0, true)]);
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let imported = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    f2.ok(req("compound.open", json!({"clip": imported})));
    let err = f2.err(req(
        "timeline.import",
        json!({"otio": doc, "mode": "append"}),
    ));
    assert!(err.message.contains("hold itself"));
}

#[test]
fn edit_paste_refuses_compound_with_empty_sequence_id() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 20);
    let hosts = nest(&mut f, &[a]);
    let copied = f.ok(req("edit.copy", json!({"clips": [hosts[0]]})));
    let mut compounds = copied.result["compounds"].as_array().unwrap().clone();
    compounds[0]["sequence_id"] = json!("");
    let err = f.err(req(
        "edit.paste",
        json!({
            "clips": copied.result["clips"],
            "compounds": compounds,
            "fps": copied.result["fps"],
            "at": 30,
        }),
    ));
    assert!(err.message.contains("sequence_id is empty"));
}

fn strip_all_stack_metadata(v: &mut Value) {
    if let Some(o) = v.as_object_mut() {
        if o.get("OTIO_SCHEMA")
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("Stack"))
        {
            o.remove("metadata");
        }
        if let Some(ch) = o.get_mut("children").and_then(Value::as_array_mut) {
            for child in ch {
                strip_all_stack_metadata(child);
            }
        }
    }
}

#[test]
fn timeline_import_append_refuses_nested_generic_stack_without_sequence_type_while_open() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 40);
    let inner = nest(&mut f, &[a]);
    nest(&mut f, &[inner[0]]);
    let mut doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "T1",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    doc.as_object_mut().unwrap().remove("metadata");
    strip_all_stack_metadata(&mut doc["tracks"]);
    let mut f2 = Fixture::new(&[(4.0, true)]);
    f2.ok(req("timeline.import", json!({"otio": doc})));
    let outer = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    f2.ok(req("compound.open", json!({"clip": outer})));
    let inner_clip = f2.editor.project().tracks(&f2.sheet()).at(0).clips[0].id;
    f2.ok(req("compound.open", json!({"clip": inner_clip})));
    let err = f2.err(req(
        "timeline.import",
        json!({"otio": doc, "mode": "append"}),
    ));
    assert!(err.message.contains("hold itself"));
}

#[test]
fn empty_imported_compound_stack_opens_without_missing_clips_error() {
    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": "T1",
        "global_start_time": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 90000.0},
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "children": [{
                "OTIO_SCHEMA": "Track.1",
                "name": "Video 1",
                "kind": "Video",
                "children": [{
                    "OTIO_SCHEMA": "Stack.1",
                    "name": "Empty CC",
                    "metadata": {"Resolve_OTIO": {"Sequence Type": "Compound Clip", "Sequence Fps": 25.0}},
                    "source_range": {
                        "OTIO_SCHEMA": "TimeRange.1",
                        "start_time": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 0.0},
                        "duration": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 40.0}
                    },
                    "children": [{
                        "OTIO_SCHEMA": "Track.1",
                        "name": "Video 1",
                        "kind": "Video",
                        "children": [{
                            "OTIO_SCHEMA": "Gap.1",
                            "source_range": {
                                "OTIO_SCHEMA": "TimeRange.1",
                                "start_time": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 0.0},
                                "duration": {"OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 40.0}
                            }
                        }]
                    }]
                }]
            }]
        }
    });
    let mut f = Fixture::new(&[]);
    f.ok(req("timeline.import", json!({"otio": doc})));
    let clip = f.editor.project().tracks(&f.sheet()).at(0).clips[0].id;
    f.ok(req("compound.open", json!({"clip": clip})));
    let p = f.editor.project();
    assert_eq!(p.compound_path.len(), 1);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
    f.ok(req("history.undo", json!({})));
    let p = f.editor.project();
    assert!(p.compound_path.is_empty());
    assert!(p.compounds[0].sheet.tracks.is_empty());
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
    f.ok(req("history.redo", json!({})));
    let p = f.editor.project();
    assert_eq!(p.compound_path.len(), 1);
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn timeline_as_take_selector_and_refuses_self_nesting() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, false)]);
    let t1 = f.editor.project().open_id().unwrap();
    let c1 = f.append("m1", 0, 40);
    f.ok(req("timeline.new", json!({"name": "Insert"})));
    let t2 = f.editor.project().open_id().unwrap();
    f.append("m2", 0, 30);
    f.ok(req("timeline.open", json!({"timeline": t1})));
    f.ok(req("take.add", json!({"clip": c1, "timeline": t2})));
    let p = f.editor.project();
    assert_eq!(p.clip(&p.open_sheet(), c1).unwrap().compound(), Some(t2));
    assert_eq!(
        p.clip(&p.open_sheet(), c1)
            .unwrap()
            .takes
            .as_ref()
            .unwrap()
            .list
            .len(),
        2
    );
    let a1 = &track(p, &p.open_sheet(), "A1").unwrap().clips[0];
    assert_eq!(a1.compound(), Some(t2));
    let err = f.err(req("take.add", json!({"clip": c1, "timeline": t1})));
    assert!(err.message.contains("itself"));
    f.ok(req("take.select", json!({"clip": c1, "take": 1})));
    f.ok(req("timeline.delete", json!({"timeline": t2})));
    assert_eq!(
        f.editor
            .project()
            .clip(&f.sheet(), c1)
            .unwrap()
            .takes
            .as_ref()
            .unwrap()
            .list
            .len(),
        1
    );
    assert_eq!(
        vidcut_edit::validate::violations(f.editor.project(), &f.sheet()),
        Vec::<String>::new()
    );
}

#[test]
fn create_timeline_using_selected_clips_mixes_timelines_compounds_and_media() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let t1 = f.editor.project().open_id().unwrap();
    let c1 = f.append("m1", 0, 60);
    let c2 = f.append("m1", 0, 40);
    nest(&mut f, &[c2]);
    let kid = f.editor.project().compounds[0].id;
    f.ok(req("marks.set", json!({"in": "10f", "out": "40f"})));
    f.ok(req(
        "media.marks.set",
        json!({"compound": kid, "in": "5f", "out": "25f"}),
    ));
    f.ok(req(
        "media.marks.set",
        json!({"media": "m1", "in": "10f", "out": "25f"}),
    ));
    let _ = c1;
    f.ok(req(
        "timeline.new",
        json!({
            "name": "Assembly",
            "clips": [{"timeline": t1}, {"compound": kid}, {"media": "m1"}],
            "use_marks": true,
        }),
    ));
    let v1 = &track(f.editor.project(), &f.sheet(), "V1").unwrap().clips;
    assert_eq!(v1.len(), 3);
    assert_eq!(
        (v1[0].compound(), v1.at(0).start, v1[0].duration),
        (Some(t1), 0, 30)
    );
    assert_eq!(
        (v1[1].compound(), v1.at(1).start, v1[1].duration),
        (Some(kid), 30, 20)
    );
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    assert_eq!(
        (v1[2].media(), v1.at(2).start, v1[2].duration),
        (Some(m1), 50, 15)
    );
    assert_eq!(
        vidcut_edit::validate::violations(f.editor.project(), &f.sheet()),
        Vec::<String>::new()
    );
    f.ok(req(
        "timeline.new",
        json!({
            "name": "Full",
            "clips": [{"timeline": t1}],
            "use_marks": false,
        }),
    ));
    assert_eq!(
        track(f.editor.project(), &f.sheet(), "V1").unwrap().clips[0].duration,
        100
    );
}

#[test]
fn mark_clip_and_match_frame_on_nested_timelines() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let t1 = f.editor.project().open_id().unwrap();
    f.append("m1", 10, 40);
    f.ok(req("timeline.new", json!({"name": "Mid"})));
    let t2 = f.editor.project().open_id().unwrap();
    f.ok(req("edit.append", json!({"timeline": t1})));
    f.ok(req("timeline.new", json!({"name": "Host"})));
    f.ok(req(
        "edit.append",
        json!({"timeline": t2, "range": "5f..25f"}),
    ));
    let host_clip = track(f.editor.project(), &f.sheet(), "V1").unwrap().clips[0].id;

    f.ok(req(
        "marks.clip",
        json!({"timeline": t2, "at": "10f", "auto_select": true}),
    ));
    let t2_marks = f
        .editor
        .project()
        .timeline_contents()
        .find(|(t, _)| t.id == t2)
        .unwrap()
        .1
        .marks;
    assert_eq!((t2_marks.mark_in, t2_marks.mark_out), (Some(0), Some(30)));

    let outer = vidcut_edit::ops::match_frame::source_of(
        f.editor.project(),
        &f.sheet(),
        host_clip,
        7,
        false,
    )
    .unwrap();
    assert_eq!(
        outer.opens,
        vidcut_edit::ops::match_frame::Opens::Timeline(t2)
    );
    assert_eq!(outer.frame, 12);
    assert_eq!(
        (outer.marks.mark_in, outer.marks.mark_out),
        (Some(5), Some(25))
    );

    let leaf = vidcut_edit::ops::match_frame::source_of(
        f.editor.project(),
        &f.sheet(),
        host_clip,
        7,
        true,
    )
    .unwrap();
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    assert_eq!(leaf.opens, vidcut_edit::ops::match_frame::Opens::Media(m1));
    assert_eq!(leaf.frame, 22);

    let k2 = f.editor.project().played(t2).unwrap();
    assert_eq!(
        vidcut_edit::ops::match_frame::compound_on_timeline(
            f.editor.project(),
            &f.sheet(),
            k2,
            12,
            0
        )
        .unwrap(),
        7
    );
}

#[test]
fn decompose_nested_timeline_places_subtitles_and_inserts_on_collision() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let t1 = f.editor.project().open_id().unwrap();
    f.append("m1", 0, 60);
    f.ok(req(
        "subtitles.add",
        json!({"at": "10f", "duration": "20f", "text": "Nested Line"}),
    ));
    f.ok(req("timeline.new", json!({"name": "Host"})));
    f.ok(req(
        "subtitles.add",
        json!({"at": "10f", "duration": "15f", "text": "Host Line"}),
    ));
    f.ok(req(
        "edit.append",
        json!({"timeline": t1, "range": "5f..45f"}),
    ));
    let nested = track(f.editor.project(), &f.sheet(), "V1").unwrap().clips[0].id;
    f.ok(req("edit.decompose", json!({"clips": [nested]})));
    let p = f.editor.project();
    assert_eq!(p.subtitles(&p.open_sheet()).len(), 2);
    assert_eq!(p.subtitles(&p.open_sheet())[0].cues.len(), 1);
    assert_eq!(p.subtitles(&p.open_sheet())[0].cues[0].text, "Nested Line");
    assert_eq!(
        (
            p.subtitles(&p.open_sheet())[0].cues[0].start,
            p.subtitles(&p.open_sheet())[0].cues[0].duration
        ),
        (5, 20)
    );
    assert_eq!(p.subtitles(&p.open_sheet())[1].cues[0].text, "Host Line");
    assert_eq!(
        vidcut_edit::validate::violations(p, &p.open_sheet()),
        Vec::<String>::new()
    );
}
