use crate::model::Insert;
use crate::time::Rational;

pub const FORGOTTEN_DB: f64 = 120.0;

pub const PLUGIN_MEMORY_SECS: f64 = 1.0;

pub fn plugin_lead_frames(fps: Rational) -> i64 {
    (fps.num() - 1) / fps.den()
}

pub fn memory_secs(i: &Insert) -> f64 {
    match i {
        Insert::NoiseReduction(n) if n.heard() => {
            crate::noise_reduction::memory_secs(n, FORGOTTEN_DB)
        }
        Insert::Reverb(r) if r.heard() => crate::reverb::memory_secs(r, FORGOTTEN_DB),
        Insert::Plugin(p) if p.heard() => PLUGIN_MEMORY_SECS,
        _ => 0.0,
    }
}

pub fn lead_frames(i: &Insert, fps: Rational) -> i64 {
    match i {
        Insert::Plugin(p) if p.heard() => plugin_lead_frames(fps),
        Insert::Plugin(_) => 0,
        _ => (memory_secs(i) * fps.as_f64()).ceil() as i64,
    }
}
