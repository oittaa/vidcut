pub const GAIN: std::ops::RangeInclusive<f64> = -100.0..=30.0;
pub const FADER: std::ops::RangeInclusive<f64> = -100.0..=10.0;
pub const TRIM_DB: std::ops::RangeInclusive<f64> = -18.0..=24.0;
pub const PAN: std::ops::RangeInclusive<f64> = -100.0..=100.0;

pub fn fader_silent(volume_db: f64) -> bool {
    volume_db <= *FADER.start()
}

pub const FADER_TRAVEL: f64 = 66.0;

const FADER_LAW: [(f64, f64); 23] = [
    (0.0, 10.0),
    (3.0, 8.5),
    (6.0, 6.6),
    (9.0, 4.8),
    (12.0, 3.1),
    (15.0, 1.3),
    (18.0, -0.3),
    (21.0, -2.1),
    (24.0, -3.8),
    (27.0, -5.6),
    (30.0, -7.4),
    (33.0, -9.1),
    (36.0, -12.0),
    (39.0, -16.0),
    (42.0, -19.0),
    (45.0, -24.0),
    (48.0, -31.0),
    (51.0, -38.0),
    (54.0, -45.0),
    (57.0, -54.0),
    (60.0, -68.0),
    (63.0, -95.0),
    (66.0, -100.0),
];

pub fn fader_db(px: f64) -> f64 {
    let px = px.clamp(0.0, FADER_TRAVEL);
    let at = FADER_LAW
        .partition_point(|&(p, _)| p <= px)
        .clamp(1, FADER_LAW.len() - 1);
    let ((p0, d0), (p1, d1)) = (FADER_LAW[at - 1], FADER_LAW[at]);
    d0 + (d1 - d0) * (px - p0) / (p1 - p0)
}

pub fn fader_px(db: f64) -> f64 {
    let at = FADER_LAW
        .partition_point(|&(_, d)| d >= db)
        .clamp(1, FADER_LAW.len() - 1);
    let ((p0, d0), (p1, d1)) = (FADER_LAW[at - 1], FADER_LAW[at]);
    (p0 + (p1 - p0) * (db - d0) / (d1 - d0)).clamp(0.0, FADER_TRAVEL)
}
