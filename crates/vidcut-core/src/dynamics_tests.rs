use std::f32::consts::PI;

use serde_json::{Value, json};

use crate::test_support::{self, Fixture};
use vidcut_project::dynamics::{Dynamics, first};
use vidcut_project::equalizer::{self, track};
use vidcut_project::model::{
    BusOrTrack, Compressor, EqKind, EqType, Expander, TrackDynamics, TrackEqualizer,
};

const RATE: u32 = 48_000;

fn req(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

fn three_audio_tracks() -> Fixture {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(req("track.add", json!({ "kind": "audio", "count": 3 })));
    f
}

fn set_dynamics(f: &mut Fixture, track: &str, dynamics: Value) {
    f.ok(req(
        "track.set",
        json!({ "track": track, "dynamics": dynamics }),
    ));
}

fn dynamics_of(f: &Fixture, track: &str) -> TrackDynamics<String> {
    let p = f.editor.project();
    let t = test_support::track(p, &f.sheet(), track).unwrap();
    p.tracks(&f.sheet())
        .write_dynamics(t.dynamics.as_ref().unwrap())
}

fn compressing(gate: Option<f64>) -> TrackDynamics {
    let base = first();
    TrackDynamics {
        expander: Expander {
            on: gate.is_some(),
            gate: true,
            threshold_db: gate.unwrap_or(-35.0),
            ..base.expander
        },
        compressor: Compressor {
            on: true,
            threshold_db: -30.0,
            ratio: 4.0,
            ..base.compressor
        },
        ..base
    }
}

fn gain_db(out: f32) -> f64 {
    20.0 * f64::from(out / 0.25).log10()
}

#[test]
fn a_preset_sets_its_values_and_keeps_the_sidechain() {
    let mut f = three_audio_tracks();
    let sidechain = json!({ "on": true, "source": "A2" });
    set_dynamics(&mut f, "A1", json!({ "sidechain": sidechain }));
    set_dynamics(&mut f, "A1", json!({ "preset": "music_pumper" }));
    let d = dynamics_of(&f, "A1");
    let c = d.compressor;
    assert_eq!(
        (
            c.threshold_db,
            c.ratio,
            c.attack_ms,
            c.hold_ms,
            c.release_ms
        ),
        (-12.3, 3.0, 10.0, 32.0, 50.0)
    );
    assert_eq!((d.limiter.on, d.limiter.threshold_db), (false, -11.1));
    assert_eq!(d.makeup_db, 1.7);
    assert_eq!(
        (d.sidechain.on, d.sidechain.source),
        (true, Some("A2".into()))
    );
}

#[test]
fn the_sidechain_needs_a_source_to_be_on() {
    let mut f = three_audio_tracks();
    let e = f.err(req(
        "track.set",
        json!({ "track": "A1", "dynamics": { "sidechain": { "on": true } } }),
    ));
    assert_eq!(e.message, "the sidechain needs a source to be on");
}

#[test]
fn a_track_is_not_its_own_sidechain_source() {
    let mut f = three_audio_tracks();
    let e = f.err(req(
        "track.set",
        json!({ "track": "A1", "dynamics": { "sidechain": { "source": "A1" } } }),
    ));
    assert_eq!(e.message, "A1 can't be the sidechain source of itself");
}

#[test]
fn the_sidechain_source_follows_its_track_when_tracks_renumber() {
    let mut f = three_audio_tracks();
    set_dynamics(
        &mut f,
        "A1",
        json!({ "sidechain": { "source": "A3", "on": true } }),
    );
    f.ok(req("track.remove", json!({ "track": "A2" })));
    assert_eq!(dynamics_of(&f, "A1").sidechain.source, Some("A2".into()));
}

#[test]
fn removing_the_source_track_turns_the_sidechain_off() {
    let mut f = three_audio_tracks();
    set_dynamics(
        &mut f,
        "A1",
        json!({ "sidechain": { "source": "A2", "on": true } }),
    );
    f.ok(req("track.remove", json!({ "track": "A2" })));
    let c = dynamics_of(&f, "A1").sidechain;
    assert_eq!((c.on, c.source), (false, None));
}

#[test]
fn a_muted_source_track_still_keys_the_compressor() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    f.ok(req("track.add", json!({ "kind": "audio", "count": 2 })));
    f.append_on("m1", "A1", 0, 100);
    f.append_on("m2", "A2", 0, 100);
    let sidechain = json!({ "on": true, "source": "A2" });
    let dynamics = json!({ "compressor": { "on": true }, "sidechain": sidechain });
    set_dynamics(&mut f, "A1", dynamics);
    f.ok(req("track.set", json!({ "track": "A2", "muted": true })));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 100).unwrap();
    let key = plan.strips[0].key.clone().unwrap();
    let sources = key.audio[0]
        .iter()
        .filter(|piece| matches!(piece, vidcut_plan::render::AudioPiece::Source { .. }))
        .count();
    assert_eq!((plan.strips.len(), key.audio.len(), sources), (1, 1, 1));
}

#[test]
fn a_compound_clip_on_the_source_track_keys_the_compressor() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    f.ok(req("track.add", json!({ "kind": "audio", "count": 2 })));
    f.append_on("m1", "A1", 0, 100);
    f.append_on("m2", "A2", 0, 100);
    let inner = test_support::track(f.editor.project(), &f.sheet(), "A2")
        .unwrap()
        .clips[0]
        .id;
    f.ok(req("edit.compound", json!({ "clips": [inner] })));
    let sidechain = json!({ "on": true, "source": "A2" });
    let dynamics = json!({ "compressor": { "on": true }, "sidechain": sidechain });
    set_dynamics(&mut f, "A1", dynamics);
    f.ok(req("track.set", json!({ "track": "A2", "muted": true })));
    let plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 100).unwrap();
    let key = plan.strips[0].key.clone().unwrap();
    let inner = key.audio[0][0].mix().expect("the mix of the compound clip");
    assert_eq!((key.audio.len(), key.strips.len()), (1, 1));
    assert_eq!(
        inner.audio[0][0].file().map(|f| f.media),
        Some(f.editor.project().media.iter().nth(1).unwrap().id)
    );
}

#[test]
fn the_sidechain_turns_on_with_the_source_that_it_has() {
    let mut f = three_audio_tracks();
    set_dynamics(&mut f, "A1", json!({ "sidechain": { "source": "A2" } }));
    set_dynamics(&mut f, "A1", json!({ "sidechain": { "on": true } }));
    let c = dynamics_of(&f, "A1").sidechain;
    assert_eq!((c.on, c.source), (true, Some("A2".into())));
}

#[test]
fn a_stored_band_gain_past_20_db_is_a_problem() {
    let mut eq = track::first();
    eq.bands[1].gain = 99.0;
    assert_eq!(
        track::problem(&eq).as_deref(),
        Some("equalizer gain 99 is outside -20..20")
    );
}

#[test]
fn a_silent_key_leaves_a_loud_track_alone() {
    let mut run = Dynamics::track(&compressing(None), RATE, 1);
    let mut samples = vec![0.25f32; 4_800];
    run.run_keyed(&mut samples, Some(&vec![0.0; 4_800]));
    assert!(samples.iter().all(|&s| s == 0.25));
}

#[test]
fn the_keyed_compressor_follows_the_bursts_of_the_key() {
    let mut ends = Vec::new();
    for peak_db in [-12.0f32, -6.0] {
        let mut run = Dynamics::track(&compressing(None), RATE, 1);
        let peak = 10f32.powf(peak_db / 20.0);
        let key: Vec<f32> = (0..RATE)
            .map(|i| peak * (2.0 * PI * 3_000.0 * i as f32 / RATE as f32).sin())
            .collect();
        let mut samples = vec![0.25f32; key.len()];
        run.run_keyed(&mut samples, Some(&key));
        ends.push((gain_db(samples[samples.len() - 1]) * 100.0).round() / 100.0);
    }
    assert_eq!(ends, [-13.44, -17.94]);
}

#[test]
fn the_gate_reads_its_own_track_and_not_the_key() {
    let mut run = Dynamics::track(&compressing(Some(-10.0)), RATE, 1);
    let mut samples = vec![0.25f32; RATE as usize];
    run.run_keyed(&mut samples, Some(&vec![0.0; RATE as usize]));
    let end = gain_db(samples[samples.len() - 1]);
    assert_eq!((end * 1000.0).round() / 1000.0, -8.165);
}

#[test]
fn the_telephone_preset_sets_earth_its_gain_and_a_low_pass() {
    let mut f = three_audio_tracks();
    f.ok(req(
        "track.set",
        json!({ "track": "A1", "equalizer": { "preset": "general_telephone_effect" } }),
    ));
    let t = test_support::track(f.editor.project(), &f.sheet(), "A1").unwrap();
    let eq = t.equalizer.clone().unwrap();
    let low_pass = &eq.bands[5];
    assert_eq!((eq.on, eq.r#type, eq.gain_db), (true, EqType::Earth, 12.4));
    assert_eq!((low_pass.kind, low_pass.freq), (EqKind::LoPass, 2000.0));
}

#[test]
fn the_equalizer_gain_adds_at_all_frequencies() {
    let mut eq = TrackEqualizer {
        gain_db: 12.4,
        ..track::first()
    };
    for band in &mut eq.bands {
        band.on = false;
    }
    let at = |freq| (equalizer::response_db(&eq, freq, RATE) * 1e6).round() / 1e6;
    assert_eq!([at(100.0), at(10_000.0)], [12.4, 12.4]);
}

#[test]
fn a_new_track_equalizer_has_the_type_fire() {
    let mut f = three_audio_tracks();
    f.ok(req("track.set", json!({ "track": "A1", "equalizer": {} })));
    let t = test_support::track(f.editor.project(), &f.sheet(), "A1").unwrap();
    assert_eq!(t.equalizer.as_ref().unwrap().r#type, EqType::Fire);
}

#[test]
fn a_typed_band_gain_past_20_db_goes_to_20_db() {
    let mut f = three_audio_tracks();
    let bands = json!([{ "band": 2, "gain": 99 }, { "band": 3, "gain": -20.5 }]);
    f.ok(req(
        "track.set",
        json!({ "track": "A1", "equalizer": { "bands": bands } }),
    ));
    let t = test_support::track(f.editor.project(), &f.sheet(), "A1").unwrap();
    let eq = t.equalizer.as_ref().unwrap();
    assert_eq!((eq.bands[1].gain, eq.bands[2].gain), (20.0, -20.0));
}

#[test]
fn a_stored_sidechain_source_is_another_audio_track() {
    let mut f = three_audio_tracks();
    set_dynamics(&mut f, "A1", json!({ "compressor": { "on": true } }));
    let mut p = f.editor.project().clone();
    let id =
        |name: &str| BusOrTrack::Track(test_support::track_id(&p, &p.open_sheet(), name).unwrap());
    let (a1, v1) = (id("A1"), id("V1"));
    let missing = BusOrTrack::Track(p.alloc_track_id());
    let mut keyed = |source: BusOrTrack| {
        let sheet = p.open_sheet();
        let t = test_support::track_mut(&mut p, &sheet, "A1").unwrap();
        t.dynamics.as_mut().unwrap().sidechain.source = Some(source);
        vidcut_edit::validate::violations(&p, &sheet)
    };
    assert_eq!(
        [keyed(a1), keyed(v1), keyed(missing)],
        [
            vec!["track A1: A1 can't be the sidechain source of itself".to_string()],
            vec![
                "track A1: V1 is not an audio track: it can't be the sidechain source of A1"
                    .to_string()
            ],
            vec!["track A1: the sidechain of A1 reads a track that is gone".to_string()],
        ]
    );
}
