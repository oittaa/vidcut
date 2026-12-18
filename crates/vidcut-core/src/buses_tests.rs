use serde_json::{Value, json};

use crate::test_support::{self, Fixture};
use vidcut_project::model::{BusId, BusOrTrack, TrackFormat};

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

fn outputs(f: &Fixture, track: &str) -> Vec<BusId> {
    test_support::track(f.editor.project(), &f.sheet(), track)
        .unwrap()
        .outputs
        .clone()
}

#[test]
fn a_new_timeline_has_one_stereo_bus() {
    let mut f = with_sound();
    let list = f.ok(req("bus.list", json!({}))).result;
    assert_eq!(
        list,
        json!([{
            "id": "B1", "name": "Bus 1", "format": "stereo", "channels": 2,
            "volume_db": 0.0, "muted": false, "outputs": [], "pan": 0.0,
            "tracks": ["A1"], "sends": [], "bus_sends": [], "vca": null,
            "inserts": [], "effects_in": true, "effects_order": "fx_dy_eq",
            "dynamics": null,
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
fn a_timeline_has_256_buses_at_most() {
    let mut f = with_sound();
    for _ in 0..255 {
        f.ok(req("bus.add", json!({"format": "7.1"})));
    }
    let e = f.err(req("bus.add", json!({"format": "7.1"})));
    assert_eq!(e.message, "257 buses, more than 256");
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
fn added_buses_fill_the_free_numbers_from_the_lowest() {
    let mut f = with_sound();
    for _ in 0..3 {
        f.ok(req("bus.add", json!({})));
    }
    f.ok(req("bus.remove", json!({"bus": "B2"})));
    f.ok(req("bus.remove", json!({"bus": "B3"})));
    f.ok(req("bus.add", json!({})));
    f.ok(req("bus.add", json!({})));
    let ids: Vec<String> = names(&mut f).iter().map(|n| n[..4].to_string()).collect();
    assert_eq!(ids, ["\"B1\"", "\"B4\"", "\"B2\"", "\"B3\""]);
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
    let buses = f.editor.project().buses();
    assert_eq!(outputs(&f, "A1"), [buses[0].id, buses[1].id]);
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
    let buses = f.editor.project().buses();
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 50).unwrap();
    let ids: Vec<BusOrTrack> = plan.buses.iter().map(|b| b.id).collect();
    assert_eq!(
        (ids, plan.strips[0].outputs.clone()),
        (
            vec![BusOrTrack::Bus(buses[0].id), BusOrTrack::Bus(buses[1].id)],
            vec![1]
        )
    );
}

#[test]
fn two_buses_of_one_number_are_refused() {
    let b1 = vidcut_project::model::Bus::first();
    let b2 = vidcut_project::model::Bus::next(std::slice::from_ref(&b1), TrackFormat::Stereo);
    let dup = vidcut_project::model::Bus::new(b2.id, TrackFormat::Mono);
    let buses = [b1, b2, dup];
    let why = vidcut_edit::ops::buses::problem(&buses);
    assert_eq!(why.as_deref(), Some("two buses are B2"));
}

#[test]
fn removing_a_bus_takes_it_out_of_the_outputs() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "stereo"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": ["B2"]})));
    f.ok(req("bus.remove", json!({"bus": "B2"})));
    assert_eq!(outputs(&f, "A1"), Vec::<BusId>::new());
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
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 50).unwrap();
    assert_eq!((plan.audio.len(), plan.strips.len()), (0, 0));
}

#[test]
fn normalize_measures_a_clip_without_the_buses() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let c = f.append("m1", 0, 50);
    f.ok(req("bus.set", json!({"bus": "B1", "volume_db": -6.0})));
    let plan = vidcut_plan::render::sound_alone(f.editor.project(), &f.sheet(), c).unwrap();
    assert_eq!((plan.buses.len(), plan.bus), (0, 0));
}

#[test]
fn normalize_measures_a_clip_on_a_track_with_no_outputs() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let c = f.append("m1", 0, 50);
    f.ok(req("track.set", json!({"track": "A1", "outputs": []})));
    let plan = vidcut_plan::render::sound_alone(f.editor.project(), &f.sheet(), c).unwrap();
    assert_eq!((plan.audio.len(), plan.strips.len()), (1, 1));
}

#[test]
fn a_plan_without_sound_still_has_the_buses() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "5.1"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": []})));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 50).unwrap();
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
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 50).unwrap();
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
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 50).unwrap();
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
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 50).unwrap();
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
        ("Dialog", vec![p.buses()[1].id])
    );
}

fn outputs_of(p: &vidcut_project::Project) -> Vec<BusId> {
    test_support::track(p, &p.open_sheet(), "A1")
        .unwrap()
        .outputs
        .clone()
}

#[test]
fn an_otio_file_brings_back_the_buses_and_outputs() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "mono", "name": "Dialog"})));
    f.ok(req(
        "track.set",
        json!({"track": "A1", "outputs": ["B1", "B2"]}),
    ));
    let doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let mut other = Fixture::new(&[(4.0, true)]);
    other.ok(req("timeline.import", json!({"otio": doc})));
    let b = other.editor.project().buses();
    assert_eq!(outputs(&other, "A1"), [b[0].id, b[1].id]);
    assert_eq!(names(&mut other)[1], "\"B2\" \"Dialog\" \"mono\"");
}

#[test]
fn shared_bus_send_shares_level_detaches_on_bus_remove_and_removes_all_in_one_undo() {
    let mut f = with_sound();
    for _ in 0..3 {
        f.ok(req("bus.add", json!({})));
    }
    f.ok(req(
        "send.add",
        json!({"track": "A1", "bus": ["B3", "B4"], "level_db": -6.0}),
    ));
    let p = f.editor.project();
    let buses = p.buses();
    let (b3, b4) = (buses[2].id, buses[3].id);
    let s = &test_support::track(p, &p.open_sheet(), "A1").unwrap().sends[0];
    assert_eq!(s.buses, [b3, b4]);
    assert_eq!(s.label(&buses), "Bus 3 + Bus 4");
    assert_eq!(s.strip_label(&buses), "+ Bus 3");
    let plan = vidcut_plan::render::flatten(p, &p.open_sheet(), 0, 50).unwrap();
    let targets: Vec<(usize, f64)> = plan.strips[0]
        .sends
        .iter()
        .map(|s| (s.bus, s.gain_db))
        .collect();
    assert_eq!(targets, [(2, -6.0), (3, -6.0)]);

    f.ok(req(
        "send.set",
        json!({"track": "A1", "bus": "B4", "level_db": -3.0}),
    ));
    assert_eq!(
        test_support::track(f.editor.project(), &f.sheet(), "A1")
            .unwrap()
            .sends[0]
            .level_db,
        -3.0
    );

    f.ok(req(
        "send.remove",
        json!({"track": "A1", "bus": "B3", "only": true}),
    ));
    assert_eq!(
        test_support::track(f.editor.project(), &f.sheet(), "A1")
            .unwrap()
            .sends[0]
            .buses,
        [b4]
    );
    f.ok(req("history.undo", json!({})));
    assert_eq!(
        test_support::track(f.editor.project(), &f.sheet(), "A1")
            .unwrap()
            .sends[0]
            .buses,
        [b3, b4]
    );

    f.ok(req("send.remove", json!({"track": "A1", "bus": "B3"})));
    assert!(
        test_support::track(f.editor.project(), &f.sheet(), "A1")
            .unwrap()
            .sends
            .is_empty()
    );
    f.ok(req("history.undo", json!({})));
    assert_eq!(
        test_support::track(f.editor.project(), &f.sheet(), "A1")
            .unwrap()
            .sends[0]
            .buses,
        [b3, b4]
    );

    f.ok(req("bus.remove", json!({"bus": "B3"})));
    assert_eq!(
        test_support::track(f.editor.project(), &f.sheet(), "A1")
            .unwrap()
            .sends[0]
            .buses,
        [b4]
    );
    f.ok(req("bus.remove", json!({"bus": "B4"})));
    assert!(
        test_support::track(f.editor.project(), &f.sheet(), "A1")
            .unwrap()
            .sends
            .is_empty()
    );
}

#[test]
fn bus_sends_of_a_bus_route_refuse_cycles_and_roundtrip_in_otio() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "mono"})));
    f.ok(req("bus.add", json!({"format": "stereo"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": ["B2"]})));
    f.ok(req(
        "send.add",
        json!({"track": "B2", "bus": "B3", "level_db": -6.0, "pan": -50.0, "pre": true}),
    ));
    let listed = f.ok(req("bus.list", json!({}))).result;
    assert_eq!(listed[1]["bus_sends"][0]["buses"], json!(["B3"]));
    assert_eq!(listed[2]["sends"], json!(["B2"]));

    assert_eq!(
        f.err(req("bus.set", json!({"bus": "B3", "outputs": ["B2"]})))
            .message,
        "the buses output to each other in a loop"
    );
    assert_eq!(
        f.err(req("send.add", json!({"track": "B3", "bus": "B2"})))
            .message,
        "the buses output to each other in a loop"
    );
    assert_eq!(
        f.err(req("send.add", json!({"track": "B2", "bus": "B2"})))
            .message,
        "B2 cannot send to itself"
    );
    assert_eq!(
        f.err(req("bus.set", json!({"bus": "B2", "outputs": ["B3"]})))
            .message,
        "B2 sends to B3: it cannot also output to it"
    );
    assert_eq!(
        f.err(req(
            "send.add",
            json!({"track": "B3", "bus": "B1", "pan": 20.0})
        ))
        .message,
        "only a send of a Mono track or bus has a pan"
    );

    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 50).unwrap();
    let send = &plan.buses[1].sends[0];
    assert_eq!(
        (send.bus, send.gain_db, send.pan, send.pre),
        (2, -6.0, Some(-50.0), true)
    );

    let doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let notes = vidcut_interop::otio::unheard(f.editor.project(), &f.sheet(), None);
    assert!(notes.iter().any(|(k, _)| *k == "bus_sends_kept"));
    let mut other = Fixture::new(&[(4.0, true)]);
    other.ok(req("timeline.import", json!({"otio": doc})));
    let b3 = other.editor.project().buses()[2].id;
    let back = &other.editor.project().buses()[1].sends;
    assert_eq!(back.len(), 1);
    assert_eq!(
        (
            back[0].buses.as_slice(),
            back[0].level_db,
            back[0].pan,
            back[0].pre
        ),
        (&[b3][..], -6.0, -50.0, true)
    );
}

#[test]
fn vca_automation_edits_plans_and_roundtrips_in_otio() {
    let mut f = with_sound();
    f.ok(req("bus.add", json!({"format": "stereo"})));
    f.ok(req("track.set", json!({"track": "A1", "outputs": ["B2"]})));
    f.ok(req("vca.assign", json!({"strip": "A1", "vca": "VCA1"})));
    f.ok(req("vca.assign", json!({"strip": "B2", "vca": "VCA1"})));
    f.ok(req("vca.assign", json!({"strip": "VCA1", "vca": "VCA2"})));
    f.ok(req("automation.button", json!({"on": true, "at": "0f"})));
    f.ok(req(
        "vca.set",
        json!({"vca": "VCA1", "automation_armed": true}),
    ));
    f.ok(req(
        "automation.add",
        json!({"track": "VCA1", "param": "fader", "at": "10f", "value": -6.0}),
    ));
    f.ok(req(
        "automation.add",
        json!({"track": "VCA1", "param": "fader", "at": "30f", "value": -12.0}),
    ));
    f.ok(req(
        "automation.add",
        json!({"track": "VCA1", "param": "mute", "at": "20f", "value": 1.0}),
    ));
    assert_eq!(
        f.err(req(
            "automation.add",
            json!({"track": "VCA1", "param": "pan", "at": "10f", "value": 0.0}),
        ))
        .message,
        "VCA1 has no pan: a VCA automates fader and mute"
    );

    let listed = f
        .ok(req("automation.list", json!({"track": "VCA1"})))
        .result;
    assert_eq!(listed[0]["fader"].as_array().unwrap().len(), 2);
    assert_eq!(listed[0]["mute"].as_array().unwrap().len(), 1);
    assert!(listed[0].get("pan").is_none());

    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 50).unwrap();
    assert_eq!(plan.strips[0].vca_faders.len(), 1);
    assert_eq!(plan.strips[0].vca_mutes.len(), 1);
    assert_eq!(plan.buses[1].vca_faders.len(), 1);
    assert_eq!(plan.buses[1].vca_mutes.len(), 1);

    let doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let notes = vidcut_interop::otio::unheard(f.editor.project(), &f.sheet(), None);
    assert!(notes.iter().any(|(k, _)| *k == "track_automation_kept"));
    let mut other = Fixture::new(&[(4.0, true)]);
    other.ok(req("timeline.import", json!({"otio": doc})));
    let vca1 = other
        .editor
        .project()
        .vca(vidcut_project::model::FIRST_VCA)
        .unwrap();
    assert_eq!(vca1.automation.fader.len(), 2);
    assert_eq!(vca1.automation.mute.len(), 1);
}
