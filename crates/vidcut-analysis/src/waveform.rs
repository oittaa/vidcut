use std::f64::consts::PI;
use std::path::Path;

use vidcut_media::decode::decode_stream;
use vidcut_media::error::{Context, Error, Result};
use vidcut_media::ffmpeg::{codec, frame, media};
use vidcut_media::sound::{ChannelMap, Resampler, discard_others, frame_channels};
use vidcut_project::waveform::{Bucket, Waveform};

const LOW_HZ: f64 = 250.0;
const HIGH_HZ: f64 = 2_500.0;

pub fn waveform(path: &Path, ordinal: u32, per_second: u32, channels: u16) -> Result<Waveform> {
    build(path, ordinal, per_second, Some(channels.max(1)))
}

pub fn sources(path: &Path, streams: usize, per_second: u32) -> Vec<Waveform> {
    let silent = Waveform::new(per_second, 0.0, Vec::new(), vec![Vec::new()]);
    (0..streams as u32)
        .map(|k| build(path, k, per_second, None).unwrap_or_else(|_| silent.clone()))
        .collect()
}

pub(crate) type OpenedAudio = (
    vidcut_media::ffmpeg::format::context::Input,
    usize,
    vidcut_media::ffmpeg::Rational,
    f64,
    codec::Parameters,
    Option<f64>,
);

pub(crate) fn open_audio_stream(path: &Path, ordinal: u32) -> Result<OpenedAudio> {
    vidcut_media::init();
    let input = vidcut_media::decode::open_file(path)?;
    let stream = input
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Audio)
        .nth(ordinal as usize)
        .ok_or_else(|| Error::Invalid(format!("{}: no audio stream {ordinal}", path.display())))?;
    let (index, tb, start_pts) = (stream.index(), stream.time_base(), stream.start_time());
    let params = stream.parameters();
    let tick = f64::from(tb);
    discard_others(&input, index);
    let file_end = vidcut_media::decode::container_end(&input, start_pts, tick);
    Ok((input, index, tb, tick, params, file_end))
}

fn build(path: &Path, ordinal: u32, per_second: u32, want: Option<u16>) -> Result<Waveform> {
    let mut held: Option<u16> = want;
    let (mut input, index, tb, tick, params, file_end) = open_audio_stream(path, ordinal)?;
    let mut decoder = codec::context::Context::from_parameters(params)
        .and_then(|mut c| {
            unsafe { (*c.as_mut_ptr()).pkt_timebase = tb.into() };
            c.decoder().audio()
        })
        .ctx(|| "opening audio decoder".into())?;
    let mut resampler: Option<Resampler> = None;
    let mut ch_resampler: Option<Resampler> = None;
    let mut mono = Vec::new();
    let mut multi = Vec::new();
    let mut acc = Accumulator::new(per_second);
    let mut ch_acc: Option<ChannelAccum> = None;
    let mut start: Option<f64> = None;
    let mut next_in: Option<f64> = None;
    let handle = |f: &frame::Audio| -> Result<()> {
        let t = f.timestamp().map(|t| t as f64 * tick);
        if start.is_none() {
            start = t;
        }
        if resampler.as_ref().is_none_or(|r| !r.matches(f)) {
            resampler = Some(Resampler::new(f, f.rate(), 1)?);
            acc.set_rate(f.rate());
        }
        if ch_resampler.as_ref().is_none_or(|r| !r.matches(f)) {
            let n = *held.get_or_insert_with(|| frame_channels(f));
            ch_resampler = Some(match want {
                Some(_) => Resampler::new(f, f.rate(), n)?,
                None => {
                    let channels: Vec<u32> = (0..u32::from(n)).collect();
                    let most = u16::from(vidcut_project::model::ADAPTIVE_MOST);
                    let map = ChannelMap {
                        channels: &channels,
                        format: vidcut_project::model::TrackFormat::Adaptive(n.clamp(1, most) as u8),
                        slots: &[],
                    };
                    Resampler::heard(f, f.rate(), n, map)?
                }
            });
            if ch_acc.is_none() {
                ch_acc = Some(ChannelAccum::new(per_second, usize::from(n)));
            }
            ch_acc.as_mut().expect("set").set_rate(f.rate());
        }
        let frame_end = t.map(|t| t + f.samples() as f64 / f64::from(f.rate().max(1)));
        if let (Some(t), Some(next)) = (t, std::mem::replace(&mut next_in, frame_end)) {
            let gap = vidcut_media::decode::audio_gap(next, t, file_end);
            if gap > 0.0 {
                let missing = (gap * f64::from(acc.rate)).round() as u64;
                acc.skip(missing);
                ch_acc.as_mut().expect("set").skip(missing);
            }
        }
        mono.clear();
        resampler
            .as_mut()
            .expect("set")
            .convert(Some(f), &mut mono)?;
        acc.push(&mono);
        multi.clear();
        ch_resampler
            .as_mut()
            .expect("set")
            .convert(Some(f), &mut multi)?;
        ch_acc.as_mut().expect("set").push(&multi);
        Ok(())
    };
    decode_stream(
        &mut input,
        index,
        &mut decoder,
        &mut frame::Audio::empty(),
        handle,
    )?;
    let mixed = acc.finish();
    let mut channels = ch_acc.map(|c| c.finish()).unwrap_or_default();
    channels.resize(usize::from(held.unwrap_or(1)), Vec::new());
    for c in &mut channels {
        c.resize(mixed.len(), Bucket::SILENT);
    }
    Ok(Waveform::new(
        per_second,
        start.unwrap_or(0.0),
        mixed,
        channels,
    ))
}

#[derive(Clone, Copy, Default)]
struct OnePole {
    s: f64,
}

impl OnePole {
    fn step(&mut self, x: f64, g: f64) -> (f64, f64) {
        let v = (x - self.s) * g / (1.0 + g);
        let lp = v + self.s;
        self.s = lp + v;
        (lp, x - lp)
    }
}

#[derive(Clone, Copy, Default)]
struct Crossover {
    rate: u32,
    g_lo: f64,
    g_hi: f64,
    lo: [OnePole; 3],
    hi: [OnePole; 3],
}

impl Crossover {
    fn new(rate: u32) -> Self {
        let mut c = Self {
            lo: [OnePole::default(); 3],
            hi: [OnePole::default(); 3],
            ..Self::default()
        };
        c.set_rate(rate);
        c
    }

    fn set_rate(&mut self, rate: u32) {
        let rate = rate.max(1);
        if self.rate == rate {
            return;
        }
        self.rate = rate;
        let sr = f64::from(rate);
        self.g_lo = (PI * (LOW_HZ / sr).min(0.45)).tan();
        self.g_hi = (PI * (HIGH_HZ / sr).min(0.45)).tan();
        self.reset();
    }

    fn reset(&mut self) {
        self.lo = [OnePole::default(); 3];
        self.hi = [OnePole::default(); 3];
    }

    fn split(&mut self, x: f32) -> [f32; 3] {
        let x = if x.is_finite() { f64::from(x) } else { 0.0 };
        let (l1, h1) = self.lo[0].step(x, self.g_lo);
        let (low, _) = self.lo[1].step(l1, self.g_lo);
        let (_, above) = self.lo[2].step(h1, self.g_lo);
        let (m1, hi1) = self.hi[0].step(above, self.g_hi);
        let (mid, _) = self.hi[1].step(m1, self.g_hi);
        let (_, high) = self.hi[2].step(hi1, self.g_hi);
        [low.abs() as f32, mid.abs() as f32, high.abs() as f32]
    }
}

#[derive(Default)]
struct Accumulator {
    per_second: u32,
    rate: u32,
    n: u64,
    lo: f32,
    hi: f32,
    band: [f32; 3],
    filter: Crossover,
    buckets: Vec<Bucket>,
}

impl Accumulator {
    fn new(per_second: u32) -> Self {
        Self {
            per_second: per_second.max(1),
            rate: 48_000,
            band: [0.0; 3],
            filter: Crossover::new(48_000),
            ..Self::default()
        }
    }

    fn set_rate(&mut self, rate: u32) {
        self.rate = rate.max(1);
        self.filter.set_rate(self.rate);
    }

    fn skip(&mut self, missing: u64) {
        self.n += missing;
        self.filter.reset();
    }

    fn bucket(&self, n: u64) -> usize {
        (n * u64::from(self.per_second) / u64::from(self.rate.max(1))) as usize
    }

    fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            let b = self.bucket(self.n);
            while self.buckets.len() < b {
                self.flush();
            }
            self.lo = self.lo.min(s);
            self.hi = self.hi.max(s);
            let split = self.filter.split(s);
            for (dst, v) in self.band.iter_mut().zip(split) {
                *dst = dst.max(v);
            }
            self.n += 1;
        }
    }

    fn flush(&mut self) {
        self.buckets.push(Bucket::of(self.lo, self.hi, self.band));
        self.lo = 0.0;
        self.hi = 0.0;
        self.band = [0.0; 3];
    }

    fn finish(mut self) -> Vec<Bucket> {
        if self.n > 0 && self.buckets.len() <= self.bucket(self.n - 1) {
            self.flush();
        }
        self.buckets
    }
}

struct ChannelAccum {
    per_second: u32,
    rate: u32,
    n: u64,
    lo: Vec<f32>,
    hi: Vec<f32>,
    band: Vec<[f32; 3]>,
    filters: Vec<Crossover>,
    buckets: Vec<Vec<Bucket>>,
}

impl ChannelAccum {
    fn new(per_second: u32, channels: usize) -> Self {
        let channels = channels.max(1);
        Self {
            per_second: per_second.max(1),
            rate: 48_000,
            n: 0,
            lo: vec![0.0; channels],
            hi: vec![0.0; channels],
            band: vec![[0.0; 3]; channels],
            filters: vec![Crossover::new(48_000); channels],
            buckets: vec![Vec::new(); channels],
        }
    }

    fn set_rate(&mut self, rate: u32) {
        self.rate = rate.max(1);
        for f in &mut self.filters {
            f.set_rate(self.rate);
        }
    }

    fn skip(&mut self, missing: u64) {
        self.n += missing;
        for f in &mut self.filters {
            f.reset();
        }
    }

    fn bucket(&self, n: u64) -> usize {
        (n * u64::from(self.per_second) / u64::from(self.rate.max(1))) as usize
    }

    fn push(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(self.buckets.len()) {
            let b = self.bucket(self.n);
            while self.buckets[0].len() < b {
                self.flush();
            }
            for (c, &s) in frame.iter().enumerate() {
                self.lo[c] = self.lo[c].min(s);
                self.hi[c] = self.hi[c].max(s);
                let split = self.filters[c].split(s);
                for (dst, v) in self.band[c].iter_mut().zip(split) {
                    *dst = dst.max(v);
                }
            }
            self.n += 1;
        }
    }

    fn flush(&mut self) {
        for (c, buckets) in self.buckets.iter_mut().enumerate() {
            buckets.push(Bucket::of(self.lo[c], self.hi[c], self.band[c]));
            self.lo[c] = 0.0;
            self.hi[c] = 0.0;
            self.band[c] = [0.0; 3];
        }
    }

    fn finish(mut self) -> Vec<Vec<Bucket>> {
        if self.n > 0 && self.buckets[0].len() <= self.bucket(self.n - 1) {
            self.flush();
        }
        self.buckets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_bands(freq_hz: f64) -> [f32; 3] {
        let sr = 48_000u32;
        let mut filter = Crossover::new(sr);
        let mut peak = [0.0f32; 3];
        for n in 0..9_600u32 {
            let x = (2.0 * PI * freq_hz * f64::from(n) / f64::from(sr)).sin() as f32;
            let b = filter.split(x);
            if n >= 4_800 {
                for (dst, v) in peak.iter_mut().zip(b) {
                    *dst = dst.max(v);
                }
            }
        }
        peak
    }

    #[test]
    fn crossover_separates_bass_mid_and_treble_sines() {
        let bass = sine_bands(80.0);
        assert!(
            bass[0] > 0.85 && bass[1] < 0.12 && bass[2] < 0.01,
            "{bass:?}"
        );

        let mid = sine_bands(1_000.0);
        assert!(mid[1] > 0.75 && mid[0] < 0.08 && mid[2] < 0.16, "{mid:?}");

        let high = sine_bands(8_000.0);
        assert!(
            high[2] > 0.85 && high[1] < 0.12 && high[0] < 0.01,
            "{high:?}"
        );
    }

    #[test]
    fn crossover_ignores_non_finite_samples_without_latching_nan() {
        let mut filter = Crossover::new(48_000);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let out = filter.split(bad);
            assert!(out.iter().all(|v| v.is_finite()), "{out:?}");
        }
        let mut bass = 0.0f32;
        for n in 0..4_800u32 {
            let x = (2.0 * PI * 80.0 * f64::from(n) / 48_000.0).sin() as f32;
            let b = filter.split(x);
            assert!(b.iter().all(|v| v.is_finite()), "{b:?}");
            bass = bass.max(b[0]);
        }
        assert!(bass > 0.85, "bass={bass}");
    }
}
