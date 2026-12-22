use serde::Deserialize;
use serde_json::json;
use vidcut_project::model::ChangedId;

use crate::test_support::{self, Fixture, row};
use vidcut_base::error::ErrorCode;
use vidcut_project::lookup;
use vidcut_project::model::{ClipId, FilterMethod, WindowMethod};

fn fixture() -> Fixture {
    Fixture::new(&[(10.0, true), (4.0, true), (8.0, false)])
}

fn three_clips() -> Fixture {
    three_clips_with_ids().0
}

fn three_clips_with_ids() -> (Fixture, [ClipId; 3]) {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 100);
    let c3 = f.append("m2", 10, 60);
    let c5 = f.append("m1", 100, 150);
    (f, [c1, c3, c5])
}

fn a1_first(f: &Fixture) -> ClipId {
    f.track("A1")[0].0
}

fn req(method: &str, params: serde_json::Value) -> serde_json::Value {
    json!({ "method": method, "params": params })
}

#[test]
fn append_places_clips_back_to_back() {
    let (f, [c1, c3, c5]) = three_clips_with_ids();
    assert_eq!(
        f.v1(),
        vec![
            row(c1, 0, 100, 0),
            row(c3, 100, 50, 10),
            row(c5, 150, 50, 100)
        ]
    );
}

#[test]
fn the_smart_indicator_is_red_without_media_past_the_edit() {
    let mut f = three_clips();
    f.append("m2", 0, 100);
    f.append("m1", 100, 150);
    let p = f.editor.project();
    let red: Vec<i64> = [0, 100, 150, 200, 300, 350]
        .into_iter()
        .filter(|&e| !lookup::edit_has_handles(p, &p.open_sheet(), e))
        .collect();
    assert_eq!(red, vec![0, 200, 300]);
}

#[test]
fn smart_insert_uses_the_nearest_edit() {
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    let r = f.ok(req(
        "edit.smart_insert",
        json!({"media": "m3", "range": "0f..20f", "playhead": 110}),
    ));
    assert_eq!(r.result["at"], 100);
    let v1 = f.v1();
    assert_eq!(v1.len(), 4);
    assert_eq!(v1[1].0.to_string(), "c7");
    assert_eq!(
        v1,
        vec![
            row(c1, 0, 100, 0),
            row(v1[1].0, 100, 20, 0),
            row(c3, 120, 50, 10),
            row(c5, 170, 50, 100)
        ]
    );
    let r = f.ok(req(
        "edit.smart_insert",
        json!({"media": "m3", "range": "0f..5f", "playhead": "145f"}),
    ));
    assert_eq!(r.result["at"], 170);
}

#[test]
fn insert_at_splits_the_clip_under_it() {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 100);
    f.ok(req(
        "edit.insert",
        json!({"media": "m2", "range": "0f..10f", "at": 40}),
    ));
    let v1 = f.v1();
    assert_eq!(v1.len(), 3);
    assert_eq!(
        (v1[1].0.to_string().as_str(), v1[2].0.to_string().as_str()),
        ("c3", "c5")
    );
    assert_eq!(
        v1,
        vec![
            row(c1, 0, 40, 0),
            row(v1[1].0, 40, 10, 0),
            row(v1[2].0, 50, 60, 40)
        ]
    );
}

#[test]
fn move_inserts_at_an_edit_and_closes_the_gap() {
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req("edit.move", json!({"clips": "c5", "to": 0})));
    assert_eq!(
        f.v1(),
        vec![
            row(c5, 0, 50, 100),
            row(c1, 50, 100, 0),
            row(c3, 150, 50, 10)
        ]
    );
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req("edit.move", json!({"clips": "c1", "to": "end"})));
    assert_eq!(
        f.v1(),
        vec![
            row(c3, 0, 50, 10),
            row(c5, 50, 50, 100),
            row(c1, 100, 100, 0)
        ]
    );
    let mut f = three_clips();
    f.err(req("edit.move", json!({"clips": "c1", "to": 50})));
}

#[test]
fn trim_without_ripple_overwrites_neighbors() {
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req(
        "edit.trim",
        json!({"clip": "c1", "edge": "tail", "by": 10, "ripple": false}),
    ));
    assert_eq!(
        f.v1(),
        vec![
            row(c1, 0, 110, 0),
            row(c3, 110, 40, 20),
            row(c5, 150, 50, 100)
        ]
    );
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req(
        "edit.trim",
        json!({"clip": "c3", "edge": "head", "by": -10, "ripple": false}),
    ));
    assert_eq!(
        f.v1(),
        vec![row(c1, 0, 90, 0), row(c3, 90, 60, 0), row(c5, 150, 50, 100)]
    );
}

#[test]
fn a_roll_moves_the_cut_and_keeps_the_timeline() {
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req(
        "edit.roll",
        json!({"clip": "c1", "edge": "tail", "by": 10}),
    ));
    assert_eq!(
        f.v1(),
        vec![
            row(c1, 0, 110, 0),
            row(c3, 110, 40, 20),
            row(c5, 150, 50, 100)
        ]
    );
}

#[test]
fn a_slip_shows_other_frames_in_the_same_place() {
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req("edit.slip", json!({"clip": "c3", "by": 5})));
    assert_eq!(
        f.v1(),
        vec![
            row(c1, 0, 100, 0),
            row(c3, 100, 50, 15),
            row(c5, 150, 50, 100)
        ]
    );
}

#[test]
fn a_slide_moves_the_clip_between_its_neighbors() {
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req("edit.slide", json!({"clips": "c3", "by": 10})));
    assert_eq!(
        f.v1(),
        vec![
            row(c1, 0, 110, 0),
            row(c3, 110, 50, 10),
            row(c5, 160, 40, 110)
        ]
    );
}

#[test]
fn a_clip_heard_only_past_its_picture_keeps_its_audio() {
    let (mut f, [c1, c3, _]) = three_clips_with_ids();
    f.ok(req(
        "edit.audio_roll",
        json!({"clip": "c5", "edge": "head", "by": 6}),
    ));
    f.ok(req(
        "edit.audio_roll",
        json!({"clip": "c1", "edge": "tail", "by": 50}),
    ));
    let range = |f: &crate::test_support::Fixture, c: ClipId| f.sound(c);
    assert_eq!(
        range(&f, c3),
        Some((150, 156)),
        "heard only past its picture"
    );
    f.ok(req("edit.delete", json!({"clips": "c5"})));
    assert_eq!(
        (range(&f, c1), range(&f, c3)),
        (Some((0, 150)), Some((150, 156)))
    );
}

#[test]
fn a_clip_moved_to_another_track_is_modified() {
    let (mut f, [_, _, c5]) = three_clips_with_ids();
    let c6 = f.track("A1")[2].0;
    let r = f.ok(req(
        "edit.move",
        json!({"clips": "c5", "to": "150f", "track": "V2"}),
    ));
    assert_eq!(r.changes.modified, [c5, c6].map(ChangedId::Clip));
}

#[test]
fn a_linked_sound_changes_track_by_the_count_of_its_picture() {
    let mut f = Fixture::new(&[(10.0, true), (20.0, true)]);
    let pic = f.append("m1", 0, 71);
    let a_pic = a1_first(&f);
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req("track.add", json!({"kind": "audio", "count": 2})));
    for t in ["A1", "A2"] {
        let at = json!({"media": "m2", "audio_only": true, "track": t, "range": "200f..309f", "at": "86f", "use_marks": false});
        f.ok(req("edit.overwrite", at));
    }
    let a1_clip = f.track("A1")[1].0;
    let a2_clip = f.track("A2")[0].0;
    let moved = json!({"clips": [pic], "to": 94, "mode": "overwrite", "track": "V2"});
    f.ok(req("edit.move", moved));
    assert_eq!(f.track("A1"), vec![row(a1_clip, 86, 109, 200)]);
    let a2 = f.track("A2");
    assert_eq!(a2.len(), 3);
    assert_eq!(a2[2].0.to_string(), "c6");
    assert_eq!(
        a2,
        vec![
            row(a2_clip, 86, 8, 200),
            row(a_pic, 94, 71, 0),
            row(a2[2].0, 165, 30, 279)
        ]
    );
    assert_eq!(f.track("A3"), vec![]);
}

#[test]
fn a_film_stock_stays_custom_when_its_value_comes_back() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let c1 = f.append("m1", 0, 100);
    f.ok(req(
        "effects.add",
        json!({"clips": "c1", "kind": "film_grain"}),
    ));
    for texture in [0.6, 0.704] {
        f.ok(req(
            "effects.set",
            json!({"clip": "c1", "effect": 0, "texture": texture}),
        ));
    }
    let kind = (f.editor.project().clip(&f.sheet(), c1))
        .and_then(|c| c.picture.clone())
        .map(|p| p.effects[0].kind.clone());
    let Some(vidcut_project::model::EffectKind::FilmGrain(g)) = kind else {
        panic!("a film grain");
    };
    assert_eq!(g.preset(), vidcut_project::model::GrainPreset::Custom);
}

#[test]
fn dry_run_reports_without_committing() {
    let (mut f, [_, c3, c5]) = three_clips_with_ids();
    let a1 = f.track("A1");
    let (c4, c6) = (a1[1].0, a1[2].0);
    let before = f.editor.project().clone();
    let r = f.ok(json!({"method": "edit.delete", "params": {"clips": "c3", "dry_run": true}}));
    assert!(r.dry_run);
    assert_eq!(r.changes.deleted, [c3, c4].map(ChangedId::Clip));
    assert_eq!(r.changes.modified, [c5, c6].map(ChangedId::Clip));
    assert_eq!(f.editor.project(), &before);
}

#[test]
fn a_portrait_phone_clip_makes_a_portrait_project() {
    let mut info = crate::test_support::media_info(
        2.0,
        vidcut_project::time::Rational::new(30, 1).unwrap(),
        true,
    );
    info.video.as_mut().unwrap().rotation = 90;
    let mut f = Fixture::new(&[]);
    f.env = std::mem::take(&mut f.env).with("/media/phone.mp4", info);
    let mut settings = f.editor.project().settings.clone();
    settings.auto_format = true;
    f.editor = vidcut_edit::Editor::new(vidcut_project::Project::new(settings), Default::default());
    f.ok(req("media.add", json!({"paths": ["/media/phone.mp4"]})));
    let s = &f.editor.project().settings;
    assert_eq!((s.width, s.height), (1080, 1920));
}

fn pan_of(f: &Fixture, clip: ClipId) -> f64 {
    let p = f.editor.project();
    p.clip(&p.open_sheet(), clip)
        .unwrap()
        .audio
        .as_ref()
        .unwrap()
        .pan
}

#[test]
fn clip_set_keeps_a_pan() {
    let mut f = three_clips();
    f.ok(req("clip.set", json!({"clips": "c2", "pan": -37.5})));
    assert_eq!(pan_of(&f, a1_first(&f)), -37.5);
}

#[test]
fn clip_set_puts_a_pan_past_the_edge_at_the_edge() {
    let mut f = three_clips();
    f.ok(req("clip.set", json!({"clips": "c2", "pan": 100.5})));
    assert_eq!(pan_of(&f, a1_first(&f)), 100.0);
}

fn equalizer_of(f: &Fixture, clip: ClipId) -> Option<vidcut_project::model::Equalizer> {
    let p = f.editor.project();
    p.clip(&p.open_sheet(), clip)
        .unwrap()
        .audio
        .as_ref()
        .unwrap()
        .equalizer
        .clone()
}

#[test]
fn clip_set_puts_on_a_flat_equalizer() {
    let mut f = three_clips();
    f.ok(req("clip.set", json!({"clips": "c2", "equalizer": {}})));
    assert_eq!(
        equalizer_of(&f, a1_first(&f)),
        Some(vidcut_project::equalizer::first())
    );
}

#[test]
fn clip_set_changes_one_band_of_the_equalizer() {
    let mut f = three_clips();
    let bands = json!({"bands": [{"band": 2, "gain": -6.0}]});
    f.ok(req("clip.set", json!({"clips": "c2", "equalizer": bands})));
    assert_eq!(equalizer_of(&f, a1_first(&f)).unwrap().bands[1].gain, -6.0);
}

#[test]
fn clip_set_keeps_the_other_bands_of_the_equalizer() {
    let mut f = three_clips();
    let one = json!({"bands": [{"band": 2, "gain": -6.0}]});
    let two = json!({"bands": [{"band": 3, "gain": 4.0}]});
    f.ok(req("clip.set", json!({"clips": "c2", "equalizer": one})));
    f.ok(req("clip.set", json!({"clips": "c2", "equalizer": two})));
    assert_eq!(equalizer_of(&f, a1_first(&f)).unwrap().bands[1].gain, -6.0);
}

#[test]
fn clip_set_null_takes_the_equalizer_off() {
    let mut f = three_clips();
    f.ok(req("clip.set", json!({"clips": "c2", "equalizer": {}})));
    f.ok(req("clip.set", json!({"clips": "c2", "equalizer": null})));
    assert_eq!(equalizer_of(&f, a1_first(&f)), None);
}

#[test]
fn clip_set_refuses_a_band_seven_and_changes_nothing() {
    let mut f = three_clips();
    let bands = json!({"bands": [{"band": 7, "gain": 1.0}]});
    f.err(req("clip.set", json!({"clips": "c2", "equalizer": bands})));
    assert_eq!(equalizer_of(&f, a1_first(&f)), None);
}

fn leveler_of(f: &Fixture, clip: ClipId) -> Option<vidcut_project::model::DialogueLeveler> {
    let p = f.editor.project();
    p.clip(&p.open_sheet(), clip)
        .unwrap()
        .audio
        .as_ref()
        .unwrap()
        .dialogue_leveler
}

#[test]
fn clip_set_keeps_a_dialogue_leveler() {
    let mut f = three_clips();
    let l = json!({"lift_soft": true, "preset": "more_lift_for_low_levels"});
    f.ok(req(
        "clip.set",
        json!({"clips": "c2", "dialogue_leveler": l}),
    ));
    assert!(leveler_of(&f, a1_first(&f)).unwrap().lift_soft);
}

#[test]
fn clip_set_null_takes_the_dialogue_leveler_off() {
    let mut f = three_clips();
    f.ok(req(
        "clip.set",
        json!({"clips": "c2", "dialogue_leveler": {}}),
    ));
    f.ok(req(
        "clip.set",
        json!({"clips": "c2", "dialogue_leveler": null}),
    ));
    assert_eq!(leveler_of(&f, a1_first(&f)), None);
}

#[test]
fn clip_set_refuses_an_output_gain_past_six_db() {
    let mut f = three_clips();
    let l = json!({"output_gain_db": 6.5});
    f.err(req(
        "clip.set",
        json!({"clips": "c2", "dialogue_leveler": l}),
    ));
}

fn compressor_of(f: &Fixture, clip: ClipId) -> Option<vidcut_project::model::ClipCompressor> {
    f.editor
        .project()
        .clip(&f.sheet(), clip)
        .unwrap()
        .audio
        .as_ref()
        .unwrap()
        .compressor
}

#[test]
fn clip_set_puts_on_the_usual_compressor() {
    let mut f = three_clips();
    f.ok(req("clip.set", json!({"clips": "c2", "compressor": {}})));
    assert_eq!(
        compressor_of(&f, a1_first(&f)),
        Some(vidcut_project::compressor::first())
    );
}

#[test]
fn clip_set_null_takes_the_compressor_off() {
    let mut f = three_clips();
    f.ok(req("clip.set", json!({"clips": "c2", "compressor": {}})));
    f.ok(req("clip.set", json!({"clips": "c2", "compressor": null})));
    assert_eq!(compressor_of(&f, a1_first(&f)), None);
}

#[test]
fn clip_set_refuses_a_ratio_past_twenty() {
    let mut f = three_clips();
    let c = json!({"ratio": 21.0});
    f.err(req("clip.set", json!({"clips": "c2", "compressor": c})));
}

fn noise_of(f: &Fixture, clip: ClipId) -> Option<vidcut_project::model::NoiseReduction> {
    f.editor
        .project()
        .clip(&f.sheet(), clip)
        .unwrap()
        .audio
        .as_ref()
        .unwrap()
        .noise_reduction
}

#[test]
fn clip_set_puts_on_the_usual_noise_reduction() {
    let mut f = three_clips();
    f.ok(req(
        "clip.set",
        json!({"clips": "c2", "noise_reduction": {}}),
    ));
    assert_eq!(
        noise_of(&f, a1_first(&f)),
        Some(vidcut_project::noise_reduction::first())
    );
}

#[test]
fn clip_set_null_takes_the_noise_reduction_off() {
    let mut f = three_clips();
    f.ok(req(
        "clip.set",
        json!({"clips": "c2", "noise_reduction": {}}),
    ));
    f.ok(req(
        "clip.set",
        json!({"clips": "c2", "noise_reduction": null}),
    ));
    assert_eq!(noise_of(&f, a1_first(&f)), None);
}

#[test]
fn clip_set_refuses_a_level_past_eighteen_db() {
    let mut f = three_clips();
    let n = json!({"level_db": 19.0});
    f.err(req(
        "clip.set",
        json!({"clips": "c2", "noise_reduction": n}),
    ));
}

#[test]
fn splitting_inside_an_l_cut_resets_it() {
    let (mut f, [c1, _, _]) = three_clips_with_ids();
    f.ok(req(
        "edit.audio_roll",
        json!({"clip": "c1", "edge": "tail", "by": 10}),
    ));
    f.ok(req("edit.split", json!({"at": 105})));
    let p = f.editor.project();
    assert_eq!(f.sound(c1), Some((0, 105)));
    assert!(vidcut_edit::validate::violations(p, &p.open_sheet()).is_empty());
}

#[test]
fn joining_at_the_playhead_undoes_a_split() {
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req("edit.split", json!({"at": 40})));
    let r = f.ok(req("edit.join", json!({"at": 40})));
    assert_eq!(r.result["joined"], json!(["c1", "c2"]));
    assert_eq!(
        f.v1(),
        vec![
            row(c1, 0, 100, 0),
            row(c3, 100, 50, 10),
            row(c5, 150, 50, 100)
        ]
    );
}

#[test]
fn a_cut_that_skips_frames_is_not_joined() {
    let mut f = fixture();
    f.append("m1", 0, 50);
    f.append("m1", 60, 100);
    f.err(req("edit.join", json!({"at": 50})));
}

#[test]
fn selected_parts_join_into_the_first() {
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req("edit.split", json!({"at": [20, 40, 60]})));
    let c7 = f.v1()[1].0;
    assert_eq!(c7.to_string(), "c7");
    f.ok(req("edit.join", json!({"clips": ["c7", "c9", "c11"]})));
    assert_eq!(
        f.v1(),
        vec![
            row(c1, 0, 20, 0),
            row(c7, 20, 80, 20),
            row(c3, 100, 50, 10),
            row(c5, 150, 50, 100)
        ]
    );
}

#[test]
fn parts_with_an_l_cut_between_them_join() {
    let (mut f, [c1, _, _]) = three_clips_with_ids();
    f.ok(req("edit.split", json!({"at": 50})));
    f.ok(req(
        "edit.audio_roll",
        json!({"clip": "c1", "edge": "tail", "by": 10}),
    ));
    f.ok(req("edit.join", json!({"at": 50})));
    let dur = f.editor.project().clip(&f.sheet(), c1).unwrap().duration;
    assert_eq!((dur, f.sound(c1)), (100, Some((0, 100))));
}

fn tape_order() -> serde_json::Value {
    json!(["m1", "m2", "m3"])
}

#[test]
fn tape_marks_on_one_clip_mirror_source_marks() {
    let mut f = fixture();
    let r = f.ok(req(
        "tape.marks.set",
        json!({"in": 50, "out": 100, "order": tape_order()}),
    ));
    assert_eq!(r.result["in"], 50);
    assert_eq!(r.result["out"], 100);
    assert_eq!(
        r.result["pieces"],
        json!([{"media": "m1", "in": 50, "out": 100}])
    );
    let p = f.editor.project();
    assert_eq!(p.tape_marks.mark_in, Some(50));
    assert_eq!(p.tape_marks.mark_out, Some(100));
    let m1 = p.media.iter().next().unwrap().marks.clone();
    assert_eq!((m1.mark_in, m1.mark_out), (Some(50), Some(100)));
    assert!(p.media.iter().nth(1).unwrap().marks.is_empty());
}

#[test]
fn tape_marks_clear() {
    let mut f = fixture();
    f.ok(req(
        "tape.marks.set",
        json!({"in": 50, "out": 100, "order": tape_order()}),
    ));
    f.ok(req("tape.marks.clear", json!({"media": "m1"})));
    let p = f.editor.project();
    assert!(p.tape_marks.is_empty());
    assert!(p.media.iter().next().unwrap().marks.is_empty());

    f.ok(req(
        "tape.marks.set",
        json!({"in": 200, "out": 300, "order": tape_order()}),
    ));
    f.ok(req("tape.marks.clear", json!({})));
    assert!(f.editor.project().tape_marks.is_empty());
}

fn tape_span() -> Fixture {
    let mut f = three_clips();
    f.ok(req(
        "tape.marks.set",
        json!({"in": 200, "out": 300, "order": tape_order()}),
    ));
    f
}

#[test]
fn a_tape_span_placed_on_top_is_one_block() {
    let mut f = tape_span();
    let r = f.ok(req("edit.place_on_top", json!({"tape": true, "at": 52})));
    assert_eq!(r.result["track"], "V2");
    assert_eq!(r.result["clips"], json!(["c7", "c8", "c9", "c10"]));
    let v2 = f.track("V2");
    assert_eq!(v2.len(), 2);
    assert_eq!(
        (v2[0].0.to_string().as_str(), v2[1].0.to_string().as_str()),
        ("c7", "c8")
    );
    assert_eq!(
        v2,
        vec![row(v2[0].0, 52, 50, 200), row(v2[1].0, 102, 50, 0)]
    );
}

#[test]
fn a_tape_span_inserts_and_ripples_as_one_block() {
    let mut f = tape_span();
    let [c1, c3, c5] = [f.v1()[0].0, f.v1()[1].0, f.v1()[2].0];
    f.ok(req("edit.insert", json!({"tape": true, "at": 100})));
    let v1 = f.v1();
    assert_eq!(v1.len(), 5);
    assert_eq!(
        (v1[1].0.to_string().as_str(), v1[2].0.to_string().as_str()),
        ("c7", "c8")
    );
    assert_eq!(
        v1,
        vec![
            row(c1, 0, 100, 0),
            row(v1[1].0, 100, 50, 200),
            row(v1[2].0, 150, 50, 0),
            row(c3, 200, 50, 10),
            row(c5, 250, 50, 100),
        ]
    );
}

#[test]
fn a_tape_span_ripple_overwrites_a_clip() {
    let mut f = tape_span();
    let [c1, _, c5] = [f.v1()[0].0, f.v1()[1].0, f.v1()[2].0];
    f.ok(req(
        "edit.ripple_overwrite",
        json!({"tape": true, "at": 120}),
    ));
    let v1 = f.v1();
    assert_eq!(v1.len(), 4);
    assert_eq!(
        (v1[1].0.to_string().as_str(), v1[2].0.to_string().as_str()),
        ("c7", "c8")
    );
    assert_eq!(
        v1,
        vec![
            row(c1, 0, 100, 0),
            row(v1[1].0, 100, 50, 200),
            row(v1[2].0, 150, 50, 0),
            row(c5, 200, 50, 100),
        ]
    );
}

#[test]
fn a_tape_span_fills_the_timeline_marks() {
    let mut f = tape_span();
    f.ok(req("marks.set", json!({"in": 10, "out": 80})));
    let r = f.ok(req("edit.overwrite", json!({"tape": true})));
    assert_eq!(r.result["clips"], json!(["c7", "c8", "c11", "c14"]));
    let p = f.editor.project();
    let m1 = p.media.iter().next().unwrap().id;
    let m2 = p.media.iter().nth(1).unwrap().id;
    let placed = |id: &str| {
        let c = p
            .tracks(&p.open_sheet())
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id.to_string() == id)
            .unwrap();
        (c.media(), c.start, c.duration, c.source_in)
    };
    assert_eq!(placed("c7"), (Some(m1), 10, 50, 200));
    assert_eq!(placed("c8"), (Some(m2), 60, 20, 0));
}

#[test]
fn removing_media_on_the_tape_clears_its_marks() {
    let mut f = tape_span();
    f.ok(req("media.remove", json!({"media": "m3"})));
    assert!(f.editor.project().tape_marks.is_empty());
}

#[test]
fn live_requests_need_a_running_gui() {
    let mut f = three_clips();
    for (method, params) in [
        ("player.seek", json!({"at": "1s"})),
        ("viewer.set", json!({"mode": "source"})),
        ("selection.get", json!({})),
        ("gui.screenshot", json!({"out": "/tmp/x.png"})),
    ] {
        let e = f.err(req(method, params));
        assert_eq!(e.code, ErrorCode::NoInstance, "{method}: {}", e.message);
    }
}

#[test]
fn drag_and_drop_edits_ignore_timeline_marks() {
    let mut f = three_clips();
    f.ok(req("marks.set", json!({"in": 10, "out": 20})));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..5f", "at": 120, "use_marks": false}),
    ));
    let c7 = f.v1()[2].0;
    assert_eq!(c7.to_string(), "c7");
    assert_eq!(f.v1()[2], row(c7, 120, 5, 0));
    f.ok(req(
        "edit.ripple_overwrite",
        json!({"media": "m3", "range": "0f..30f", "at": 160, "use_marks": false}),
    ));
    let c10 = f.v1().last().unwrap().0;
    assert_eq!(c10.to_string(), "c10");
    assert_eq!(f.v1().last().unwrap(), &row(c10, 150, 30, 0));
    let marks = &f.editor.project().marks(&f.sheet());
    assert_eq!((marks.mark_in, marks.mark_out), (Some(10), Some(20)));
}

#[test]
fn change_duration_to_the_end_of_the_media() {
    let (mut f, [_, c3, c5]) = three_clips_with_ids();
    f.ok(req(
        "edit.change_duration",
        json!({"clips": "c3", "duration": "end"}),
    ));
    assert_eq!(f.v1()[1], row(c3, 100, 90, 10));
    assert_eq!(f.v1()[2], row(c5, 190, 50, 100));
}

#[test]
fn an_edit_that_changes_nothing_is_no_undo_step() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    let rev = f
        .ok(json!({"method": "track.set", "params": {"track": "A1", "volume_db": -6.0}}))
        .rev;
    let same = f.ok(json!({"method": "track.set", "params": {"track": "A1", "volume_db": -6.0}}));
    assert_eq!(same.rev, rev);
    assert!(same.changes.is_empty());
    let undo = f.ok(json!({"method": "history.undo", "params": {}}));
    assert_eq!(undo.rev, rev + 1);
    let a1 = test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .volume_db;
    assert_eq!(a1, 0.0, "the undo took back the real change");
}

#[test]
fn a_clip_shows_its_media_color_until_it_has_its_own() {
    let (mut f, [c1, c3, c5]) = three_clips_with_ids();
    f.ok(req("media.set", json!({"media": "m1", "color": "teal"})));
    f.ok(req("clip.set", json!({"clips": "c5", "color": "pink"})));
    let p = f.editor.project();
    let shown: Vec<Option<&str>> = [c1, c3, c5]
        .into_iter()
        .map(|id| p.clip_color(p.clip(&p.open_sheet(), id).unwrap().clip))
        .collect();
    assert_eq!(shown, vec![Some("teal"), None, Some("pink")]);
}

#[test]
fn an_unknown_clip_color_is_refused() {
    let mut f = three_clips();
    f.err(req("clip.set", json!({"clips": "c1", "color": "red"})));
}

#[test]
fn a_picture_keeps_the_anchor_it_is_given() {
    let mut f = three_clips();
    f.ok(req(
        "picture.set",
        json!({"clips": "c1", "anchor": [0.75, 0.4]}),
    ));
    let got = f.ok(req("picture.get", json!({"clip": "c1"})));
    assert_eq!(got.result["anchor"], json!([0.75, 0.4]));
}

#[test]
fn an_anchor_in_the_middle_leaves_the_picture_usual() {
    let (mut f, [c1, _, _]) = three_clips_with_ids();
    f.ok(req(
        "picture.set",
        json!({"clips": "c1", "anchor": [0.5, 0.5]}),
    ));
    assert_eq!(
        f.editor.project().clip(&f.sheet(), c1).unwrap().picture,
        None
    );
}

#[test]
fn an_anchor_past_100_is_refused() {
    let mut f = three_clips();
    let e = f.err(req(
        "picture.set",
        json!({"clips": "c1", "anchor": [101.0, 0.5]}),
    ));
    assert_eq!(e.code, ErrorCode::InvalidEdit);
}

#[test]
fn a_compound_clip_takes_a_stabilization() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c = f.append("m1", 0, 100);
    f.ok(req("edit.compound", json!({"clips": [c]})));
    let k = f.v1()[0].0;
    let set = json!({"clips": k, "stabilization": {"strength": 0.5}});
    f.ok(req("picture.set", set));
    let picture = &f.editor.project().clip(&f.sheet(), k).unwrap().picture;
    let stabilization = picture.as_ref().and_then(|x| x.stabilization.as_ref());
    let strength = stabilization.map(|s| s.values.strength);
    assert_eq!(strength, Some(Some(0.5)));
}

#[test]
fn a_picture_keeps_the_pitch_and_yaw_it_is_given() {
    let mut f = three_clips();
    f.ok(req(
        "picture.set",
        json!({"clips": "c1", "pitch": 1.5, "yaw": -1.5}),
    ));
    let got = f.ok(req("picture.get", json!({"clip": "c1"})));
    assert_eq!(
        (got.result["pitch"].clone(), got.result["yaw"].clone()),
        (json!(1.5), json!(-1.5))
    );
}

#[test]
fn a_pitch_past_one_and_a_half_is_refused() {
    let mut f = three_clips();
    let e = f.err(req("picture.set", json!({"clips": "c1", "pitch": 1.6})));
    assert_eq!(e.code, ErrorCode::InvalidEdit);
}

#[test]
fn a_pitch_of_zero_leaves_the_picture_usual() {
    let (mut f, [c1, _, _]) = three_clips_with_ids();
    f.ok(req("picture.set", json!({"clips": "c1", "pitch": 0.0})));
    assert_eq!(
        f.editor.project().clip(&f.sheet(), c1).unwrap().picture,
        None
    );
}

fn tracked_pattern(f: &Fixture, clip: ClipId, k: usize) -> vidcut_project::model::Pattern {
    let c = f.editor.project().clip(&f.sheet(), clip).unwrap();
    let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
    let node = comp.unwrap().node("Tracker1").unwrap();
    node.tool.tracker().unwrap().patterns[k].clone()
}

#[test]
fn an_offset_with_keys_takes_a_key_on_the_frame_of_a_change() {
    use vidcut_project::effect_keys::Keyed;
    let mut f = fixture();
    let clip = f.append("m1", 0, 100);
    f.ok(req("comp.add", json!({"clip": clip, "tool": "tracker"})));
    let key =
        json!({"clip": clip, "node": "Tracker1", "pattern": 1, "frame": 10, "value": "x_offset"});
    f.ok(req("comp.key", key));
    let set = json!({"clip": clip, "node": "Tracker1", "frame": 30, "pattern": 1, "pattern_offset": [0.2, 0.0]});
    f.ok(req("comp.set", set));
    let p = tracked_pattern(&f, clip, 0);
    let frames: Vec<i64> = p
        .keys_of(vidcut_project::model::EffectValue::XOffset)
        .iter()
        .map(|k| k.frame)
        .collect();
    assert_eq!(
        (frames, p.shift(), p.adopted(20.0).shift()),
        (vec![10, 30], [0.0, 0.0], [0.1, 0.0])
    );
}

#[test]
fn a_mask_that_follows_a_pattern_takes_the_keyed_offset_of_the_frame() {
    let mut f = fixture();
    let clip = f.append("m1", 0, 100);
    f.ok(req("comp.add", json!({"clip": clip, "tool": "tracker"})));
    f.ok(req("comp.add", json!({"clip": clip, "tool": "ellipse"})));
    let follow =
        json!({"clip": clip, "node": "Ellipse1", "connect": {"tracker": "Tracker1", "pattern": 1}});
    f.ok(req("comp.set", follow));
    for (frame, y) in [(0, 0.0), (40, 0.2)] {
        let key = json!({"clip": clip, "node": "Tracker1", "pattern": 1, "frame": frame, "value": "y_offset"});
        f.ok(req("comp.key", key));
        let set = json!({"clip": clip, "node": "Tracker1", "frame": frame, "pattern": 1, "pattern_offset": [0.0, y]});
        f.ok(req("comp.set", set));
    }
    let c = f.editor.project().clip(&f.sheet(), clip).unwrap();
    let comp = c
        .picture
        .as_ref()
        .and_then(|x| x.composition.as_ref())
        .unwrap();
    let shown = comp.sampled(10.0, 10.0, (1920.0, 1080.0));
    let center = shown.node("Ellipse1").unwrap().tool.mask().unwrap().center;
    let center = center.map(|c| c.map(|v| (v * 1e6).round() / 1e6));
    assert_eq!(center, Some([0.25, 0.8]));
}

#[test]
fn only_a_point_pattern_has_a_search_width_to_key() {
    let mut f = fixture();
    let clip = f.append("m1", 0, 100);
    f.ok(req("comp.add", json!({"clip": clip, "tool": "tracker"})));
    let key = json!({"clip": clip, "node": "Tracker1", "pattern": 1, "frame": 5, "value": "search_width"});
    let e = f.err(req("comp.key", key));
    assert_eq!(
        e.message,
        "pattern 1 of Tracker1 (Tracker) has no search width"
    );
}

#[test]
fn a_search_width_with_keys_goes_in_a_line_between_them() {
    use vidcut_project::effect_keys::Keyed;
    let mut f = fixture();
    let clip = f.append("m1", 0, 100);
    f.ok(req("comp.add", json!({"clip": clip, "tool": "tracker"})));
    f.ok(req(
        "comp.set",
        json!({"clip": clip, "node": "Tracker1", "frame": 0, "add_point": true}),
    ));
    for (frame, w) in [(0, 0.1), (20, 0.3)] {
        let key = json!({"clip": clip, "node": "Tracker1", "pattern": 2, "frame": frame, "value": "search_width"});
        f.ok(req("comp.key", key));
        let set = json!({"clip": clip, "node": "Tracker1", "frame": frame, "pattern": 2, "search_width": w});
        f.ok(req("comp.set", set));
    }
    let p = tracked_pattern(&f, clip, 1);
    let w = (p.adopted(5.0).search()[0] * 1e6).round() / 1e6;
    assert_eq!(w, 0.15);
}

#[test]
fn resetting_the_transform_puts_the_anchor_back_in_the_middle() {
    let mut f = three_clips();
    f.ok(req(
        "picture.set",
        json!({"clips": "c1", "anchor": [0.75, 0.4]}),
    ));
    f.ok(req(
        "picture.clear",
        json!({"clips": "c1", "tool": "transform"}),
    ));
    let got = f.ok(req("picture.get", json!({"clip": "c1"})));
    assert_eq!(got.result["anchor"], json!([0.5, 0.5]));
}

#[test]
fn a_delete_of_a_path_keeps_the_value_of_its_frame() {
    let mut f = fixture();
    let clip = f.append("m1", 0, 100);
    f.ok(req("comp.add", json!({"clip": clip, "tool": "tracker"})));
    let add = json!({"clip": clip, "node": "Tracker1", "frame": 20, "add_point": true});
    f.ok(req("comp.set", add));
    let samples = json!([
        {"frame": 50, "center": [0.450465, 0.549863], "size": [0.08, 0.1]},
        {"frame": 60, "center": [0.500465, 0.599863], "size": [0.08, 0.1]},
        {"frame": 70, "center": [0.550465, 0.649863], "size": [0.08, 0.1]},
    ]);
    let path = json!({"clip": clip, "node": "Tracker1", "pattern": 2, "samples": samples});
    f.ok(req("motion.set", path));
    let delete =
        json!({"clip": clip, "node": "Tracker1", "frame": 60, "pattern": 2, "pattern_trim": "all"});
    f.ok(req("comp.set", delete));
    let c = f.editor.project().clip(&f.sheet(), clip).unwrap();
    let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
    let node = comp.unwrap().node("Tracker1").unwrap();
    let p = &node.tool.tracker().unwrap().patterns[1];
    let middle = p.middle().map(|v| (v * 1e6).round() / 1e6);
    assert_eq!((middle, p.path.is_none()), ([0.500465, 0.400137], true));
}

fn merge_of(f: &Fixture, clip: ClipId, node: &str) -> vidcut_project::model::Merge {
    let c = f.editor.project().clip(&f.sheet(), clip).unwrap();
    let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
    let tool = &comp.unwrap().node(node).unwrap().tool;
    match tool {
        vidcut_project::model::Tool::Merge(m) => m.clone(),
        vidcut_project::model::Tool::Tracker(t) => t.merging(),
        _ => panic!("{node} has no merge"),
    }
}

#[test]
fn a_merge_keeps_the_filter_and_the_window_it_is_given() {
    let mut f = fixture();
    let clip = f.append("m1", 0, 100);
    f.ok(req("comp.add", json!({"clip": clip, "tool": "merge"})));
    let set =
        json!({"clip": clip, "node": "Merge1", "filter_method": "sinc", "window_method": "kaiser"});
    f.ok(req("comp.set", set));
    let m = merge_of(&f, clip, "Merge1");
    assert_eq!(
        (m.filter_method, m.window_method),
        (Some(FilterMethod::Sinc), Some(WindowMethod::Kaiser))
    );
}

#[test]
fn a_linear_filter_leaves_the_merge_at_its_usual_filter() {
    let mut f = fixture();
    let clip = f.append("m1", 0, 100);
    f.ok(req("comp.add", json!({"clip": clip, "tool": "merge"})));
    let set = json!({"clip": clip, "node": "Merge1", "filter_method": "linear"});
    f.ok(req("comp.set", set));
    assert_eq!(merge_of(&f, clip, "Merge1").filter_method, None);
}

#[test]
fn a_tracker_reads_its_moved_picture_with_its_own_filter() {
    let mut f = fixture();
    let clip = f.append("m1", 0, 100);
    f.ok(req("comp.add", json!({"clip": clip, "tool": "tracker"})));
    let set = json!({"clip": clip, "node": "Tracker1", "filter_method": "catmull_rom"});
    f.ok(req("comp.set", set));
    assert_eq!(
        merge_of(&f, clip, "Tracker1").filter(),
        FilterMethod::CatmullRom
    );
}

#[test]
fn the_blend_of_a_tracker_with_fg_only_mixes_with_the_foreground() {
    let mut f = fixture();
    let clip = f.append("m1", 0, 100);
    let tracker = json!({"clip": clip, "tool": "tracker", "after": "MediaIn1"});
    f.ok(req("comp.add", tracker));
    f.ok(req("comp.add", json!({"clip": clip, "tool": "background"})));
    let fore =
        json!({"clip": clip, "node": "Tracker1", "input": "foreground", "from": "Background1"});
    f.ok(req("comp.connect", fore));
    let set = json!({"clip": clip, "node": "Tracker1", "operation": "match_move",
        "merge": "fg_only", "blend": 0.5});
    f.ok(req("comp.set", set));
    let c = f.editor.project().clip(&f.sheet(), clip).unwrap();
    let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
    let program = vidcut_plan::place::composed(comp.unwrap(), (1920.0, 1080.0), (0, 0.0), &[]);
    let merges: Vec<&vidcut_plan::place::Stage> = (program.stages.iter())
        .filter(|s| matches!(s.op, vidcut_plan::place::Op::Merge(_)))
        .collect();
    assert_eq!((merges.len(), merges[1].from[0]), (2, merges[0].from[1]));
}

fn bent_path(f: &mut Fixture) -> ClipId {
    let clip = f.append("m1", 0, 100);
    f.ok(req("comp.add", json!({"clip": clip, "tool": "tracker"})));
    let samples = json!([
        {"frame": 10, "center": [0.2, 0.5], "size": [0.1, 0.1]},
        {"frame": 30, "center": [0.6, 0.5], "size": [0.1, 0.1]},
    ]);
    let bends = json!([{"after": 10, "before": 30, "center": [0.4, 0.2]}]);
    let path = json!({"clip": clip, "node": "Tracker1", "samples": samples, "bends": bends});
    f.ok(req("motion.set", path));
    clip
}

#[test]
fn a_bend_moves_the_area_on_the_frames_of_its_gap() {
    let mut f = fixture();
    let clip = bent_path(&mut f);
    let at = json!({"clips": [clip], "at": "20f"});
    let got = f.ok(req("motion.list", at));
    let area = &got.result["clips"][0]["trackers"][0]["patterns"][0]["area"];
    assert_eq!(area["center"], json!([0.4, 0.2]));
}

#[test]
fn a_sample_put_in_a_gap_takes_its_bends_away() {
    let mut f = fixture();
    let clip = bent_path(&mut f);
    let put = json!([{"frame": 20, "center": [0.4, 0.5], "size": [0.1, 0.1]}]);
    f.ok(req(
        "motion.set",
        json!({"clip": clip, "node": "Tracker1", "samples": put}),
    ));
    let got = f.ok(req(
        "motion.list",
        json!({"clips": [clip], "samples": true}),
    ));
    let pattern = &got.result["clips"][0]["trackers"][0]["patterns"][0];
    assert_eq!(
        (pattern["count"].clone(), pattern.get("bends")),
        (json!(3), None)
    );
}

fn spans_of(f: &Fixture, track: &str) -> Vec<(i64, i64)> {
    test_support::track(f.editor.project(), &f.sheet(), track)
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.start, c.end()))
        .collect()
}

#[test]
fn edit_gap_delete_ripples_only_tracks_with_sync_lock_on() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..50f", "at": 0, "track": "V1"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "50f..100f", "at": 100, "track": "V1"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V2"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m1", "range": "0f..150f", "at": 0, "track": "V2"}),
    ));
    f.ok(req(
        "track.set",
        json!({"track": "V2", "sync_lock": false, "auto_select": true}),
    ));
    f.ok(req(
        "track.set",
        json!({"track": "A2", "sync_lock": true, "auto_select": false}),
    ));
    let env = vidcut_json::envelope_from_json(req(
        "edit.delete_range",
        json!({"range": "50f..100f", "across": true, "track": "V1"}),
    ))
    .unwrap();
    let out = f
        .editor
        .apply(env, &f.env.settings(), Some(120), 0, |_| Ok(()))
        .unwrap();
    assert_eq!(spans_of(&f, "V1"), vec![(0, 50), (50, 100)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 150)]);
    assert_eq!(spans_of(&f, "A2"), vec![(0, 50), (50, 100)]);
    assert_eq!(
        vidcut_json::response_result_public_json(&out)["playhead"],
        json!(70)
    );
}

#[test]
fn edit_range_lift_and_ripple_follow_auto_select() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V1"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V2"}),
    ));
    f.ok(req(
        "track.set",
        json!({"track": "V2", "auto_select": false, "sync_lock": false}),
    ));
    f.ok(req(
        "edit.delete_range",
        json!({"range": "50f..100f", "lift": true, "across": true, "auto_select": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 50), (100, 150)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 150)]);
    f.ok(req("history.undo", json!({})));
    f.ok(req(
        "edit.delete_range",
        json!({"range": "50f..100f", "lift": false, "across": true, "auto_select": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 50), (50, 100)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 150)]);
}

#[test]
fn mark_clip_picks_lowest_auto_select_track_clip_or_gap() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..50f", "at": 0, "track": "V1"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "50f..100f", "at": 100, "track": "V1"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..60f", "at": 20, "track": "V2"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m1", "range": "0f..80f", "at": 10, "track": "A1"}),
    ));
    let m = f.ok(req("marks.clip", json!({"at": "30f", "auto_select": true})));
    assert_eq!(
        (m.result["in"].clone(), m.result["out"].clone()),
        (json!(0), json!(50))
    );
    f.ok(req(
        "track.set",
        json!({"track": "V1", "auto_select": false}),
    ));
    let m = f.ok(req("marks.clip", json!({"at": "30f", "auto_select": true})));
    assert_eq!(
        (m.result["in"].clone(), m.result["out"].clone()),
        (json!(20), json!(80))
    );
    f.ok(req(
        "track.set",
        json!({"track": "V2", "auto_select": false}),
    ));
    let m = f.ok(req("marks.clip", json!({"at": "30f", "auto_select": true})));
    assert_eq!(
        (m.result["in"].clone(), m.result["out"].clone()),
        (json!(10), json!(90))
    );
    f.ok(req(
        "track.set",
        json!({"track": "V1", "auto_select": true}),
    ));
    f.ok(req(
        "track.set",
        json!({"track": "A1", "auto_select": false}),
    ));
    let m = f.ok(req("marks.clip", json!({"at": "70f", "auto_select": true})));
    assert_eq!(
        (m.result["in"].clone(), m.result["out"].clone()),
        (json!(50), json!(100))
    );
    f.ok(req(
        "track.set",
        json!({"track": "V1", "auto_select": false}),
    ));
    f.err(req("marks.clip", json!({"at": "30f", "auto_select": true})));
}

#[test]
fn gaps_on_respects_auto_select_tracks() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..30f", "at": 20, "track": "V1"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "30f..70f", "at": 80, "track": "V1"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..120f", "at": 0, "track": "V2"}),
    ));
    assert_eq!(
        lookup::gaps_on(f.editor.project(), &f.sheet(), true),
        vec![]
    );
    f.ok(req(
        "track.set",
        json!({"track": "V2", "auto_select": false}),
    ));
    assert_eq!(
        lookup::gaps_on(f.editor.project(), &f.sheet(), true),
        vec![(0, 20), (50, 80)]
    );
    assert_eq!(
        lookup::gaps_on(f.editor.project(), &f.sheet(), false),
        vec![]
    );
}

#[test]
fn change_duration_across_ripples_sync_lock_tracks_like_trim_tool() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req("track.add", json!({"kind": "video"})));
    let c1 = f.append("m1", 0, 100);
    f.append("m1", 100, 150);
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V2"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V3"}),
    ));
    f.ok(req("track.set", json!({"track": "V3", "sync_lock": false})));
    f.ok(req(
        "edit.change_duration",
        json!({"clips": c1, "duration": "60f", "ripple": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 60), (60, 110)]);
    assert_eq!(spans_of(&f, "A1"), vec![(0, 60), (60, 110)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 60), (60, 110)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 150)]);
}

#[test]
fn change_duration_extend_beyond_across_opens_sync_lock_tracks() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req("track.add", json!({"kind": "video"})));
    let c1 = f.append("m2", 0, 80);
    f.append("m1", 0, 50);
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V2"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V3"}),
    ));
    f.ok(req("track.set", json!({"track": "V3", "sync_lock": false})));
    f.ok(req(
        "edit.change_duration",
        json!({"clips": c1, "duration": "130f", "ripple": true, "extend": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 100), (130, 180)]);
    assert_eq!(spans_of(&f, "A1"), vec![(0, 100), (130, 180)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 80), (130, 200)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 150)]);
}

#[test]
fn retime_controls_across_ripple_sync_lock_tracks_like_trim_tool() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req("track.add", json!({"kind": "video"})));
    let c1 = f.append("m1", 0, 100);
    f.append("m1", 100, 150);
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V2"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V3"}),
    ));
    f.ok(req("track.set", json!({"track": "V3", "sync_lock": false})));
    f.ok(req(
        "edit.change_speed",
        json!({"clips": c1, "speed": 2.0, "ripple": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 50), (50, 100)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 50), (50, 100)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 150)]);
    f.ok(req("history.undo", json!({})));
    f.ok(req(
        "speed.set",
        json!({"clips": c1, "at": "20f", "speed": 2.0, "ripple": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 50), (50, 100)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 50), (50, 100)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 150)]);
    f.ok(req("history.undo", json!({})));
    f.ok(req(
        "speed.freeze",
        json!({"clips": c1, "at": "20f", "ripple": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 150), (150, 200)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 100), (150, 200)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 150)]);
}

#[test]
fn delete_range_with_explicit_locked_track_refuses_without_rippling_sync_lock_tracks() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..50f", "at": 0, "track": "V1"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "50f..100f", "at": 100, "track": "V1"}),
    ));
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V2"}),
    ));
    f.ok(req("track.set", json!({"track": "V1", "locked": true})));
    let err = f.err(req(
        "edit.delete_range",
        json!({"range": "50f..100f", "across": true, "track": "V1"}),
    ));
    assert_eq!(err.message, "track V1 is locked");
    assert_eq!(spans_of(&f, "V1"), vec![(0, 50), (100, 150)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 150)]);
}

#[test]
fn multi_clip_across_duration_and_extend_ripple_sync_lock_once_without_double_trim() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req("track.add", json!({"kind": "video"})));
    let c1 = f.ok(req(
        "edit.overwrite",
        json!({"media": "m2", "range": "0f..60f", "at": 0, "track": "V1"}),
    ));
    let c2 = f.ok(req(
        "edit.overwrite",
        json!({"media": "m2", "range": "0f..60f", "at": 0, "track": "V2"}),
    ));
    let id1 = ClipId::deserialize(&c1.result["clip"]).unwrap();
    let id2 = ClipId::deserialize(&c2.result["clip"]).unwrap();
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V3"}),
    ));
    f.ok(req(
        "edit.change_duration",
        json!({"clips": [id1, id2], "duration": "40f", "ripple": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 40)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 40)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 40), (40, 130)]);

    f.ok(req("history.undo", json!({})));
    f.ok(req(
        "edit.change_duration",
        json!({"clips": [id1, id2], "duration": "end", "ripple": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 100)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 100)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 60), (100, 190)]);

    f.ok(req("history.undo", json!({})));
    f.ok(req(
        "edit.change_duration",
        json!({"clips": [id1, id2], "duration": "120f", "ripple": true, "extend": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 100)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 100)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 60), (120, 210)]);
}

#[test]
fn multi_clip_across_speed_and_freeze_ripple_sync_lock_once() {
    let mut f = fixture();
    f.ok(req("track.add", json!({"kind": "video"})));
    f.ok(req("track.add", json!({"kind": "video"})));
    let c1 = f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..60f", "at": 0, "track": "V1"}),
    ));
    let c2 = f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..60f", "at": 0, "track": "V2"}),
    ));
    let id1 = ClipId::deserialize(&c1.result["clip"]).unwrap();
    let id2 = ClipId::deserialize(&c2.result["clip"]).unwrap();
    f.ok(req(
        "edit.overwrite",
        json!({"media": "m3", "range": "0f..150f", "at": 0, "track": "V3"}),
    ));
    f.ok(req(
        "edit.change_speed",
        json!({"clips": [id1, id2], "speed": 2.0, "ripple": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 30)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 30)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 30), (30, 120)]);

    f.ok(req("history.undo", json!({})));
    f.ok(req(
        "speed.set",
        json!({"clips": [id1, id2], "at": "10f", "speed": 2.0, "ripple": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 30)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 30)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 30), (30, 120)]);

    f.ok(req("history.undo", json!({})));
    f.ok(req(
        "speed.freeze",
        json!({"clips": [id1, id2], "at": "10f", "ripple": true, "across": true}),
    ));
    assert_eq!(spans_of(&f, "V1"), vec![(0, 110)]);
    assert_eq!(spans_of(&f, "V2"), vec![(0, 110)]);
    assert_eq!(spans_of(&f, "V3"), vec![(0, 60), (110, 200)]);
}
