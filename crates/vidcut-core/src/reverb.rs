use std::f64::consts::PI;
use std::ops::RangeInclusive;

use crate::equalizer::{Biquad, Curve};
use crate::error::{Error, Result};
use crate::model::Reverb;
use crate::request::ReverbSet;

pub const ROOM_HEIGHT_M: RangeInclusive<f64> = 2.0..=10.0;
pub const ROOM_LENGTH_M: RangeInclusive<f64> = 3.0..=30.0;
pub const ROOM_WIDTH_M: RangeInclusive<f64> = 4.0..=40.0;
pub const PRE_DELAY_MS: RangeInclusive<f64> = -200.0..=200.0;
pub const REVERB_TIME_MS: RangeInclusive<f64> = 100.0..=4000.0;
pub const DISTANCE_M: RangeInclusive<f64> = 0.01..=30.0;
pub const BRIGHTNESS: RangeInclusive<f64> = 6.0..=100.0;
pub const MODULATION: RangeInclusive<f64> = 0.0..=100.0;
pub const LOW_FREQ_HZ: RangeInclusive<f64> = 150.0..=500.0;
pub const HIGH_FREQ_HZ: RangeInclusive<f64> = 1000.0..=16000.0;
pub const TONE_DB: RangeInclusive<f64> = -18.0..=6.0;
pub const DRY_WET: RangeInclusive<f64> = 0.0..=100.0;
pub const LEVEL_DB: RangeInclusive<f64> = LEVEL_OFF..=6.02;
pub const LEVEL_OFF: f64 = -42.4;
pub const MOST_CHANNELS: usize = 2;

const SPEED_OF_SOUND: f64 = 340.0;
const AZIMUTH_DEG: f64 = 54.0;
const ELEVATION_DEG: f64 = -18.0;
const WALL_MARGIN: f64 = 0.025;
const MEASURED_RATE: f64 = 48000.0;
const FLOOR_SAMPLES: f64 = 14.0;
const FIRST_SAMPLES: f64 = 4.0;
const SHELF_Q: f64 = 1.0 / 3.0;
const SHELF_SPREAD: f64 = 80.0;

const IMAGES: [[i8; 3]; 16] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, 0, 1],
    [0, 0, -1],
    [1, -1, 0],
    [-1, 1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [1, 0, -1],
    [-1, 0, 1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, 1, -1],
    [0, -1, 1],
    [0, -1, -1],
];

const CROSS: [f64; 16] = [
    1.0, 1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0, -1.0, 1.0, -1.0, -1.0, -1.0, -1.0, 1.0,
];

const MONO: [f64; 16] = [
    1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0, -1.0, 1.0,
];

pub fn first() -> Reverb {
    Reverb {
        on: true,
        room_height_m: 4.0,
        room_length_m: 20.112417,
        room_width_m: 12.430139,
        pre_delay_ms: 0.0,
        reverb_time_ms: 950.0,
        distance_m: 4.0,
        brightness: 50.0,
        modulation: 2.0,
        early_low_freq_hz: 300.0,
        early_high_freq_hz: 10000.0,
        early_low_gain_db: 0.0,
        early_high_gain_db: 0.0,
        late_low_freq_hz: 300.0,
        late_high_freq_hz: 10000.0,
        late_low_gain_db: 0.0,
        late_high_gain_db: 0.0,
        dry_wet: 100.0,
        direct_db: 0.0,
        early_db: 0.0,
        late_db: 0.0,
    }
}

fn in_range(name: &str, v: f64, range: &RangeInclusive<f64>) -> Result<()> {
    if range.contains(&v) {
        return Ok(());
    }
    Err(Error::invalid(format!(
        "reverb {name} {v} is outside {}..{}",
        range.start(),
        range.end()
    )))
}

fn checked(r: &Reverb) -> Result<()> {
    in_range("room height", r.room_height_m, &ROOM_HEIGHT_M)?;
    in_range("room length", r.room_length_m, &ROOM_LENGTH_M)?;
    in_range("room width", r.room_width_m, &ROOM_WIDTH_M)?;
    in_range("pre-delay", r.pre_delay_ms, &PRE_DELAY_MS)?;
    in_range("reverb time", r.reverb_time_ms, &REVERB_TIME_MS)?;
    in_range("distance", r.distance_m, &DISTANCE_M)?;
    in_range("brightness", r.brightness, &BRIGHTNESS)?;
    in_range("modulation", r.modulation, &MODULATION)?;
    in_range("early low freq", r.early_low_freq_hz, &LOW_FREQ_HZ)?;
    in_range("early high freq", r.early_high_freq_hz, &HIGH_FREQ_HZ)?;
    in_range("early low gain", r.early_low_gain_db, &TONE_DB)?;
    in_range("early high gain", r.early_high_gain_db, &TONE_DB)?;
    in_range("late low freq", r.late_low_freq_hz, &LOW_FREQ_HZ)?;
    in_range("late high freq", r.late_high_freq_hz, &HIGH_FREQ_HZ)?;
    in_range("late low gain", r.late_low_gain_db, &TONE_DB)?;
    in_range("late high gain", r.late_high_gain_db, &TONE_DB)?;
    in_range("dry/wet", r.dry_wet, &DRY_WET)?;
    in_range("direct level", r.direct_db, &LEVEL_DB)?;
    in_range("early level", r.early_db, &LEVEL_DB)?;
    in_range("late level", r.late_db, &LEVEL_DB)
}

fn apply(mut r: Reverb, set: &ReverbSet) -> Reverb {
    let put = |v: &mut f64, s: Option<f64>| *v = s.unwrap_or(*v);
    r.on = set.on.unwrap_or(r.on);
    put(&mut r.room_height_m, set.room_height_m);
    put(&mut r.room_length_m, set.room_length_m);
    put(&mut r.room_width_m, set.room_width_m);
    put(&mut r.pre_delay_ms, set.pre_delay_ms);
    put(&mut r.reverb_time_ms, set.reverb_time_ms);
    put(&mut r.distance_m, set.distance_m);
    put(&mut r.brightness, set.brightness);
    put(&mut r.modulation, set.modulation);
    put(&mut r.early_low_freq_hz, set.early_low_freq_hz);
    put(&mut r.early_high_freq_hz, set.early_high_freq_hz);
    put(&mut r.early_low_gain_db, set.early_low_gain_db);
    put(&mut r.early_high_gain_db, set.early_high_gain_db);
    put(&mut r.late_low_freq_hz, set.late_low_freq_hz);
    put(&mut r.late_high_freq_hz, set.late_high_freq_hz);
    put(&mut r.late_low_gain_db, set.late_low_gain_db);
    put(&mut r.late_high_gain_db, set.late_high_gain_db);
    put(&mut r.dry_wet, set.dry_wet);
    put(&mut r.direct_db, set.direct_db);
    put(&mut r.early_db, set.early_db);
    put(&mut r.late_db, set.late_db);
    r
}

pub fn check(set: &ReverbSet) -> Result<()> {
    checked(&apply(first(), set))
}

pub fn patched(old: Option<Reverb>, set: &ReverbSet) -> Result<Reverb> {
    let r = apply(old.unwrap_or_else(first), set);
    checked(&r)?;
    Ok(r)
}

pub fn problem(r: &Reverb) -> Option<String> {
    checked(r).err().map(|e| e.message)
}

pub fn room_size(r: &Reverb) -> f64 {
    r.room_length_m * r.room_width_m
}

pub fn room_ratio(r: &Reverb) -> f64 {
    r.room_length_m / r.room_width_m
}

impl Reverb {
    pub fn heard(&self) -> bool {
        self.on && self.dry_wet > 0.0
    }
}

fn level(db: f64) -> f64 {
    if db <= LEVEL_OFF {
        0.0
    } else {
        10f64.powf(db / 20.0)
    }
}

fn wet(r: &Reverb) -> f64 {
    r.dry_wet / 100.0
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Echo {
    pub delay: usize,
    pub gain: f64,
    pub cross: f64,
    pub mono: f64,
}

struct Room {
    size: [f64; 3],
    listener: [f64; 3],
    source: [f64; 3],
}

fn room(r: &Reverb) -> Room {
    let size = [r.room_length_m, r.room_width_m, r.room_height_m];
    let (az, el) = (AZIMUTH_DEG.to_radians(), ELEVATION_DEG.to_radians());
    let aim = [el.cos() * az.cos(), el.cos() * az.sin(), el.sin()];
    let listener = size.map(|s| s / 2.0);
    let source = std::array::from_fn(|a| {
        (listener[a] + r.distance_m * aim[a])
            .clamp(WALL_MARGIN * size[a], (1.0 - WALL_MARGIN) * size[a])
    });
    Room {
        size,
        listener,
        source,
    }
}

fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn heard_distance(room: &Room) -> f64 {
    apart(room.source, room.listener)
}

pub fn direct_gain(r: &Reverb) -> f64 {
    let d = heard_distance(&room(r));
    (level(r.direct_db) / (1.0 + d)).powf(wet(r))
}

pub fn early_gain(r: &Reverb) -> f64 {
    wet(r) * level(r.early_db)
}

fn samples(at_measured: f64, rate: f64) -> i64 {
    (at_measured * rate / MEASURED_RATE).round() as i64
}

pub fn echoes(r: &Reverb, rate: u32) -> Vec<Echo> {
    let rate = f64::from(rate);
    let room = room(r);
    let d = heard_distance(&room);
    let mut paths: Vec<f64> = IMAGES
        .iter()
        .map(|n| {
            let image = std::array::from_fn(|a| match n[a] {
                0 => room.source[a],
                -1 => -room.source[a],
                _ => 2.0 * room.size[a] - room.source[a],
            });
            apart(image, room.listener)
        })
        .collect();
    paths.sort_by(f64::total_cmp);
    let floor = samples(FLOOR_SAMPLES, rate);
    let delays: Vec<i64> = paths
        .iter()
        .map(|p| (((p - d) * rate / SPEED_OF_SOUND).round() as i64).max(floor))
        .collect();
    let earliest = delays.iter().copied().min().unwrap_or(floor);
    let shift = ((r.pre_delay_ms * rate / 1000.0).round() as i64)
        .max(samples(FIRST_SAMPLES, rate) - earliest);
    (paths.iter().zip(&delays).enumerate())
        .map(|(i, (p, n))| Echo {
            delay: (n + shift) as usize,
            gain: 1.0 / (1.0 + p),
            cross: CROSS[i],
            mono: MONO[i],
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tone {
    pub low_freq_hz: f64,
    pub high_freq_hz: f64,
    pub low_gain_db: f64,
    pub high_gain_db: f64,
}

impl Tone {
    pub fn early(r: &Reverb) -> Self {
        Self {
            low_freq_hz: r.early_low_freq_hz,
            high_freq_hz: r.early_high_freq_hz,
            low_gain_db: r.early_low_gain_db,
            high_gain_db: r.early_high_gain_db,
        }
    }
}

fn shelf_freq(shown: f64, gain_db: f64, high: bool, rate: f64) -> f64 {
    let spread = 10f64.powf(gain_db.abs() / SHELF_SPREAD);
    let k = if high { spread } else { spread.recip() };
    rate / PI * ((PI * shown / rate).tan() * k).atan()
}

impl Curve for Tone {
    fn stages(&self, rate: f64) -> Vec<Biquad> {
        [
            (false, self.low_freq_hz, self.low_gain_db),
            (true, self.high_freq_hz, self.high_gain_db),
        ]
        .into_iter()
        .filter(|(_, _, gain)| *gain != 0.0)
        .map(|(high, freq, gain)| {
            Biquad::shelf(
                high,
                gain,
                shelf_freq(freq, gain, high, rate),
                SHELF_Q,
                rate,
            )
        })
        .collect()
    }
}
