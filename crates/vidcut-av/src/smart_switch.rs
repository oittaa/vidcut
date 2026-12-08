use std::f64::consts::{FRAC_1_SQRT_2, PI};
use std::path::Path;

use vidcut_core::analysis::SoundEnvelope;

use crate::decode::decode_stream;
use crate::error::{Error, Result};
use crate::export::audio::{Resampler, discard_others};
use crate::ffmpeg::{codec, frame, media};

pub const BETTER_PER_SECOND: u32 = 100;
pub const FASTER_PER_SECOND: u32 = 25;

const SPEECH_LOW_HZ: f64 = 300.0;
const SPEECH_HIGH_HZ: f64 = 3400.0;

#[derive(Clone, Copy)]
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
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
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
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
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
        let mut v = f64::from(s);
        if let Some(hp) = &mut self.hp {
            v = hp.tick(v);
        }
        if let Some(lp) = &mut self.lp {
            v = lp.tick(v);
        }
        v
    }
}

#[derive(Default, Clone, Copy)]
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

pub fn speech_band_rms(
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
            None => f64::from(s),
        };
        current.add(v);
    }
    if !samples.is_empty() {
        out.push(current.rms());
    }
    out
}

pub fn angle_activity(path: &Path, ordinal: u32, better: bool) -> Result<SoundEnvelope> {
    crate::cancel::stop()?;
    crate::init();
    let mut input = crate::decode::open_file(path)?;
    let stream = input
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Audio)
        .nth(ordinal as usize)
        .ok_or_else(|| Error::Invalid(format!("{}: no audio stream {ordinal}", path.display())))?;
    let (index, tb, start_pts) = (stream.index(), stream.time_base(), stream.start_time());
    let params = stream.parameters();
    let tick = f64::from(tb);
    discard_others(&input, index);
    let file_end = crate::decode::container_end(&input, start_pts, tick);
    let id = params.id();
    let mut decoder = crate::parts::decoder_opened(
        codec::context::Context::from_parameters(params).and_then(|mut c| {
            // SAFETY: pkt_timebase is a plain field on an initialized AVCodecContext.
            unsafe { (*c.as_mut_ptr()).pkt_timebase = tb.into() };
            c.decoder().audio()
        }),
        id,
        "audio",
    )?;
    let per_second = if better {
        BETTER_PER_SECOND
    } else {
        FASTER_PER_SECOND
    };
    let mut resampler: Option<(Resampler, u32, usize)> = None;
    let mut filters: Vec<SpeechBand> = Vec::new();
    let mut samples = Vec::new();
    let mut rms = Vec::new();
    let mut current: Vec<Bucket> = Vec::new();
    let (mut n, mut filled) = (0u64, 0usize);
    let mut start: Option<f64> = None;
    let mut next_in: Option<f64> = None;
    let handle = |f: &frame::Audio| -> Result<()> {
        let t = f.timestamp().map(|t| t as f64 * tick);
        if start.is_none() {
            start = t;
        }
        if resampler.as_ref().is_none_or(|(r, _, _)| !r.matches(f)) {
            let channels = f.channels().max(1);
            let rate = f.rate().max(1);
            resampler = Some((
                Resampler::new(f, rate, channels)?,
                rate,
                usize::from(channels),
            ));
            if better {
                filters = vec![SpeechBand::new(rate); usize::from(channels)];
            }
        }
        let (r, rate, channels) = resampler.as_mut().expect("set");
        let frame_end = t.map(|t| t + f.samples() as f64 / f64::from(*rate));
        if let (Some(t), Some(next)) = (t, std::mem::replace(&mut next_in, frame_end)) {
            let gap = crate::decode::audio_gap(next, t, file_end);
            if gap > 0.0 {
                n += (gap * f64::from(*rate)).round() as u64;
            }
        }
        samples.clear();
        r.convert(Some(f), &mut samples)?;
        for frame in samples.chunks_exact(*channels) {
            let bucket = (n * u64::from(per_second) / u64::from(*rate)) as usize;
            if current.len() < *channels {
                current.resize(*channels, Bucket::default());
            }
            while filled < bucket {
                let peak = current.iter().map(Bucket::rms).fold(0.0f32, f32::max);
                rms.push(peak);
                current.fill(Bucket::default());
                filled += 1;
            }
            for (k, &s) in frame.iter().enumerate() {
                let v = if better {
                    filters[k].tick(s)
                } else {
                    f64::from(s)
                };
                current[k].add(v);
            }
            n += 1;
        }
        Ok(())
    };
    decode_stream(
        &mut input,
        index,
        &mut decoder,
        &mut frame::Audio::empty(),
        handle,
    )?;
    if n > 0 {
        let peak = current.iter().map(Bucket::rms).fold(0.0f32, f32::max);
        rms.push(peak);
    }
    Ok(SoundEnvelope {
        per_second,
        start: start.unwrap_or(0.0),
        rms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
