use serde_json::json;

use crate::test_support::{self, Fixture};
use vidcut_plan::render::{Dip, DipGrid};
use vidcut_project::model::{Duck, NextIds};

fn dip(lookahead_ms: f64, rise_ms: f64, grid: Option<DipGrid>) -> Dip {
    let ms = |v: f64| v * 48.0;
    let mut d = Dip {
        amount_db: 10.0,
        lookahead: ms(lookahead_ms),
        rise: ms(rise_ms),
        hold: ms(150.0),
        recovery: ms(750.0),
        active: Vec::new(),
        grid,
        steps: None,
    };
    d.heard(vec![(96_000, 110_400)]);
    d
}

fn level(lookahead_ms: f64, rise_ms: f64) -> Dip {
    let grid = DipGrid {
        at: 0,
        rate: 48_000,
    };
    dip(lookahead_ms, rise_ms, Some(grid))
}

fn near(d: &Dip, s: i64, db: f64) -> bool {
    (d.gain_db(s) - db).abs() < 0.003
}

#[test]
fn a_fall_by_level_starts_on_the_10_ms_grid() {
    let d = level(15.0, 10.0);
    assert_eq!(d.gain_db(94_079), 0.0);
    assert!(near(&d, 94_080, -0.426));
}

#[test]
fn the_gain_by_level_changes_every_16_samples() {
    let d = level(15.0, 10.0);
    assert_eq!(d.gain(94_080), d.gain(94_095));
    assert!(near(&d, 94_096, -0.8419));
}

#[test]
fn a_fall_by_level_with_a_rise_time_of_10_ms_lasts_more_than_one_block() {
    let d = level(15.0, 10.0);
    assert!(near(&d, 94_560, -8.2162));
    assert!(near(&d, 95_040, -9.7784));
}

#[test]
fn a_fall_by_level_follows_a_half_cosine_at_the_block_ends() {
    let d = level(15.0, 100.0);
    assert!(near(&d, 90_720, -0.9464));
    assert!(near(&d, 91_200, -2.0165));
    assert!(near(&d, 92_639, -6.3267));
    assert!(near(&d, 93_600, -8.945));
}

#[test]
fn a_recovery_by_level_starts_on_the_grid_after_the_hold_and_a_lag() {
    let d = level(15.0, 10.0);
    assert!(near(&d, 117_599, -10.0));
    assert!(near(&d, 117_600, -9.9997));
    assert!(near(&d, 135_600, -4.9684));
}

#[test]
fn the_recovery_lag_grows_with_the_lookahead_and_the_rise_time() {
    let d = level(100.0, 200.0);
    assert!(near(&d, 119_039, -10.0));
    assert!(near(&d, 119_040, -9.9997));
}

#[test]
fn ducking_by_speech_keeps_its_smooth_curve() {
    let d = dip(15.0, 10.0, None);
    assert!(near(&d, 95_040, -5.0));
    assert!(near(&d, 95_280, -10.0));
}

fn ducked(set: serde_json::Value) -> Duck {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(json!({"method": "track.add", "params": {"kind": "audio"}}));
    let mut duck = json!({"sources": ["A1"], "detect": "level"});
    duck.as_object_mut()
        .unwrap()
        .extend(set.as_object().unwrap().clone());
    f.ok(json!({"method": "track.set", "params": {"track": "A2", "duck": duck}}));
    test_support::track(f.editor.project(), &f.sheet(), "A2")
        .unwrap()
        .duck
        .clone()
        .unwrap()
}

#[test]
fn a_typed_ducker_value_above_its_range_goes_to_the_top() {
    let d = ducked(json!({
        "amount_db": 25.0, "lookahead_ms": 800.0, "rise_ms": 1500.0,
        "hold_ms": 1500.0, "recovery_ms": 1500.0, "threshold_db": 6.0,
    }));
    assert_eq!(d.amount(), 18.0);
    assert_eq!(d.lookahead(), 500.0);
    assert_eq!(d.rise(), 1000.0);
    assert_eq!(d.hold(), 1000.0);
    assert_eq!(d.recovery(), 1000.0);
    assert_eq!(d.threshold(), 0.0);
}

#[test]
fn a_typed_ducker_value_below_its_range_goes_to_the_bottom() {
    let d = ducked(json!({
        "amount_db": -5.0, "lookahead_ms": -5.0, "rise_ms": -5.0,
        "hold_ms": -5.0, "recovery_ms": -5.0, "threshold_db": -120.0,
    }));
    assert_eq!(d.amount(), 0.0);
    assert_eq!(d.lookahead(), 0.0);
    assert_eq!(d.rise(), 0.0);
    assert_eq!(d.hold(), 0.0);
    assert_eq!(d.recovery(), 0.0);
    assert_eq!(d.threshold(), -96.0);
}

#[test]
fn an_imported_ducking_takes_its_values_to_their_limits() {
    let d = Duck {
        amount_db: Some(25.0),
        recovery_ms: Some(1500.0),
        hold_ms: Some(-5.0),
        ..Duck::new(vec![NextIds::first().alloc_track()])
    }
    .clamped();
    assert_eq!(d.amount_db, Some(18.0));
    assert_eq!(d.recovery_ms, Some(1000.0));
    assert_eq!(d.hold_ms, Some(0.0));
}

#[test]
fn a_ducker_value_that_is_not_a_number_is_refused() {
    assert!(
        vidcut_project::duck::limited("hold_ms", f64::NAN, vidcut_project::duck::HOLD).is_err()
    );
    assert!(
        vidcut_project::duck::limited("hold_ms", f64::INFINITY, vidcut_project::duck::HOLD)
            .is_err()
    );
}

fn sources_of_new(audio_tracks: usize, duck: serde_json::Value) -> Vec<String> {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    for _ in 1..audio_tracks {
        f.ok(json!({"method": "track.add", "params": {"kind": "audio"}}));
    }
    f.ok(json!({"method": "track.set", "params": {"track": "A2", "duck": duck}}));
    let p = f.editor.project();
    let tracks = p.tracks(&f.sheet());
    let duck = test_support::track(p, &f.sheet(), "A2")
        .unwrap()
        .duck
        .clone()
        .unwrap();
    tracks.write_duck(&duck).sources
}

#[test]
fn a_new_ducking_with_one_other_audio_track_ducks_under_it() {
    assert_eq!(sources_of_new(2, json!({"detect": "level"})), ["A1"]);
}

#[test]
fn a_new_ducking_with_two_other_audio_tracks_has_no_sources() {
    assert!(sources_of_new(3, json!({"detect": "level"})).is_empty());
}

#[test]
fn all_other_tracks_makes_every_other_audio_track_a_source() {
    let set = json!({"all_other_tracks": true, "detect": "level"});
    assert_eq!(sources_of_new(3, set), ["A1", "A3"]);
}

#[test]
fn all_other_tracks_with_sources_is_refused() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 100);
    f.ok(json!({"method": "track.add", "params": {"kind": "audio"}}));
    let duck = json!({"all_other_tracks": true, "sources": ["A1"]});
    let e = f.err(json!({"method": "track.set", "params": {"track": "A2", "duck": duck}}));
    assert_eq!(
        e.message,
        "duck takes sources or all_other_tracks, not both"
    );
}
