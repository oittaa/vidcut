use std::f64::consts::PI;
use std::path::Path;

use crate::decode::decode_stream;
use crate::error::{Context, Error, Result};
use crate::export::audio::{Resampler, discard_others, frame_channels};
use crate::ffmpeg::{codec, frame, media};
use vidcut_core::render::Heard;

const LOW_HZ: f64 = 250.0;
const HIGH_HZ: f64 = 2_500.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Column {
    pub lo: f32,
    pub hi: f32,
    pub bands: [f32; 3],
}

impl Column {
    pub fn merge(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            bands: [
                self.bands[0].max(other.bands[0]),
                self.bands[1].max(other.bands[1]),
                self.bands[2].max(other.bands[2]),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Waveform {
    pub per_second: u32,
    pub start: f64,
    pub peaks: Vec<(i8, i8)>,
    pub bands: Vec<[u8; 3]>,
    pub channels: u16,
    pub channel_peaks: Vec<(i8, i8)>,
    pub channel_bands: Vec<[u8; 3]>,
    pub sources: Vec<Waveform>,
}

impl Waveform {
    pub fn range(&self, a: f64, b: f64) -> Option<(f32, f32)> {
        let c = self.column(a, b)?;
        Some((c.lo, c.hi))
    }

    pub fn column(&self, a: f64, b: f64) -> Option<Column> {
        let (i, j) = self.buckets(a, b, self.peaks.len());
        if i >= j {
            return None;
        }
        let (lo, hi) = self.peaks[i..j]
            .iter()
            .fold((i8::MAX, i8::MIN), |(lo, hi), &(a, b)| {
                (lo.min(a), hi.max(b))
            });
        let bands = self
            .bands
            .get(i..j)
            .map(|slice| {
                let peak = slice.iter().fold([0u8; 3], |acc, b| {
                    [acc[0].max(b[0]), acc[1].max(b[1]), acc[2].max(b[2])]
                });
                [
                    f32::from(peak[0]) / 255.0,
                    f32::from(peak[1]) / 255.0,
                    f32::from(peak[2]) / 255.0,
                ]
            })
            .unwrap_or([0.0; 3]);
        Some(Column {
            lo: f32::from(lo) / 127.0,
            hi: f32::from(hi) / 127.0,
            bands,
        })
    }

    pub fn channel_range(&self, channel: usize, a: f64, b: f64) -> Option<(f32, f32)> {
        let c = self.channel_column(channel, a, b)?;
        Some((c.lo, c.hi))
    }

    pub fn channel_column(&self, channel: usize, a: f64, b: f64) -> Option<Column> {
        let ch = usize::from(self.channels);
        if ch == 0 || channel >= ch {
            return None;
        }
        let buckets = self.channel_peaks.len() / ch;
        let (i, j) = self.buckets(a, b, buckets);
        if i >= j {
            return None;
        }
        let (lo, hi) = (i..j).fold((i8::MAX, i8::MIN), |(lo, hi), bucket| {
            let (a, b) = self.channel_peaks[bucket * ch + channel];
            (lo.min(a), hi.max(b))
        });
        let bands = if self.channel_bands.len() >= j * ch {
            let peak = (i..j).fold([0u8; 3], |acc, bucket| {
                let b = self.channel_bands[bucket * ch + channel];
                [acc[0].max(b[0]), acc[1].max(b[1]), acc[2].max(b[2])]
            });
            [
                f32::from(peak[0]) / 255.0,
                f32::from(peak[1]) / 255.0,
                f32::from(peak[2]) / 255.0,
            ]
        } else {
            [0.0; 3]
        };
        Some(Column {
            lo: f32::from(lo) / 127.0,
            hi: f32::from(hi) / 127.0,
            bands,
        })
    }

    pub fn channel_peak(&self, channel: usize, a: f64, b: f64) -> f32 {
        self.channel_range(channel, a, b)
            .map(|(lo, hi)| lo.abs().max(hi.abs()))
            .unwrap_or(0.0)
    }

    fn buckets(&self, a: f64, b: f64, len: usize) -> (usize, usize) {
        let rate = f64::from(self.per_second);
        let i = ((a - self.start) * rate).floor().max(0.0) as usize;
        let j = (((b - self.start) * rate).ceil().max(0.0) as usize).min(len);
        (i, j)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = b"VCW4".to_vec();
        for w in std::iter::once(self).chain(&self.sources) {
            let own = w.own_bytes();
            out.extend_from_slice(&(own.len() as u32).to_le_bytes());
            out.extend_from_slice(&own);
        }
        out
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let mut b = b.strip_prefix(b"VCW4")?;
        let mut all = Vec::new();
        while !b.is_empty() {
            let len = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
            all.push(Self::from_own(b.get(4..4 + len)?)?);
            b = &b[4 + len..];
        }
        let mut all = all.into_iter();
        let mut w = all.next()?;
        w.sources = all.collect();
        Some(w)
    }

    fn own_bytes(&self) -> Vec<u8> {
        let pairs = self.peaks.len() + self.channel_peaks.len();
        let bands = self.bands.len() + self.channel_bands.len();
        let mut out = Vec::with_capacity(16 + pairs * 2 + bands * 3);
        out.extend_from_slice(&self.per_second.to_le_bytes());
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.start.to_le_bytes());
        for &(lo, hi) in self.peaks.iter().chain(&self.channel_peaks) {
            out.push(lo as u8);
            out.push(hi as u8);
        }
        for b in self.bands.iter().chain(&self.channel_bands) {
            out.extend_from_slice(b);
        }
        out
    }

    fn from_own(b: &[u8]) -> Option<Self> {
        if b.len() < 16 {
            return None;
        }
        let channels = u16::from_le_bytes(b[4..6].try_into().ok()?);
        let ch = usize::from(channels);
        let stride = 5 * (1 + ch);
        let body = &b[16..];
        if ch == 0 || !body.len().is_multiple_of(stride) {
            return None;
        }
        let buckets = body.len() / stride;
        let peak_bytes = buckets * (1 + ch) * 2;
        let (peak_raw, band_raw) = body.split_at(peak_bytes);
        let pairs: Vec<(i8, i8)> = peak_raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[lo, hi]| (lo as i8, hi as i8))
            .collect();
        let band_all: Vec<[u8; 3]> = band_raw.as_chunks::<3>().0.to_vec();
        let (peaks, channel_peaks) = pairs.split_at(buckets);
        let (bands, channel_bands) = band_all.split_at(buckets);
        Some(Self {
            per_second: u32::from_le_bytes(b[0..4].try_into().ok()?),
            start: f64::from_le_bytes(b[8..16].try_into().ok()?),
            peaks: peaks.to_vec(),
            bands: bands.to_vec(),
            channels,
            channel_peaks: channel_peaks.to_vec(),
            channel_bands: channel_bands.to_vec(),
            sources: Vec::new(),
        })
    }
}

pub fn waveform(path: &Path, ordinal: u32, per_second: u32, channels: u16) -> Result<Waveform> {
    build(path, ordinal, per_second, Some(channels.max(1)))
}

pub fn sources(path: &Path, streams: usize, per_second: u32) -> Vec<Waveform> {
    let silent = Waveform {
        per_second,
        start: 0.0,
        peaks: Vec::new(),
        bands: Vec::new(),
        channels: 1,
        channel_peaks: Vec::new(),
        channel_bands: Vec::new(),
        sources: Vec::new(),
    };
    (0..streams as u32)
        .map(|k| build(path, k, per_second, None).unwrap_or_else(|_| silent.clone()))
        .collect()
}

fn build(path: &Path, ordinal: u32, per_second: u32, want: Option<u16>) -> Result<Waveform> {
    let mut held: Option<u16> = want;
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
                None => Resampler::heard(f, f.rate(), n, &Heard::every(n))?,
            });
            if ch_acc.is_none() {
                ch_acc = Some(ChannelAccum::new(per_second, usize::from(n)));
            }
            ch_acc.as_mut().expect("set").set_rate(f.rate());
        }
        let frame_end = t.map(|t| t + f.samples() as f64 / f64::from(f.rate().max(1)));
        if let (Some(t), Some(next)) = (t, std::mem::replace(&mut next_in, frame_end)) {
            let gap = crate::decode::audio_gap(next, t, file_end);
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
    let channels = held.unwrap_or(1);
    let (peaks, bands) = acc.finish();
    let (mut channel_peaks, mut channel_bands) = ch_acc.map(|c| c.finish()).unwrap_or_default();
    let need = peaks.len() * usize::from(channels);
    channel_peaks.resize(need, (0, 0));
    channel_bands.resize(need, [0; 3]);
    Ok(Waveform {
        per_second,
        start: start.unwrap_or(0.0),
        peaks,
        bands,
        channels,
        channel_peaks,
        channel_bands,
        sources: Vec::new(),
    })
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

#[derive(Clone, Copy)]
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
            rate: 0,
            g_lo: 0.0,
            g_hi: 0.0,
            lo: [OnePole::default(); 3],
            hi: [OnePole::default(); 3],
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

fn quantize_bands(b: [f32; 3]) -> [u8; 3] {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [q(b[0]), q(b[1]), q(b[2])]
}

struct Accumulator {
    per_second: u32,
    rate: u32,
    n: u64,
    lo: f32,
    hi: f32,
    band: [f32; 3],
    filter: Crossover,
    peaks: Vec<(i8, i8)>,
    bands: Vec<[u8; 3]>,
}

impl Accumulator {
    fn new(per_second: u32) -> Self {
        Self {
            per_second: per_second.max(1),
            rate: 48_000,
            n: 0,
            lo: 0.0,
            hi: 0.0,
            band: [0.0; 3],
            filter: Crossover::new(48_000),
            peaks: Vec::new(),
            bands: Vec::new(),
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
            while self.peaks.len() < b {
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
        let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
        self.peaks.push((q(self.lo), q(self.hi)));
        self.bands.push(quantize_bands(self.band));
        self.lo = 0.0;
        self.hi = 0.0;
        self.band = [0.0; 3];
    }

    fn finish(mut self) -> (Vec<(i8, i8)>, Vec<[u8; 3]>) {
        if self.n > 0 && self.peaks.len() <= self.bucket(self.n - 1) {
            self.flush();
        }
        (self.peaks, self.bands)
    }
}

struct ChannelAccum {
    channels: usize,
    per_second: u32,
    rate: u32,
    n: u64,
    lo: Vec<f32>,
    hi: Vec<f32>,
    band: Vec<[f32; 3]>,
    filters: Vec<Crossover>,
    peaks: Vec<(i8, i8)>,
    bands: Vec<[u8; 3]>,
}

impl ChannelAccum {
    fn new(per_second: u32, channels: usize) -> Self {
        let channels = channels.max(1);
        Self {
            channels,
            per_second: per_second.max(1),
            rate: 48_000,
            n: 0,
            lo: vec![0.0; channels],
            hi: vec![0.0; channels],
            band: vec![[0.0; 3]; channels],
            filters: vec![Crossover::new(48_000); channels],
            peaks: Vec::new(),
            bands: Vec::new(),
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
        let ch = self.channels;
        for frame in samples.chunks_exact(ch) {
            let b = self.bucket(self.n);
            while self.peaks.len() < b * ch {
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
        let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
        for c in 0..self.channels {
            self.peaks.push((q(self.lo[c]), q(self.hi[c])));
            self.bands.push(quantize_bands(self.band[c]));
            self.lo[c] = 0.0;
            self.hi[c] = 0.0;
            self.band[c] = [0.0; 3];
        }
    }

    fn finish(mut self) -> (Vec<(i8, i8)>, Vec<[u8; 3]>) {
        if self.n > 0 && self.peaks.len() <= self.bucket(self.n - 1) * self.channels {
            self.flush();
        }
        (self.peaks, self.bands)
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

    #[test]
    fn vcw4_roundtrips_peaks_bands_and_sources() {
        let child = Waveform {
            per_second: 100,
            start: 0.25,
            peaks: vec![(-50, 80), (-120, 127)],
            bands: vec![[10, 40, 200], [240, 80, 15]],
            channels: 2,
            channel_peaks: vec![(-50, 80), (-10, 20), (-120, 127), (-60, 60)],
            channel_bands: vec![[10, 40, 200], [5, 10, 30], [240, 80, 15], [100, 90, 80]],
            sources: Vec::new(),
        };
        let parent = Waveform {
            sources: vec![child.clone()],
            ..child
        };
        let bytes = parent.to_bytes();
        assert!(bytes.starts_with(b"VCW4"));
        assert_eq!(Waveform::from_bytes(&bytes), Some(parent));
        let mut stale = bytes;
        stale[3] = b'3';
        assert_eq!(Waveform::from_bytes(&stale), None);
    }

    #[test]
    fn column_and_channel_column_merge_peaks_and_bands() {
        let w = Waveform {
            per_second: 10,
            start: 0.0,
            peaks: vec![(-64, 32), (-16, 127)],
            bands: vec![[255, 0, 51], [0, 204, 102]],
            channels: 2,
            channel_peaks: vec![(-64, 32), (-10, 10), (-16, 127), (-20, 40)],
            channel_bands: vec![[255, 0, 51], [10, 20, 30], [0, 204, 102], [40, 50, 60]],
            sources: Vec::new(),
        };
        let mono = w.column(0.0, 0.2).unwrap();
        assert_eq!(mono.lo, -64.0 / 127.0);
        assert_eq!(mono.hi, 1.0);
        assert_eq!(mono.bands, [1.0, 204.0 / 255.0, 102.0 / 255.0]);

        let merged = w
            .channel_column(0, 0.0, 0.1)
            .unwrap()
            .merge(w.channel_column(1, 0.0, 0.1).unwrap());
        assert_eq!(merged.lo, -64.0 / 127.0);
        assert_eq!(merged.hi, 32.0 / 127.0);
        assert_eq!(merged.bands, [1.0, 20.0 / 255.0, 51.0 / 255.0]);
    }
}
