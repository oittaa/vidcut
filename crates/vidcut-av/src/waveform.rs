use std::f64::consts::PI;
use std::path::Path;

use crate::decode::decode_stream;
use crate::error::{Context, Error, Result};
use crate::export::audio::{Resampler, discard_others, frame_channels};
use crate::ffmpeg::{codec, frame, media};
use vidcut_plan::render::Heard;

const LOW_HZ: f64 = 250.0;
const HIGH_HZ: f64 = 2_500.0;
const STEP: usize = 8;
const BUCKET: usize = 5;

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

#[derive(Debug, Clone, Copy, PartialEq)]
struct Bucket {
    lo: i8,
    hi: i8,
    bands: [u8; 3],
}

impl Bucket {
    const SILENT: Self = Self {
        lo: 0,
        hi: 0,
        bands: [0; 3],
    };

    fn of(lo: f32, hi: f32, bands: [f32; 3]) -> Self {
        let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
        Self {
            lo: q(lo),
            hi: q(hi),
            bands: quantize_bands(bands),
        }
    }

    fn merge(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            bands: std::array::from_fn(|i| self.bands[i].max(other.bands[i])),
        }
    }

    fn column(self) -> Column {
        Column {
            lo: f32::from(self.lo) / 127.0,
            hi: f32::from(self.hi) / 127.0,
            bands: self.bands.map(|b| f32::from(b) / 255.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Lane {
    levels: Vec<Vec<Bucket>>,
}

impl Lane {
    fn new(buckets: Vec<Bucket>) -> Self {
        let mut levels = vec![buckets];
        while let Some(last) = levels.last().filter(|l| l.len() >= STEP) {
            let wider = (last.as_chunks::<STEP>().0.iter())
                .map(|part| part.iter().copied().fold(part[0], Bucket::merge))
                .collect();
            levels.push(wider);
        }
        Self { levels }
    }

    fn buckets(&self) -> &[Bucket] {
        &self.levels[0]
    }

    fn joined(lanes: &[&Self]) -> Vec<Bucket> {
        let len = lanes.iter().map(|l| l.buckets().len()).max().unwrap_or(0);
        let at = |k: usize| {
            lanes
                .iter()
                .filter_map(move |l| l.buckets().get(k).copied())
        };
        (0..len)
            .filter_map(|k| at(k).reduce(Bucket::merge))
            .collect()
    }

    fn over(&self, mut a: usize, mut b: usize) -> Option<Bucket> {
        let mut sum: Option<Bucket> = None;
        let mut add = |part: &[Bucket]| {
            sum = (part.iter().copied()).fold(sum, |sum, b| Some(sum.map_or(b, |s| s.merge(b))));
        };
        for level in &self.levels {
            let (x, y) = (a.next_multiple_of(STEP), b / STEP * STEP);
            if x >= y {
                add(level.get(a..b)?);
                break;
            }
            add(&level[a..x]);
            add(&level[y..b]);
            (a, b) = (x / STEP, y / STEP);
        }
        sum
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Packed {
    pub len: u32,
    pub coarse: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Waveform {
    per_second: u32,
    start: f64,
    mixed: Lane,
    channels: Vec<Lane>,
    pub sources: Vec<Waveform>,
}

impl Waveform {
    pub fn channels(&self) -> usize {
        self.channels.len()
    }

    pub fn column(&self, a: f64, b: f64) -> Option<Column> {
        self.read(&self.mixed, a, b)
    }

    pub fn channel_range(&self, channel: usize, a: f64, b: f64) -> Option<(f32, f32)> {
        let c = self.channel_column(channel, a, b)?;
        Some((c.lo, c.hi))
    }

    pub fn channel_column(&self, channel: usize, a: f64, b: f64) -> Option<Column> {
        self.read(self.channels.get(channel)?, a, b)
    }

    pub fn channel_peak(&self, channel: usize, a: f64, b: f64) -> f32 {
        self.channel_range(channel, a, b)
            .map(|(lo, hi)| lo.abs().max(hi.abs()))
            .unwrap_or(0.0)
    }

    pub fn start(&self) -> f64 {
        self.start
    }

    pub fn per_second(&self) -> u32 {
        self.per_second
    }

    pub fn packed_size(&self, coarse: u32) -> usize {
        let levels = &self.mixed.levels;
        let first = (coarse as usize).min(levels.len() - 1);
        levels[first..].iter().map(Vec::len).sum::<usize>() * BUCKET
    }

    pub fn packed(&self, channels: &[u32], coarse: u32) -> Packed {
        let held = channels.iter();
        let held: Vec<&Lane> = held
            .filter_map(|&k| self.channels.get(k as usize))
            .collect();
        let joined;
        let lane = match held[..] {
            [only] => only,
            _ => {
                joined = Lane::new(Lane::joined(&held));
                &joined
            }
        };
        let coarse = coarse.min(lane.levels.len() as u32 - 1);
        let levels = &lane.levels[coarse as usize..];
        let mut bytes = Vec::with_capacity(self.packed_size(coarse));
        for b in levels.iter().flatten() {
            bytes.extend([b.lo as u8, b.hi as u8, b.bands[0], b.bands[1], b.bands[2]]);
        }
        Packed {
            len: levels[0].len() as u32,
            coarse,
            bytes,
        }
    }

    fn read(&self, lane: &Lane, a: f64, b: f64) -> Option<Column> {
        let rate = f64::from(self.per_second);
        let i = ((a - self.start) * rate).floor().max(0.0) as usize;
        let j = ((b - self.start) * rate).ceil().max(0.0) as usize;
        let j = j.min(lane.buckets().len());
        (i < j)
            .then(|| lane.over(i, j))
            .flatten()
            .map(Bucket::column)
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
        let mixed = self.mixed.buckets();
        let parts: Vec<Bucket> = (mixed.iter().copied())
            .chain((0..mixed.len()).flat_map(|k| self.channels.iter().map(move |c| c.buckets()[k])))
            .collect();
        let mut out = Vec::with_capacity(16 + parts.len() * 5);
        out.extend_from_slice(&self.per_second.to_le_bytes());
        out.extend_from_slice(&(self.channels.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.start.to_le_bytes());
        out.extend(parts.iter().flat_map(|b| [b.lo as u8, b.hi as u8]));
        out.extend(parts.iter().flat_map(|b| b.bands));
        out
    }

    fn from_own(b: &[u8]) -> Option<Self> {
        if b.len() < 16 {
            return None;
        }
        let ch = usize::from(u16::from_le_bytes(b[4..6].try_into().ok()?));
        let stride = 5 * (1 + ch);
        let body = &b[16..];
        if ch == 0 || !body.len().is_multiple_of(stride) {
            return None;
        }
        let buckets = body.len() / stride;
        let (peaks, bands) = body.split_at(buckets * (1 + ch) * 2);
        let parts: Vec<Bucket> = (peaks.as_chunks::<2>().0.iter())
            .zip(bands.as_chunks::<3>().0)
            .map(|(&[lo, hi], &bands)| Bucket {
                lo: lo as i8,
                hi: hi as i8,
                bands,
            })
            .collect();
        let (mixed, each) = parts.split_at(buckets);
        Some(Self {
            per_second: u32::from_le_bytes(b[0..4].try_into().ok()?),
            start: f64::from_le_bytes(b[8..16].try_into().ok()?),
            mixed: Lane::new(mixed.to_vec()),
            channels: (0..ch)
                .map(|c| Lane::new(each.iter().skip(c).step_by(ch).copied().collect()))
                .collect(),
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
        mixed: Lane::new(Vec::new()),
        channels: vec![Lane::new(Vec::new())],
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
    let mixed = acc.finish();
    let mut channels = ch_acc.map(|c| c.finish()).unwrap_or_default();
    channels.resize(usize::from(held.unwrap_or(1)), Vec::new());
    for c in &mut channels {
        c.resize(mixed.len(), Bucket::SILENT);
    }
    Ok(Waveform {
        per_second,
        start: start.unwrap_or(0.0),
        mixed: Lane::new(mixed),
        channels: channels.into_iter().map(Lane::new).collect(),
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
    buckets: Vec<Bucket>,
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
            buckets: Vec::new(),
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

    fn lane(buckets: &[(i8, i8, [u8; 3])]) -> Lane {
        Lane::new(
            (buckets
                .iter()
                .copied()
                .map(|(lo, hi, bands)| Bucket { lo, hi, bands }))
            .collect(),
        )
    }

    #[test]
    fn vcw4_roundtrips_peaks_bands_and_sources() {
        let child = Waveform {
            per_second: 100,
            start: 0.25,
            mixed: lane(&[(-50, 80, [10, 40, 200]), (-120, 127, [240, 80, 15])]),
            channels: vec![
                lane(&[(-50, 80, [10, 40, 200]), (-120, 127, [240, 80, 15])]),
                lane(&[(-10, 20, [5, 10, 30]), (-60, 60, [100, 90, 80])]),
            ],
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
            mixed: lane(&[(-64, 32, [255, 0, 51]), (-16, 127, [0, 204, 102])]),
            channels: vec![
                lane(&[(-64, 32, [255, 0, 51]), (-16, 127, [0, 204, 102])]),
                lane(&[(-10, 10, [10, 20, 30]), (-20, 40, [40, 50, 60])]),
            ],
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
