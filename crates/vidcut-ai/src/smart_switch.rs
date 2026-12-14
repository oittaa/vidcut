use std::f64::consts::{FRAC_1_SQRT_2, PI};
use std::path::Path;

use vidcut_project::analysis::SoundEnvelope;

use vidcut_media::analysis::{Level, levels_with};
use vidcut_media::error::Result;

const BETTER_PER_SECOND: u32 = 100;
const FASTER_PER_SECOND: u32 = 25;

const SPEECH_LOW_HZ: f64 = 300.0;
const SPEECH_HIGH_HZ: f64 = 3400.0;

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Biquad {
    fn highpass(rate: f64, cutoff: f64) -> Self {
        let w = 2.0 * PI * cutoff / rate;
        let (sin_w, cos_w) = w.sin_cos();
        let alpha = sin_w / (2.0 * FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + cos_w) * 0.5) / a0,
            b1: -(1.0 + cos_w) / a0,
            b2: ((1.0 + cos_w) * 0.5) / a0,
            a1: (-2.0 * cos_w) / a0,
            a2: (1.0 - alpha) / a0,
            ..Self::default()
        }
    }

    fn lowpass(rate: f64, cutoff: f64) -> Self {
        let w = 2.0 * PI * cutoff / rate;
        let (sin_w, cos_w) = w.sin_cos();
        let alpha = sin_w / (2.0 * FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - cos_w) * 0.5) / a0,
            b1: (1.0 - cos_w) / a0,
            b2: ((1.0 - cos_w) * 0.5) / a0,
            a1: (-2.0 * cos_w) / a0,
            a2: (1.0 - alpha) / a0,
            ..Self::default()
        }
    }

    fn tick(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

#[derive(Clone, Copy)]
struct SpeechBand {
    hp: Option<Biquad>,
    lp: Option<Biquad>,
}

impl SpeechBand {
    fn new(rate: u32) -> Self {
        let r = f64::from(rate.max(1));
        let hp = (SPEECH_LOW_HZ < r * 0.4).then(|| Biquad::highpass(r, SPEECH_LOW_HZ));
        let lp = (SPEECH_HIGH_HZ < r * 0.45).then(|| Biquad::lowpass(r, SPEECH_HIGH_HZ));
        Self { hp, lp }
    }

    fn tick(&mut self, s: f32) -> f64 {
        let mut v = if s.is_finite() { f64::from(s) } else { 0.0 };
        if let Some(hp) = &mut self.hp {
            v = hp.tick(v);
        }
        if let Some(lp) = &mut self.lp {
            v = lp.tick(v);
        }
        v
    }
}

pub fn angle_activity(path: &Path, ordinal: u32, better: bool) -> Result<SoundEnvelope> {
    let per_second = if better {
        BETTER_PER_SECOND
    } else {
        FASTER_PER_SECOND
    };
    let mut last_rate = 0u32;
    let mut filters: Vec<SpeechBand> = Vec::new();
    let (per_second, start, series) = levels_with(
        path,
        ordinal,
        per_second,
        Level::Rms,
        true,
        |ch, rate, s| {
            if !better {
                return if s.is_finite() { s } else { 0.0 };
            }
            if rate != last_rate {
                last_rate = rate;
                filters.clear();
            }
            if filters.len() <= ch {
                filters.resize(ch + 1, SpeechBand::new(rate));
            }
            filters[ch].tick(s) as f32
        },
    )?;
    let len = series.iter().map(Vec::len).max().unwrap_or(0);
    let rms = (0..len)
        .map(|i| {
            series
                .iter()
                .filter_map(|c| c.get(i).copied())
                .fold(0.0f32, f32::max)
        })
        .collect();
    Ok(SoundEnvelope {
        per_second,
        start,
        rms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Default)]
    struct Bucket {
        squares: f64,
        count: u32,
    }

    impl Bucket {
        fn add(&mut self, v: f64) {
            self.squares += v * v;
            self.count += 1;
        }

        fn rms(&self) -> f32 {
            if self.count == 0 {
                0.0
            } else {
                (self.squares / f64::from(self.count)).sqrt() as f32
            }
        }
    }

    fn speech_band_rms(
        samples: &[f32],
        sample_rate: u32,
        per_second: u32,
        speech_filter: bool,
    ) -> Vec<f32> {
        let rate = sample_rate.max(1);
        let per_second = per_second.max(1);
        let mut filter = speech_filter.then(|| SpeechBand::new(rate));
        let mut out = Vec::new();
        let mut current = Bucket::default();
        let mut filled = 0usize;
        for (n, &s) in samples.iter().enumerate() {
            let bucket = (n as u64 * u64::from(per_second) / u64::from(rate)) as usize;
            while filled < bucket {
                out.push(current.rms());
                current = Bucket::default();
                filled += 1;
            }
            let v = match &mut filter {
                Some(f) => f.tick(s),
                None if s.is_finite() => f64::from(s),
                None => 0.0,
            };
            current.add(v);
        }
        if !samples.is_empty() {
            out.push(current.rms());
        }
        out
    }

    fn sine(freq: f64, rate: u32, secs: f64) -> Vec<f32> {
        let len = (f64::from(rate) * secs) as usize;
        (0..len)
            .map(|i| (2.0 * PI * freq * i as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    #[test]
    fn speech_filter_passes_voice_band_and_attenuates_low_hum() {
        let voice = speech_band_rms(&sine(1000.0, 48_000, 0.2), 48_000, 100, true);
        let hum = speech_band_rms(&sine(50.0, 48_000, 0.2), 48_000, 100, true);
        assert!(voice[10] > 0.6);
        assert!(hum[10] < 0.05);
    }

    #[test]
    fn unfiltered_rms_keeps_full_band_energy() {
        let hum = speech_band_rms(&sine(50.0, 48_000, 0.2), 48_000, 100, false);
        assert!(hum[2] > 0.65);
    }

    #[test]
    fn speech_filter_ignores_non_finite_samples() {
        let mut samples = sine(1000.0, 48_000, 0.2);
        samples[500] = f32::NAN;
        samples[501] = f32::INFINITY;
        let rms = speech_band_rms(&samples, 48_000, 100, true);
        assert!(rms.iter().all(|v| v.is_finite()));
        assert!(rms[15] > 0.6);
    }
}
