use std::f64::consts::PI;
use std::ops::RangeInclusive;

use crate::equalizer::graphic::{Graphic, graphic};
use crate::equalizer::{Biquad, Curve, warped};
use crate::error::{Error, Result};
use crate::model::Reverb;
use crate::sound_sets::ReverbSet;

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
const BANDS: usize = 8;
const MIDDLE_BRIGHTNESS: f64 = 50.0;
const TIME_LOW_MS: f64 = 950.0;
const TIME_HIGH_MS: f64 = 2500.0;
const START_FIRST: f64 = 948.0;
const START_LEAST: f64 = 468.0;
const LINE_SCALE: f64 = 0.25;

const START_HEIGHT: [(f64, f64); 5] = [
    (2.0, 536.0),
    (3.0, 762.0),
    (4.0, 948.0),
    (6.0, 1218.0),
    (8.0, 1382.0),
];

const START_LENGTH: [(f64, f64); 5] = [
    (3.0, 468.0),
    (6.0, 676.0),
    (12.0, 912.0),
    (20.112417, 948.0),
    (25.0, 948.0),
];

const START_WIDTH: [(f64, f64); 5] = [
    (4.0, 560.0),
    (8.0, 798.0),
    (12.430139, 948.0),
    (20.0, 1030.0),
    (30.0, 1048.0),
];

const LINES: [f64; 16] = [
    401.0, 443.0, 499.0, 557.0, 619.0, 691.0, 773.0, 863.0, 967.0, 1069.0, 1201.0, 1327.0, 1493.0,
    1667.0, 1861.0, 1999.0,
];

const FEED: [[f64; 16]; 2] = [
    [
        1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0,
    ],
    [
        1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, -1.0, -1.0, -1.0, 1.0, 1.0,
    ],
];

const TAKE: [[f64; 16]; 2] = [
    [
        -1.0, 1.0, -1.0, -1.0, 1.0, -1.0, -1.0, -1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0,
    ],
    [
        -1.0, 1.0, 1.0, 1.0, 1.0, 1.0, -1.0, 1.0, -1.0, -1.0, -1.0, -1.0, -1.0, -1.0, -1.0, 1.0,
    ],
];

struct Point {
    at: f64,
    decay: [f64; BANDS],
    energy_db: [f64; BANDS],
}

const TIME_AT_50: [Point; 9] = [
    Point {
        at: 100.0,
        decay: [
            1.1745, 1.2899, 1.1285, 0.8225, 1.0050, 0.8874, 0.9659, 1.2848,
        ],
        energy_db: [-6.10, -4.70, -5.94, -5.50, -6.15, -8.19, -10.96, -13.40],
    },
    Point {
        at: 200.0,
        decay: [
            1.1719, 1.0584, 1.1690, 0.8681, 0.9478, 0.8218, 0.6796, 0.5926,
        ],
        energy_db: [-0.86, 0.23, -1.12, -0.68, -0.55, -1.02, -1.79, -3.16],
    },
    Point {
        at: 302.4,
        decay: [
            1.0690, 0.9527, 1.0976, 1.0266, 0.9620, 0.8474, 0.6699, 0.5318,
        ],
        energy_db: [0.82, 1.68, 0.45, 0.63, 0.93, 0.78, 0.67, -0.13],
    },
    Point {
        at: 500.0,
        decay: [
            1.0424, 1.0020, 0.9856, 1.0176, 0.9544, 0.8739, 0.7062, 0.5377,
        ],
        energy_db: [2.01, 2.61, 1.71, 1.56, 1.97, 1.95, 2.30, 1.97],
    },
    Point {
        at: 950.0,
        decay: [
            1.0846, 1.0503, 0.9753, 1.0119, 0.9806, 0.9040, 0.7485, 0.5650,
        ],
        energy_db: [2.72, 3.09, 2.66, 2.27, 2.70, 2.69, 3.33, 3.30],
    },
    Point {
        at: 1500.0,
        decay: [
            1.0030, 0.9760, 0.9987, 1.0055, 0.9753, 0.9256, 0.7738, 0.5642,
        ],
        energy_db: [3.00, 3.20, 3.03, 2.62, 2.98, 3.00, 3.71, 3.79],
    },
    Point {
        at: 1912.7,
        decay: [
            1.0066, 0.9745, 1.0172, 0.9881, 0.9713, 0.9289, 0.7730, 0.5649,
        ],
        energy_db: [3.13, 3.23, 3.16, 2.77, 3.08, 3.12, 3.85, 3.97],
    },
    Point {
        at: 2500.0,
        decay: [
            0.9650, 1.0111, 1.0105, 0.9863, 0.9715, 0.9287, 0.7772, 0.5714,
        ],
        energy_db: [3.27, 3.24, 3.26, 2.91, 3.16, 3.23, 3.96, 4.12],
    },
    Point {
        at: 4000.0,
        decay: [
            0.9964, 1.0175, 0.9974, 0.9963, 0.9922, 0.9231, 0.7795, 0.5716,
        ],
        energy_db: [3.47, 3.23, 3.37, 3.09, 3.25, 3.37, 4.12, 4.31],
    },
];

const TIME_AT_100: [Point; 5] = [
    Point {
        at: 200.0,
        decay: [
            1.0081, 0.9989, 1.0082, 1.0466, 1.1321, 1.2619, 1.4669, 1.6263,
        ],
        energy_db: [-0.01, 0.01, 0.05, 0.04, 0.24, 0.56, 1.05, 1.46],
    },
    Point {
        at: 500.0,
        decay: [
            0.9988, 0.9999, 1.0034, 1.0065, 1.0506, 1.1654, 1.4012, 1.8897,
        ],
        energy_db: [-0.00, 0.00, 0.00, -0.02, -0.03, -0.22, -0.72, -1.36],
    },
    Point {
        at: 950.0,
        decay: [
            1.0002, 1.0004, 1.0017, 1.0093, 1.0280, 1.1050, 1.3647, 1.7757,
        ],
        energy_db: [-0.00, -0.00, -0.01, -0.03, -0.10, -0.39, -1.14, -2.06],
    },
    Point {
        at: 1500.0,
        decay: [
            1.0000, 1.0005, 1.0014, 1.0066, 1.0258, 1.0993, 1.3029, 1.7873,
        ],
        energy_db: [-0.00, -0.00, -0.01, -0.03, -0.13, -0.45, -1.29, -2.30],
    },
    Point {
        at: 2500.0,
        decay: [
            1.0001, 1.0004, 1.0015, 1.0054, 1.0233, 1.0828, 1.2880, 1.7552,
        ],
        energy_db: [-0.00, -0.00, -0.01, -0.04, -0.14, -0.50, -1.39, -2.45],
    },
];

const BRIGHTNESS_AT_950: [Point; 10] = [
    Point {
        at: 6.0,
        decay: [
            0.5147, 0.4418, 0.3161, 0.1989, 0.1652, 0.1275, 0.1208, 0.1580,
        ],
        energy_db: [-2.02, -2.77, -3.88, -2.98, -3.40, -3.36, -4.21, -5.11],
    },
    Point {
        at: 10.0,
        decay: [
            0.8792, 0.6347, 0.5514, 0.4667, 0.3427, 0.2343, 0.1951, 0.2131,
        ],
        energy_db: [-0.34, -0.65, -1.48, -1.03, -0.47, 0.71, 0.62, -0.10],
    },
    Point {
        at: 13.95,
        decay: [
            0.9306, 0.8041, 0.7622, 0.6412, 0.4957, 0.3620, 0.2746, 0.2693,
        ],
        energy_db: [-0.05, -0.15, -0.44, -0.53, -0.04, 1.21, 1.67, 1.24],
    },
    Point {
        at: 20.0,
        decay: [
            0.9810, 0.9605, 0.9212, 0.8086, 0.6974, 0.5509, 0.4349, 0.3796,
        ],
        energy_db: [0.02, -0.01, -0.07, -0.12, 0.14, 1.00, 1.72, 1.63],
    },
    Point {
        at: 24.49,
        decay: [
            0.9938, 0.9869, 0.9737, 0.9051, 0.7995, 0.6642, 0.5434, 0.4762,
        ],
        energy_db: [0.01, 0.00, -0.01, -0.01, 0.15, 0.77, 1.46, 1.51],
    },
    Point {
        at: 35.0,
        decay: [
            0.9991, 0.9980, 0.9966, 0.9810, 0.9443, 0.8650, 0.7489, 0.6913,
        ],
        energy_db: [0.00, 0.00, 0.01, 0.02, 0.09, 0.36, 0.78, 0.91],
    },
    Point {
        at: 50.0,
        decay: [
            1.0000, 1.0000, 1.0000, 1.0000, 1.0000, 1.0000, 1.0000, 1.0000,
        ],
        energy_db: [0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00],
    },
    Point {
        at: 70.0,
        decay: [
            1.0002, 1.0002, 1.0011, 1.0061, 1.0193, 1.0669, 1.2043, 1.3421,
        ],
        energy_db: [-0.00, -0.00, -0.00, -0.02, -0.06, -0.24, -0.65, -1.00],
    },
    Point {
        at: 85.0,
        decay: [
            1.0002, 1.0003, 1.0015, 1.0081, 1.0249, 1.0905, 1.2992, 1.5664,
        ],
        energy_db: [-0.00, -0.00, -0.01, -0.02, -0.09, -0.33, -0.94, -1.58],
    },
    Point {
        at: 100.0,
        decay: [
            1.0002, 1.0004, 1.0017, 1.0093, 1.0280, 1.1050, 1.3647, 1.7757,
        ],
        energy_db: [-0.00, -0.00, -0.01, -0.03, -0.10, -0.39, -1.14, -2.06],
    },
];

const BRIGHTNESS_AT_2500: [Point; 7] = [
    Point {
        at: 10.0,
        decay: [
            0.9917, 0.9617, 0.9096, 0.7737, 0.5754, 0.3613, 0.2388, 0.1960,
        ],
        energy_db: [0.04, 0.02, 0.09, 0.48, 1.95, 3.77, 4.95, 4.84],
    },
    Point {
        at: 20.0,
        decay: [
            0.9994, 0.9974, 0.9913, 0.9655, 0.8824, 0.7212, 0.5309, 0.4213,
        ],
        energy_db: [0.01, 0.02, 0.07, 0.26, 0.85, 1.97, 3.04, 3.22],
    },
    Point {
        at: 35.0,
        decay: [
            0.9999, 0.9995, 0.9983, 0.9936, 0.9752, 0.9234, 0.8215, 0.7187,
        ],
        energy_db: [0.00, 0.00, 0.01, 0.06, 0.20, 0.59, 1.12, 1.32],
    },
    Point {
        at: 50.0,
        decay: [
            1.0000, 1.0000, 1.0000, 1.0000, 1.0000, 1.0000, 1.0000, 1.0000,
        ],
        energy_db: [0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00],
    },
    Point {
        at: 70.0,
        decay: [
            1.0000, 1.0002, 1.0009, 1.0034, 1.0141, 1.0487, 1.1515, 1.3209,
        ],
        energy_db: [-0.00, -0.00, -0.01, -0.03, -0.10, -0.33, -0.83, -1.24],
    },
    Point {
        at: 85.0,
        decay: [
            1.0001, 1.0003, 1.0013, 1.0046, 1.0196, 1.0690, 1.2290, 1.5465,
        ],
        energy_db: [-0.00, -0.00, -0.01, -0.03, -0.13, -0.44, -1.17, -1.92],
    },
    Point {
        at: 100.0,
        decay: [
            1.0001, 1.0004, 1.0015, 1.0054, 1.0233, 1.0828, 1.2880, 1.7552,
        ],
        energy_db: [-0.00, -0.00, -0.01, -0.04, -0.14, -0.50, -1.39, -2.45],
    },
];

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

pub fn late_gain(r: &Reverb) -> f64 {
    wet(r) * level(r.late_db)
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

    pub fn late(r: &Reverb) -> Self {
        Self {
            low_freq_hz: r.late_low_freq_hz,
            high_freq_hz: r.late_high_freq_hz,
            low_gain_db: r.late_low_gain_db,
            high_gain_db: r.late_high_gain_db,
        }
    }
}

fn shelf_freq(shown: f64, gain_db: f64, high: bool, rate: f64) -> f64 {
    let spread = 10f64.powf(gain_db.abs() / SHELF_SPREAD);
    let k = if high { spread } else { spread.recip() };
    rate / PI * (warped(shown, rate) * k).atan()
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

fn between(points: &[(f64, f64)], x: f64) -> f64 {
    let (first, last) = (points[0], points[points.len() - 1]);
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    let i = points.windows(2).position(|w| x <= w[1].0).unwrap_or(0);
    let (a, b) = (points[i], points[i + 1]);
    a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0)
}

fn time_axis(ms: f64) -> f64 {
    ms.ln()
}

fn brightness_axis(b: f64) -> f64 {
    (b / BRIGHTNESS.start()).ln() / (BRIGHTNESS.end() / BRIGHTNESS.start()).ln()
}

fn along(points: &[Point], x: f64, axis: fn(f64) -> f64) -> ([f64; BANDS], [f64; BANDS]) {
    let at = |k: usize, value: fn(&Point, usize) -> f64| {
        let pairs: Vec<(f64, f64)> = points.iter().map(|p| (axis(p.at), value(p, k))).collect();
        between(&pairs, axis(x))
    };
    (
        std::array::from_fn(|k| at(k, |p, k| p.decay[k].ln())),
        std::array::from_fn(|k| at(k, |p, k| p.energy_db[k])),
    )
}

fn bands(r: &Reverb) -> ([f64; BANDS], [f64; BANDS]) {
    let (time, bright) = (r.reverb_time_ms, r.brightness);
    let (d50, e50) = along(&TIME_AT_50, time, time_axis);
    let (d100, e100) = along(&TIME_AT_100, time, time_axis);
    let (dl, el) = along(&BRIGHTNESS_AT_950, bright, brightness_axis);
    let (dh, eh) = along(&BRIGHTNESS_AT_2500, bright, brightness_axis);
    let (tl, sl) = along(&BRIGHTNESS_AT_950, *BRIGHTNESS.end(), brightness_axis);
    let (th, sh) = along(&BRIGHTNESS_AT_2500, *BRIGHTNESS.end(), brightness_axis);
    let f =
        ((time.ln() - TIME_LOW_MS.ln()) / (TIME_HIGH_MS.ln() - TIME_LOW_MS.ln())).clamp(0.0, 1.0);
    let middle = brightness_axis(MIDDLE_BRIGHTNESS);
    let ramp = ((brightness_axis(bright) - middle) / (1.0 - middle)).clamp(0.0, 1.0);
    let mix = |a: f64, b: f64| a + f * (b - a);
    (
        std::array::from_fn(|k| {
            let ln = d50[k] + mix(dl[k], dh[k]) + ramp * (d100[k] - mix(tl[k], th[k]));
            time / 1000.0 * ln.exp()
        }),
        std::array::from_fn(|k| e50[k] + mix(el[k], eh[k]) + ramp * (e100[k] - mix(sl[k], sh[k]))),
    )
}

pub fn memory_secs(r: &Reverb, db: f64) -> f64 {
    let longest = bands(r).0.into_iter().fold(0.0, f64::max);
    let start = late_start(r, MEASURED_RATE as u32) as f64 / MEASURED_RATE;
    start + longest * db / 60.0
}

fn late_start(r: &Reverb, rate: u32) -> usize {
    let first = echoes(r, rate).iter().map(|e| e.delay).min().unwrap_or(0);
    let axes = [
        (&START_HEIGHT, r.room_height_m),
        (&START_LENGTH, r.room_length_m),
        (&START_WIDTH, r.room_width_m),
    ];
    let after = START_FIRST
        + axes
            .iter()
            .map(|(points, x)| between(&points[..], *x) - START_FIRST)
            .sum::<f64>();
    first + samples(after.max(START_LEAST), f64::from(rate)).max(0) as usize
}

#[derive(Debug, Clone)]
pub struct Line {
    pub length: usize,
    pub gain: f64,
    pub stages: Vec<Biquad>,
    pub feed: [f64; 2],
    pub take: [f64; 2],
}

#[derive(Debug, Clone)]
pub struct Tail {
    pub lines: Vec<Line>,
    pub output: Graphic,
    pub delay: usize,
}

fn held(levels: [f64; BANDS]) -> Vec<f64> {
    std::iter::once(levels[0]).chain(levels).collect()
}

pub fn tail(r: &Reverb, rate: u32) -> Tail {
    let at = f64::from(rate);
    let (decay, energy) = bands(r);
    let lengths: Vec<usize> = LINES
        .iter()
        .map(|l| samples(*l, at).max(1) as usize)
        .collect();
    let lines: Vec<Line> = lengths
        .iter()
        .enumerate()
        .map(|(i, &n)| {
            let wanted = held(decay.map(|t| -60.0 * n as f64 / (at * t)));
            let loss = graphic(&wanted, at);
            let loudest = loss.loudest(at);
            let most = wanted.iter().copied().fold(f64::MIN, f64::max);
            Line {
                length: n,
                gain: if loudest < 1.0 {
                    loss.gain
                } else {
                    loss.gain * 10f64.powf(most / 20.0) / loudest
                },
                stages: loss.stages,
                feed: [FEED[0][i] * LINE_SCALE, FEED[1][i] * LINE_SCALE],
                take: [TAKE[0][i] * LINE_SCALE, TAKE[1][i] * LINE_SCALE],
            }
        })
        .collect();
    let levels = std::array::from_fn(|k| {
        let passes: Vec<f64> = (lengths.iter())
            .map(|&n| 10f64.powf(-6.0 * n as f64 / (at * decay[k])))
            .collect();
        let mean = passes.iter().sum::<f64>() / passes.len() as f64;
        let first: f64 = (lines.iter().zip(&passes))
            .map(|(l, p)| (l.feed[0] + l.feed[1]).powi(2) * p)
            .sum();
        energy[k] + 10.0 * ((1.0 - mean) / (LINE_SCALE * LINE_SCALE * first)).log10()
    });
    Tail {
        output: graphic(&held(levels), at),
        delay: late_start(r, rate).saturating_sub(lengths[0]),
        lines,
    }
}
