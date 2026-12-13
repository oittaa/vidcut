use std::ops::RangeInclusive;

use crate::loudness::LOUDNESS;
use crate::model::NormalizeMode;

pub const PEAKS: RangeInclusive<f64> = -20.0..=0.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rule {
    pub target: f64,
    pub free_target: bool,
    pub limit: Option<f64>,
    pub free_limit: bool,
}

pub fn rule(mode: NormalizeMode) -> Rule {
    use NormalizeMode as M;
    let (target, free_target, limit, free_limit) = match mode {
        M::SamplePeak => (-9.0, true, None, false),
        M::TruePeak => (-2.0, true, None, false),
        M::Bs1770v1 => (-23.0, true, None, false),
        M::Bs1770v4 => (-23.0, true, Some(-2.0), true),
        M::AtscA85 | M::Op59 | M::Agcom => (-24.0, false, Some(-2.0), false),
        M::EbuR128 => (-23.0, false, Some(-1.0), true),
        M::TrB32 => (-24.0, false, Some(-1.0), false),
        M::Netflix | M::DisneySurround => (-27.0, false, Some(-2.0), false),
        M::Youtube => (-14.0, false, Some(-1.0), false),
        M::DisneyStereo => (-24.0, false, None, false),
        M::TencentVideo => (-16.0, true, Some(-2.0), true),
    };
    Rule {
        target,
        free_target,
        limit,
        free_limit,
    }
}

pub fn is_peak(mode: NormalizeMode) -> bool {
    matches!(mode, NormalizeMode::SamplePeak | NormalizeMode::TruePeak)
}

pub fn targets(mode: NormalizeMode) -> RangeInclusive<f64> {
    if is_peak(mode) { PEAKS } else { LOUDNESS }
}

pub fn unit(mode: NormalizeMode) -> &'static str {
    match mode {
        NormalizeMode::SamplePeak => "dBFS",
        NormalizeMode::TruePeak => "dBTP",
        _ => "LUFS",
    }
}
