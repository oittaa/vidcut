use crate::render::{Dip, DipGrid};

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
