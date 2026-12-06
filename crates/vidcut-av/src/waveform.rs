use std::path::Path;

use crate::decode::decode_stream;
use crate::error::{Context, Error, Result};
use crate::export::audio::{Resampler, discard_others, frame_channels};
use crate::ffmpeg::{codec, frame, media};
use vidcut_core::render::{Heard, SampleSource};

#[derive(Debug, Clone, PartialEq)]
pub struct Waveform {
    pub per_second: u32,
    pub start: f64,
    pub peaks: Vec<(i8, i8)>,
    pub channels: u16,
    pub channel_peaks: Vec<(i8, i8)>,
    pub sources: Vec<Waveform>,
}

impl Waveform {
    pub fn range(&self, a: f64, b: f64) -> Option<(f32, f32)> {
        let (i, j) = self.buckets(a, b, self.peaks.len());
        if i >= j {
            return None;
        }
        let (lo, hi) = self.peaks[i..j]
            .iter()
            .fold((i8::MAX, i8::MIN), |(lo, hi), &(a, b)| {
                (lo.min(a), hi.max(b))
            });
        Some((f32::from(lo) / 127.0, f32::from(hi) / 127.0))
    }

    pub fn channel_range(&self, channel: usize, a: f64, b: f64) -> Option<(f32, f32)> {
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
        Some((f32::from(lo) / 127.0, f32::from(hi) / 127.0))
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
        let mut out = b"VCW3".to_vec();
        for w in std::iter::once(self).chain(&self.sources) {
            let own = w.own_bytes();
            out.extend_from_slice(&(own.len() as u32).to_le_bytes());
            out.extend_from_slice(&own);
        }
        out
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let mut b = b.strip_prefix(b"VCW3")?;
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
        let mut out = Vec::with_capacity(16 + (self.peaks.len() + self.channel_peaks.len()) * 2);
        out.extend_from_slice(&self.per_second.to_le_bytes());
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.start.to_le_bytes());
        for &(lo, hi) in self.peaks.iter().chain(&self.channel_peaks) {
            out.push(lo as u8);
            out.push(hi as u8);
        }
        out
    }

    fn from_own(b: &[u8]) -> Option<Self> {
        if b.len() < 16 || !(b.len() - 16).is_multiple_of(2) {
            return None;
        }
        let channels = u16::from_le_bytes(b[4..6].try_into().ok()?);
        let ch = usize::from(channels);
        let pairs: Vec<(i8, i8)> = b[16..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[lo, hi]| (lo as i8, hi as i8))
            .collect();
        if ch == 0 || !pairs.len().is_multiple_of(1 + ch) {
            return None;
        }
        let buckets = pairs.len() / (1 + ch);
        let (peaks, channel_peaks) = pairs.split_at(buckets);
        Some(Self {
            per_second: u32::from_le_bytes(b[0..4].try_into().ok()?),
            start: f64::from_le_bytes(b[8..16].try_into().ok()?),
            peaks: peaks.to_vec(),
            channels,
            channel_peaks: channel_peaks.to_vec(),
            sources: Vec::new(),
        })
    }
}

pub fn samples(source: &SampleSource, at: i64, n: usize) -> Result<Vec<Vec<f32>>> {
    crate::export::audio::source_samples(source, at, n)
}

pub fn waveform(path: &Path, ordinal: u32, per_second: u32, channels: u16) -> Result<Waveform> {
    build(path, ordinal, per_second, Some(channels.max(1)))
}

pub fn sources(path: &Path, streams: usize, per_second: u32) -> Vec<Waveform> {
    let silent = Waveform {
        per_second,
        start: 0.0,
        peaks: Vec::new(),
        channels: 1,
        channel_peaks: Vec::new(),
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
            acc.rate = f.rate();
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
            ch_acc.as_mut().expect("set").rate = f.rate();
        }
        let frame_end = t.map(|t| t + f.samples() as f64 / f64::from(f.rate().max(1)));
        if let (Some(t), Some(next)) = (t, std::mem::replace(&mut next_in, frame_end)) {
            let gap = crate::decode::audio_gap(next, t, file_end);
            if gap > 0.0 {
                let missing = (gap * f64::from(acc.rate)).round() as u64;
                acc.n += missing;
                ch_acc.as_mut().expect("set").n += missing;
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
    let peaks = acc.finish();
    let mut channel_peaks = ch_acc.map(|c| c.finish()).unwrap_or_default();
    let need = peaks.len() * usize::from(channels);
    channel_peaks.resize(need, (0, 0));
    Ok(Waveform {
        per_second,
        start: start.unwrap_or(0.0),
        peaks,
        channels,
        channel_peaks,
        sources: Vec::new(),
    })
}

struct Accumulator {
    per_second: u32,
    rate: u32,
    n: u64,
    lo: f32,
    hi: f32,
    peaks: Vec<(i8, i8)>,
}

impl Accumulator {
    fn new(per_second: u32) -> Self {
        Self {
            per_second: per_second.max(1),
            rate: 48_000,
            n: 0,
            lo: 0.0,
            hi: 0.0,
            peaks: Vec::new(),
        }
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
            self.n += 1;
        }
    }

    fn flush(&mut self) {
        let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
        self.peaks.push((q(self.lo), q(self.hi)));
        self.lo = 0.0;
        self.hi = 0.0;
    }

    fn finish(mut self) -> Vec<(i8, i8)> {
        if self.n > 0 && self.peaks.len() <= self.bucket(self.n - 1) {
            self.flush();
        }
        self.peaks
    }
}

struct ChannelAccum {
    channels: usize,
    per_second: u32,
    rate: u32,
    n: u64,
    lo: Vec<f32>,
    hi: Vec<f32>,
    peaks: Vec<(i8, i8)>,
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
            peaks: Vec::new(),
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
            }
            self.n += 1;
        }
    }

    fn flush(&mut self) {
        let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
        for c in 0..self.channels {
            self.peaks.push((q(self.lo[c]), q(self.hi[c])));
            self.lo[c] = 0.0;
            self.hi[c] = 0.0;
        }
    }

    fn finish(mut self) -> Vec<(i8, i8)> {
        if self.n > 0 && self.peaks.len() <= self.bucket(self.n - 1) * self.channels {
            self.flush();
        }
        self.peaks
    }
}
