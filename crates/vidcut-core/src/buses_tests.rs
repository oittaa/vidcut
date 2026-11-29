use serde_json::{Value, json};

use crate::model::TrackFormat;
use crate::test_support::Fixture;

fn req(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

fn with_sound() -> Fixture {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    f
}

fn names(f: &mut Fixture) -> Vec<String> {
    let list = f.ok(req("bus.list", json!({}))).result;
    (list.as_array().unwrap().iter())
        .map(|b| format!("{} {} {}", b["id"], b["name"], b["format"]))
        .collect()
}

fn outputs(f: &Fixture, track: &str) -> Vec<String> {
    f.editor.project().track(track).unwrap().outputs.clone()
}

#[test]
fn a_new_timeline_has_one_stereo_bus() {
    let mut f = with_sound();
    let list = f.ok(req("bus.list", json!({}))).result;
    assert_eq!(
        list,
        json!([{
            "id": "B1", "name": "Bus 1", "format": "stereo", "channels": 2,
            "volume_db": 0.0, "muted": false, "outputs": [], "tracks": ["A1"],
            "sends": [],
        }])
    );
}

#[test]
fn bus_1_is_stereo_also_in_a_project_of_six_channels() {
    let f = with_sound();
    let mut p = f.editor.project().clone();
    p.settings.channels = 6;
    assert_eq!(p.buses()[0].format, TrackFormat::Stereo);
}

#[test]
fn an_added_bus_is_stereo() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({})));
    assert_eq!(names(&mut f)[1], "\"B2\" \"Bus 2\" \"stereo\"");
}

#[test]
fn an_added_bus_takes_its_number_as_its_name_also_when_a_bus_has_that_name() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"name": "Bus 3"})));
    f.ok(req("bus.add", json!({})));
    assert_eq!(names(&mut f)[2], "\"B3\" \"Bus 3\" \"stereo\"");
}

#[test]
fn an_added_bus_takes_the_lowest_free_number_at_the_end_of_the_list() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({})));
    f.ok(req("bus.add", json!({})));
    f.ok(req("bus.remove", json!({"bus": "B2"})));
    let added = f.ok(req("bus.add", json!({}))).result;
    assert_eq!(added, json!({"bus": "B2"}));
    assert_eq!(
        names(&mut f),
        [
            "\"B1\" \"Bus 1\" \"stereo\"",
            "\"B3\" \"Bus 3\" \"stereo\"",
            "\"B2\" \"Bus 2\" \"stereo\"",
        ]
    );
}

#[test]
fn a_bus_has_no_adaptive_format() {
    let mut f = with_sound();
    let e = f.err(req("bus.add", json!({"format": "adaptive_4"})));
    assert_eq!(e.message, "bus B2 cannot be adaptive_4");
}

#[test]
fn the_buses_have_512_channels_at_most() {
    let mut f = with_sound();
    for _ in 0..63 {
        f.ok(req("bus.add", json!({"format": "7.1"})));
    }
    let e = f.err(req("bus.add", json!({"format": "7.1"})));
    assert_eq!(e.message, "the buses have 514 channels, more than 512");
}

#[test]
fn an_added_bus_gets_the_next_number() {
    let mut f = with_sound();
    let added = f.ok(req("bus.add", json!({"format": "5.1"}))).result;
    assert_eq!(added, json!({"bus": "B2"}));
    assert_eq!(
        names(&mut f),
        ["\"B1\" \"Bus 1\" \"stereo\"", "\"B2\" \"Bus 2\" \"5.1\""]
    );
}

#[test]
fn removing_a_bus_keeps_the_numbers_of_the_others() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "stereo"})));
    f.ok(req("bus.add", json!({"format": "mono", "name": "Dialog"})));
    f.ok(req(
        "track.set",
        json!({"track": "A1", "outputs": ["B1", "B3"]}),
    ));
    f.ok(req("bus.remove", json!({"bus": "B2"})));
    assert_eq!(outputs(&f, "A1"), ["B1", "B3"]);
    assert_eq!(
        names(&mut f),
        ["\"B1\" \"Bus 1\" \"stereo\"", "\"B3\" \"Dialog\" \"mono\""]
    );
}

#[test]
fn a_track_goes_to_its_bus_by_number_after_a_remove() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({})));
    f.ok(req("bus.add", json!({"format": "mono"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": ["B3"]})));
    f.ok(req("bus.remove", json!({"bus": "B2"})));
    let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
    let ids: Vec<&str> = plan.buses.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(
        (ids, plan.strips[0].outputs.clone()),
        (vec!["B1", "B3"], vec![1])
    );
}

#[test]
fn two_buses_of_one_number_are_refused() {
    let buses = [
        crate::model::Bus::first(),
        crate::model::Bus::new(2, TrackFormat::Stereo),
        crate::model::Bus::new(2, TrackFormat::Mono),
    ];
    let why = crate::ops::buses::problem(&buses);
    assert_eq!(why.as_deref(), Some("two buses are B2"));
}

#[test]
fn removing_a_bus_takes_it_out_of_the_outputs() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "stereo"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": ["B2"]})));
    f.ok(req("bus.remove", json!({"bus": "B2"})));
    assert_eq!(outputs(&f, "A1"), Vec::<String>::new());
}

fn three_buses() -> Fixture {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({})));
    f.ok(req("bus.add", json!({"format": "mono"})));
    f
}

#[test]
fn bus_format_keeps_renames_removes_and_adds() {
    let mut f = three_buses();
    let rows = json!([{"bus": "B1"}, {"bus": "B3", "name": "Music"}, {"format": "5.1"}]);
    f.ok(req("bus.format", json!({"buses": rows})));
    assert_eq!(
        names(&mut f),
        [
            "\"B1\" \"Bus 1\" \"stereo\"",
            "\"B3\" \"Music\" \"mono\"",
            "\"B2\" \"Bus 2\" \"5.1\"",
        ]
    );
}

#[test]
fn bus_format_gives_the_new_buses_the_lowest_free_numbers() {
    let mut f = three_buses();
    f.ok(req("bus.add", json!({})));
    let rows = json!([{"bus": "B1"}, {"bus": "B4"}, {}, {}]);
    f.ok(req("bus.format", json!({"buses": rows})));
    let ids: Vec<String> = names(&mut f).iter().map(|n| n[..4].to_string()).collect();
    assert_eq!(ids, ["\"B1\"", "\"B4\"", "\"B2\"", "\"B3\""]);
}

#[test]
fn bus_format_keeps_the_outputs_to_the_kept_buses() {
    let mut f = three_buses();
    f.ok(req(
        "track.set",
        json!({"track": "A1", "outputs": ["B2", "B3"]}),
    ));
    let rows = json!([{"bus": "B1"}, {"bus": "B3"}]);
    f.ok(req("bus.format", json!({"buses": rows})));
    assert_eq!(outputs(&f, "A1"), ["B3"]);
}

#[test]
fn bus_format_is_one_undo_step() {
    let mut f = three_buses();
    f.ok(req("bus.format", json!({"buses": [{"bus": "B1"}, {}]})));
    f.ok(req("history.undo", json!({})));
    assert_eq!(names(&mut f).len(), 3);
}

#[test]
fn bus_format_refuses_a_kept_bus_after_a_new_bus() {
    let mut f = three_buses();
    let rows = json!([{"bus": "B1"}, {}, {"bus": "B2"}]);
    let e = f.err(req("bus.format", json!({"buses": rows})));
    assert_eq!(
        e.message,
        "the kept buses come first, in their order, and the new buses after them"
    );
}

#[test]
fn bus_format_keeps_bus_1_first() {
    let mut f = three_buses();
    let e = f.err(req("bus.format", json!({"buses": [{"bus": "B2"}]})));
    assert_eq!(e.message, "the first row keeps B1");
}

#[test]
fn bus_1_cannot_be_removed() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({})));
    let e = f.err(req("bus.remove", json!({"bus": "B1"})));
    assert_eq!(e.message, "B1 cannot be removed");
}

#[test]
fn a_bus_does_not_reach_itself_through_other_buses() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "stereo"})));
    f.ok(req("bus.add", json!({"format": "stereo"})));
    f.ok(req("bus.set", json!({"bus": "B2", "outputs": ["B3"]})));
    let e = f.err(req("bus.set", json!({"bus": "B3", "outputs": ["B2"]})));
    assert_eq!(e.message, "the buses output to each other in a loop");
}

#[test]
fn a_track_outputs_only_to_buses_that_exist() {
    let mut f = with_sound();
    let e = f.err(req("track.set", json!({"track": "A1", "outputs": ["B4"]})));
    assert_eq!(e.message, "A1: no bus B4");
}

#[test]
fn undo_takes_an_added_bus_away() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "mono"})));
    f.ok(req("history.undo", json!({})));
    assert_eq!(names(&mut f), ["\"B1\" \"Bus 1\" \"stereo\""]);
}

#[test]
fn a_track_with_no_outputs_is_not_in_the_plan() {
    let mut f = with_sound();
    f.ok(req("track.set", json!({"track": "A1", "outputs": []})));
    let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
    assert_eq!((plan.audio.len(), plan.strips.len()), (0, 0));
}

#[test]
fn normalize_measures_a_clip_without_the_buses() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let c = f.append("m1", 0, 50);
    f.ok(req("bus.set", json!({"bus": "B1", "volume_db": -6.0})));
    let plan = crate::render::sound_alone(f.editor.project(), &c).unwrap();
    assert_eq!((plan.buses.len(), plan.bus), (0, 0));
}

#[test]
fn normalize_measures_a_clip_on_a_track_with_no_outputs() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let c = f.append("m1", 0, 50);
    f.ok(req("track.set", json!({"track": "A1", "outputs": []})));
    let plan = crate::render::sound_alone(f.editor.project(), &c).unwrap();
    assert_eq!((plan.audio.len(), plan.strips.len()), (1, 1));
}

#[test]
fn a_plan_without_sound_still_has_the_buses() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "5.1"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": []})));
    let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
    assert_eq!((plan.strips.len(), plan.buses.len()), (0, 2));
}

#[test]
fn a_track_mixes_in_its_own_format() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "5.1"})));
    f.ok(req(
        "track.set",
        json!({"track": "A1", "outputs": ["B1", "B2"]}),
    ));
    let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
    let s = &plan.strips[0];
    assert_eq!(
        (s.format, s.outputs.clone()),
        (Some(TrackFormat::Stereo), vec![0, 1])
    );
}

#[test]
fn the_plan_holds_the_fader_and_mute_of_each_bus() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "mono"})));
    f.ok(req(
        "bus.set",
        json!({"bus": "B2", "volume_db": -6.0, "muted": true, "outputs": ["B1"]}),
    ));
    let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
    let b = &plan.buses[1];
    assert_eq!(
        (b.gain_db, b.silent, b.outputs.clone()),
        (-6.0, true, vec![0])
    );
}

#[test]
fn a_stereo_track_keeps_its_dialogue_leveler_in_a_five_one_bus() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "5.1"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": ["B2"]})));
    f.ok(req(
        "track.set",
        json!({"track": "A1", "dialogue_leveler": {"on": true}}),
    ));
    let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
    assert!(plan.strips[0].leveler.is_some());
}

#[test]
fn a_saved_project_keeps_its_buses_and_outputs() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "mono", "name": "Dialog"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": ["B2"]})));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    crate::Store::create(&path, f.editor.project()).unwrap();
    let back = crate::Store::open(&path).unwrap().load().unwrap();
    let p = back.project();
    assert_eq!(
        (p.buses()[1].name.as_str(), outputs_of(p)),
        ("Dialog", vec!["B2".into()])
    );
}

fn outputs_of(p: &crate::Project) -> Vec<String> {
    p.track("A1").unwrap().outputs.clone()
}

#[test]
fn an_otio_file_brings_back_the_buses_and_outputs() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "mono", "name": "Dialog"})));
    f.ok(req(
        "track.set",
        json!({"track": "A1", "outputs": ["B1", "B2"]}),
    ));
    let doc = crate::otio::export(
        f.editor.project(),
        "t",
        None,
        crate::otio::Locations::Absolute,
    )
    .unwrap();
    let mut other = Fixture::new(&[(4.0, true)]);
    other.ok(req("timeline.import", json!({"otio": doc})));
    assert_eq!(outputs(&other, "A1"), ["B1", "B2"]);
    assert_eq!(names(&mut other)[1], "\"B2\" \"Dialog\" \"mono\"");
}

fn sends(f: &Fixture, track: &str) -> Vec<String> {
    (f.editor.project().track(track).unwrap().sends.iter())
        .map(|s| format!("{} {} {} {}", s.bus, s.level_db, s.pre, s.on))
        .collect()
}

fn send(f: &mut Fixture, params: Value) {
    f.ok(req("send.add", params));
}

#[test]
fn a_new_send_is_on_at_0_db_after_the_fader() {
    let mut f = three_buses();
    send(&mut f, json!({"track": "A1", "bus": "B2"}));
    assert_eq!(sends(&f, "A1"), ["B2 0 false true"]);
}

#[test]
fn send_set_changes_the_level_pre_and_the_switch() {
    let mut f = three_buses();
    send(&mut f, json!({"track": "A1", "bus": "B2"}));
    let changed = json!({"track": "A1", "bus": "B2", "level_db": -6.0, "pre": true, "on": false});
    f.ok(req("send.set", changed));
    assert_eq!(sends(&f, "A1"), ["B2 -6 true false"]);
}

#[test]
fn a_track_sends_to_a_bus_once_at_most() {
    let mut f = three_buses();
    send(&mut f, json!({"track": "A1", "bus": "B2"}));
    let e = f.err(req("send.add", json!({"track": "A1", "bus": "B2"})));
    assert_eq!(e.message, "A1 already sends to B2");
}

#[test]
fn a_track_has_ten_sends_at_most() {
    let mut f = with_sound();
    for k in 2..=12 {
        f.ok(req("bus.add", json!({})));
        if k <= 11 {
            send(&mut f, json!({"track": "A1", "bus": format!("B{k}")}));
        }
    }
    let e = f.err(req("send.add", json!({"track": "A1", "bus": "B12"})));
    assert_eq!(e.message, "A1 has 10 sends, the most a track has");
}

#[test]
fn a_send_to_a_bus_that_the_timeline_lacks_is_refused() {
    let mut f = with_sound();
    let e = f.err(req("send.add", json!({"track": "A1", "bus": "B2"})));
    assert_eq!(e.message, "no bus B2");
}

#[test]
fn a_send_level_above_10_db_is_refused() {
    let mut f = three_buses();
    let e = f.err(req(
        "send.add",
        json!({"track": "A1", "bus": "B2", "level_db": 11.0}),
    ));
    assert_eq!(e.message, "send level 11 dB outside -100..10 dB");
}

#[test]
fn send_remove_takes_the_send_away() {
    let mut f = three_buses();
    send(&mut f, json!({"track": "A1", "bus": "B2"}));
    send(&mut f, json!({"track": "A1", "bus": "B3"}));
    f.ok(req("send.remove", json!({"track": "A1", "bus": "B2"})));
    assert_eq!(sends(&f, "A1"), ["B3 0 false true"]);
}

#[test]
fn bus_remove_takes_the_sends_to_it_away_and_keeps_the_others() {
    let mut f = three_buses();
    send(&mut f, json!({"track": "A1", "bus": "B2"}));
    send(
        &mut f,
        json!({"track": "A1", "bus": "B3", "level_db": -3.0}),
    );
    f.ok(req("bus.remove", json!({"bus": "B2"})));
    assert_eq!(sends(&f, "A1"), ["B3 -3 false true"]);
}

#[test]
fn bus_format_keeps_the_sends_to_the_kept_buses() {
    let mut f = three_buses();
    send(&mut f, json!({"track": "A1", "bus": "B2"}));
    send(&mut f, json!({"track": "A1", "bus": "B3", "pre": true}));
    let rows = json!([{"bus": "B1"}, {"bus": "B3"}]);
    f.ok(req("bus.format", json!({"buses": rows})));
    assert_eq!(sends(&f, "A1"), ["B3 0 true true"]);
}

#[test]
fn the_undo_of_send_set_gives_back_the_level() {
    let mut f = three_buses();
    send(
        &mut f,
        json!({"track": "A1", "bus": "B2", "level_db": -6.0}),
    );
    f.ok(req(
        "send.set",
        json!({"track": "A1", "bus": "B2", "level_db": 3.0}),
    ));
    f.ok(req("history.undo", json!({})));
    assert_eq!(sends(&f, "A1"), ["B2 -6 false true"]);
}

#[test]
fn bus_list_names_the_tracks_that_send_to_a_bus() {
    let mut f = three_buses();
    send(&mut f, json!({"track": "A1", "bus": "B3"}));
    let list = f.ok(req("bus.list", json!({}))).result;
    assert_eq!(
        (list[1]["sends"].clone(), list[2]["sends"].clone()),
        (json!([]), json!(["A1"]))
    );
}

#[test]
fn a_heard_send_goes_to_the_plan() {
    let mut f = three_buses();
    send(
        &mut f,
        json!({"track": "A1", "bus": "B3", "level_db": -6.0, "pre": true}),
    );
    let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
    let s = &plan.strips[0].sends;
    assert_eq!(
        (s.len(), s[0].bus, s[0].gain_db, s[0].pre),
        (1, 2, -6.0, true)
    );
}

#[test]
fn a_send_that_is_off_is_not_in_the_plan() {
    let mut f = three_buses();
    send(&mut f, json!({"track": "A1", "bus": "B2"}));
    f.ok(req(
        "send.set",
        json!({"track": "A1", "bus": "B2", "on": false}),
    ));
    let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
    assert_eq!(plan.strips[0].sends.len(), 0);
}

#[test]
fn a_track_with_no_outputs_is_heard_through_its_send() {
    let mut f = three_buses();
    f.ok(req("track.set", json!({"track": "A1", "outputs": []})));
    send(&mut f, json!({"track": "A1", "bus": "B2"}));
    let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
    assert_eq!((plan.strips.len(), plan.strips[0].outputs.len()), (1, 0));
}

#[test]
fn normalize_measures_a_clip_without_its_sends() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let c = f.append("m1", 0, 50);
    f.ok(req("bus.add", json!({})));
    send(&mut f, json!({"track": "A1", "bus": "B2"}));
    let plan = crate::render::sound_alone(f.editor.project(), &c).unwrap();
    assert_eq!(plan.strips[0].sends.len(), 0);
}

#[test]
fn an_otio_file_brings_back_the_sends() {
    let mut f = three_buses();
    send(
        &mut f,
        json!({"track": "A1", "bus": "B3", "level_db": -4.5, "pre": true}),
    );
    let doc = crate::otio::export(
        f.editor.project(),
        "t",
        None,
        crate::otio::Locations::Absolute,
    )
    .unwrap();
    let mut other = Fixture::new(&[(4.0, true)]);
    other.ok(req("timeline.import", json!({"otio": doc})));
    assert_eq!(sends(&other, "A1"), ["B3 -4.5 true true"]);
}

#[test]
fn track_list_gives_the_sends_of_a_track() {
    let mut f = three_buses();
    send(
        &mut f,
        json!({"track": "A1", "bus": "B2", "level_db": -6.0}),
    );
    let list = f.ok(req("track.list", json!({}))).result;
    let a1 = (list.as_array().unwrap().iter())
        .find(|t| t["id"] == "A1")
        .unwrap();
    assert_eq!(a1["sends"], json!([{"bus": "B2", "level_db": -6.0}]));
}
