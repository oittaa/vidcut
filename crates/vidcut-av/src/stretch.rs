use std::f64::consts::{PI, TAU};
use std::sync::{Arc, LazyLock};

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use vidcut_project::model::ElasticWave;
use vidcut_project::preferences::ShuttleAudio;

pub(crate) struct Block {
    pub samples: Vec<f32>,
    pub at: f64,
    pub rate: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Wsola,
    Spectral,
    Varispeed,
}

const CROSSINGS: usize = 32;

const STEPS: usize = 512;

static SINC: LazyLock<Vec<f32>> = LazyLock::new(|| {
    (0..=CROSSINGS * STEPS + 1)
        .map(|i| {
            let x = PI * i as f64 / STEPS as f64;
            let edge = (x / CROSSINGS as f64).min(PI);
            let window = 0.42 + 0.5 * edge.cos() + 0.08 * (2.0 * edge).cos();
            let sinc = if i == 0 { 1.0 } else { x.sin() / x };
            (sinc * window) as f32
        })
        .collect()
});

fn half_width(speed: f64) -> f64 {
    CROSSINGS as f64 * speed.max(1.0)
}

fn weights(fraction: f64, speed: f64, out: &mut Vec<f32>) -> i64 {
    let (half, level) = (half_width(speed), 1.0 / speed.max(1.0));
    let scale = STEPS as f64 * level;
    let (from, to) = (
        (fraction - half).ceil() as i64,
        (fraction + half).floor() as i64,
    );
    out.clear();
    out.extend((from..=to).map(|n| {
        let at = (n as f64 - fraction).abs() * scale;
        let i = at as usize;
        let (a, b) = (SINC[i], SINC[i + 1]);
        (a + (at - i as f64) as f32 * (b - a)) * level as f32
    }));
    from
}

struct Vocoder {
    fft_size: usize,
    hann: Vec<f32>,
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
    prev_phase: Vec<Vec<f64>>,
    sum_phase: Vec<Vec<f64>>,
    prev_start: Option<i64>,
    buf: Vec<Complex32>,
    acc: Vec<f32>,
    has_tail: bool,
}

impl Vocoder {
    fn new(rate: u32, channels: usize) -> Self {
        let fft_size = if rate >= 32_000 { 2048 } else { 1024 };
        let mut planner = FftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(fft_size);
        let inv = planner.plan_fft_inverse(fft_size);
        let hann = (0..fft_size)
            .map(|j| {
                let x = TAU * j as f64 / fft_size as f64;
                (0.5 - 0.5 * x.cos()) as f32
            })
            .collect();
        let bins = fft_size / 2 + 1;
        Self {
            fft_size,
            hann,
            fwd,
            inv,
            prev_phase: vec![vec![0.0; bins]; channels],
            sum_phase: vec![vec![0.0; bins]; channels],
            prev_start: None,
            buf: vec![Complex32::new(0.0, 0.0); fft_size],
            acc: vec![0.0; fft_size * channels],
            has_tail: false,
        }
    }
}

pub(crate) struct Stretch {
    map: Vec<(f64, f64, f64)>,
    channels: usize,
    window: usize,
    hop: usize,
    search: usize,
    hann: Vec<f32>,
    input: Vec<f32>,
    mono: Vec<f32>,
    base: i64,
    k: i64,
    prev: Option<i64>,
    tail: Vec<f32>,
    mode: Mode,
    vocoder: Option<Vocoder>,
}

impl Stretch {
    pub(crate) fn for_shuttle_from(
        start_at: f64,
        speed: f64,
        shuttle: ShuttleAudio,
        rate: u32,
        channels: usize,
    ) -> Self {
        let map = vec![(0.0, start_at, speed)];
        match shuttle {
            ShuttleAudio::Speech => Self::build(map, 96, Mode::Wsola, rate, channels),
            ShuttleAudio::Spectral => Self::build(map, 96, Mode::Spectral, rate, channels),
            ShuttleAudio::Varispeed => Self::build(map, 96, Mode::Varispeed, rate, channels),
        }
    }

    pub(crate) fn mapped(
        map: Vec<(f64, f64, f64)>,
        wave: ElasticWave,
        rate: u32,
        channels: u16,
    ) -> Self {
        let per_second = match wave {
            ElasticWave::GeneralPurpose => 48,
            ElasticWave::Off | ElasticWave::Voice | ElasticWave::Varispeed => 96,
        };
        let mode = match wave {
            ElasticWave::Varispeed => Mode::Varispeed,
            ElasticWave::Off | ElasticWave::Voice | ElasticWave::GeneralPurpose => Mode::Wsola,
        };
        Self::build(map, per_second, mode, rate, usize::from(channels))
    }

    fn build(
        map: Vec<(f64, f64, f64)>,
        per_second: usize,
        mode: Mode,
        rate: u32,
        channels: usize,
    ) -> Self {
        let channels = channels.max(1);
        let vocoder = (mode == Mode::Spectral).then(|| Vocoder::new(rate, channels));
        let (hop, window) = match &vocoder {
            Some(v) => (v.fft_size / 4, v.fft_size),
            None => {
                let hop = (rate as usize / per_second).max(8);
                (hop, 2 * hop)
            }
        };
        let hann = (0..window)
            .map(|j| {
                let x = TAU * j as f64 / window as f64;
                (0.5 - 0.5 * x.cos()) as f32
            })
            .collect();
        let base = map.first().map_or(0, |m| m.1.round() as i64);
        Self {
            map,
            channels,
            window,
            hop,
            search: hop / 2,
            hann,
            input: Vec::new(),
            mono: Vec::new(),
            base,
            k: 0,
            prev: None,
            tail: Vec::new(),
            mode,
            vocoder,
        }
    }

    pub(crate) fn set_speed(&mut self, speed: f64) {
        let out = (self.k * self.hop as i64) as f64;
        let at = self.source(out);
        if let Some(last) = self.map.last_mut()
            && (last.0 - out).abs() < 1e-6
        {
            *last = (out, at, speed);
        } else {
            self.map.push((out, at, speed));
        }
        if let Some(idx) = self.map.iter().rposition(|m| m.0 <= out)
            && idx > 0
        {
            self.map.drain(..idx);
        }
    }

    fn end(&self) -> i64 {
        self.base + self.mono.len() as i64
    }

    fn placed(&self, out: f64) -> (f64, f64) {
        let i = self.map.partition_point(|m| m.0 <= out).saturating_sub(1);
        let (from, at, speed) = self.map[i];
        (at + (out - from) * speed, speed)
    }

    fn source(&self, out: f64) -> f64 {
        self.placed(out).0
    }

    pub(crate) fn reach(&self) -> i64 {
        match self.mode {
            Mode::Varispeed => {
                let fastest = self.map.iter().fold(0.0f64, |m, s| m.max(s.2));
                half_width(fastest).ceil() as i64 + 1
            }
            Mode::Wsola | Mode::Spectral => 0,
        }
    }

    pub(crate) fn lead(&mut self, samples: i64) {
        for section in &mut self.map {
            section.1 += samples as f64;
        }
    }

    fn ideal(&self, k: i64) -> i64 {
        self.source(k as f64 * self.hop as f64).round() as i64
    }

    pub(crate) fn push(&mut self, input: &[f32]) -> Vec<Block> {
        let ch = self.channels;
        self.input.extend_from_slice(input);
        self.mono
            .extend(input.chunks_exact(ch).map(|f| f.iter().sum::<f32>()));
        let mut out = Vec::new();
        while let Some(block) = self.next(false) {
            out.push(block);
        }
        out
    }

    pub(crate) fn finish(&mut self) -> Vec<Block> {
        let mut out = Vec::new();
        let end = self.end();
        while self.ideal(self.k) < end {
            match self.next(true) {
                Some(block) => out.push(block),
                None => break,
            }
        }
        if let Some(p) = self.prev.take() {
            out.push(Block {
                samples: std::mem::take(&mut self.tail),
                at: (p + self.hop as i64) as f64,
                rate: 1.0,
            });
        }
        if self.vocoder.as_ref().is_some_and(|v| v.has_tail) {
            let tail_frames = self.window - self.hop;
            let tail_len = tail_frames * self.channels;
            let tail_at = self
                .source((self.k * self.hop as i64) as f64)
                .min(end as f64);
            let tail_rate = ((end as f64 - tail_at).max(0.0) / tail_frames.max(1) as f64).min(1.0);
            if let Some(v) = &mut self.vocoder {
                out.push(Block {
                    samples: v.acc[..tail_len].to_vec(),
                    at: tail_at,
                    rate: tail_rate,
                });
                v.acc.fill(0.0);
                v.has_tail = false;
            }
        }
        out
    }

    fn spectral(&mut self, finishing: bool) -> Option<Block> {
        let hop = self.hop as i64;
        let first = self.k * hop;
        let in_center = self.source(first as f64).max(0.0);
        let in_start = in_center.floor() as i64;
        let need = in_start + self.window as i64;
        if self.end() < need {
            if !finishing {
                return None;
            }
            self.pad(need);
        }
        let ch = self.channels;
        let n = self.window;
        let v = self.vocoder.as_mut()?;
        let in_hop = v.prev_start.map(|p| (in_start - p).max(0) as f64);
        v.prev_start = Some(in_start);
        let scale = (2.0 / 3.0) / n as f32;
        let bins = n / 2 + 1;
        let mut buf = std::mem::take(&mut v.buf);
        buf.resize(n, Complex32::new(0.0, 0.0));
        for c in 0..ch {
            for j in 0..n {
                let idx = (in_start + j as i64 - self.base).max(0) as usize;
                let s = self.input.get(idx * ch + c).copied().unwrap_or(0.0);
                buf[j] = Complex32::new(s * v.hann[j], 0.0);
            }
            v.fwd.process(&mut buf);
            for b in 0..bins {
                let re = f64::from(buf[b].re);
                let im = f64::from(buf[b].im);
                let mag = re.hypot(im);
                let phase = im.atan2(re);
                let syn = match in_hop {
                    None => {
                        v.prev_phase[c][b] = phase;
                        v.sum_phase[c][b] = phase;
                        phase
                    }
                    Some(dh) => {
                        let omega = TAU * b as f64 / n as f64;
                        let true_freq = if dh == 0.0 {
                            omega
                        } else {
                            let expected = omega * dh;
                            let delta = wrap_pi(phase - v.prev_phase[c][b] - expected);
                            omega + delta / dh
                        };
                        let next_phase = wrap_pi(v.sum_phase[c][b] + true_freq * hop as f64);
                        v.prev_phase[c][b] = phase;
                        v.sum_phase[c][b] = next_phase;
                        next_phase
                    }
                };
                if b == 0 || b == n / 2 {
                    buf[b] = Complex32::new((mag * syn.cos()) as f32, 0.0);
                } else {
                    let val = Complex32::new((mag * syn.cos()) as f32, (mag * syn.sin()) as f32);
                    buf[b] = val;
                    buf[n - b] = val.conj();
                }
            }
            v.inv.process(&mut buf);
            for j in 0..n {
                v.acc[j * ch + c] += buf[j].re * v.hann[j] * scale;
            }
        }
        v.buf = buf;
        let hop_samples = self.hop * ch;
        let samples = v.acc[..hop_samples].to_vec();
        v.acc.copy_within(hop_samples.., 0);
        let tail_start = v.acc.len() - hop_samples;
        v.acc[tail_start..].fill(0.0);
        v.has_tail = true;
        self.k += 1;
        let end_at = self.source((self.k * hop) as f64).max(0.0);
        let rate = (end_at - in_center) / hop.max(1) as f64;
        let keep = (end_at.floor() as i64).clamp(self.base, self.end());
        let drop = (keep - self.base) as usize;
        if drop > 0 {
            self.input.drain(..drop * ch);
            self.mono.drain(..drop);
            self.base = keep;
        }
        Some(Block {
            samples,
            at: in_center,
            rate,
        })
    }

    fn resampled(&mut self, finishing: bool) -> Option<Block> {
        let first = self.k * self.hop as i64;
        let places: Vec<(f64, f64)> = (first..first + self.hop as i64)
            .map(|j| {
                let (x, speed) = self.placed(j as f64);
                (x.max(0.0), speed)
            })
            .collect();
        let need = (places.iter())
            .map(|&(x, speed)| (x + half_width(speed)).floor() as i64 + 1)
            .fold(0, i64::max);
        if self.end() < need {
            if !finishing {
                return None;
            }
            self.pad(need);
        }
        let ch = self.channels;
        let mut samples = Vec::with_capacity(places.len() * ch);
        let (mut sinc, mut head, mut made) = (Vec::new(), 0, None);
        for &(x, speed) in &places {
            let i = x.floor();
            if made != Some((x - i, speed)) {
                head = weights(x - i, speed, &mut sinc);
                made = Some((x - i, speed));
            }
            let from = i as i64 + head - self.base;
            let (held, inside) = sinc.split_at((-from).max(0) as usize);
            let held: f32 = held.iter().sum();
            let frames = &self.input[from.max(0) as usize * ch..];
            for c in 0..ch {
                let heard: f32 = (inside.iter().zip(frames[c..].iter().step_by(ch)))
                    .map(|(w, s)| w * s)
                    .sum();
                samples.push(held * self.input[c] + heard);
            }
        }
        self.k += 1;
        let at = self.source(first as f64).max(0.0);
        let out = (self.k * self.hop as i64) as f64;
        let next = self.source(out).max(0.0);
        let rate = (next - at) / self.hop.max(1) as f64;
        let first = (self.map.iter().filter(|m| m.0 > out)).fold(next, |x, m| x.min(m.1));
        let keep = (first.floor() as i64 - self.reach()).clamp(self.base, self.end());
        let drop = (keep - self.base) as usize;
        if drop > 0 {
            self.input.drain(..drop * ch);
            self.mono.drain(..drop);
            self.base = keep;
        }
        Some(Block { samples, at, rate })
    }

    fn next(&mut self, finishing: bool) -> Option<Block> {
        match self.mode {
            Mode::Varispeed => return self.resampled(finishing),
            Mode::Spectral => return self.spectral(finishing),
            Mode::Wsola => {}
        }
        let (hop, window, search) = (self.hop as i64, self.window as i64, self.search as i64);
        let n = self.ideal(self.k);
        let pos = match self.prev {
            None => n,
            Some(p) => {
                let natural = p + hop;
                let (lo, hi) = ((n - search).max(self.base), n + search);
                if !finishing && self.end() < (hi + window).max(natural + hop) {
                    return None;
                }
                if finishing {
                    self.pad((hi + window).max(natural + hop));
                }
                self.best(natural, lo, hi)
            }
        };
        if self.end() < pos + window {
            if !finishing {
                return None;
            }
            self.pad(pos + window);
        }
        let ch = self.channels;
        let from = (pos - self.base) as usize * ch;
        let fragment: Vec<f32> = self.input[from..from + self.window * ch]
            .iter()
            .enumerate()
            .map(|(i, s)| s * self.hann[i / ch])
            .collect();
        let half = self.hop * ch;
        let mut samples = fragment[..half].to_vec();
        if self.tail.len() == half {
            for (s, t) in samples.iter_mut().zip(&self.tail) {
                *s += t;
            }
        }
        self.tail = fragment[half..].to_vec();
        let (at, rate) = match self.prev {
            None => (pos as f64, 1.0),
            Some(p) => ((p + hop) as f64, (pos - p) as f64 / hop as f64),
        };
        self.prev = Some(pos);
        self.k += 1;
        let keep = (pos + hop).min(self.ideal(self.k) - search).max(self.base);
        let drop = (keep - self.base) as usize;
        if drop > 0 {
            self.input.drain(..drop * ch);
            self.mono.drain(..drop);
            self.base = keep;
        }
        Some(Block { samples, at, rate })
    }

    fn pad(&mut self, to: i64) {
        let more = (to - self.end()).max(0) as usize;
        self.input
            .resize(self.input.len() + more * self.channels, 0.0);
        self.mono.resize(self.mono.len() + more, 0.0);
    }

    fn best(&self, natural: i64, lo: i64, hi: i64) -> i64 {
        let at = |p: i64| &self.mono[(p - self.base) as usize..][..self.hop];
        let target = at(natural);
        let score = |p: i64, step: usize| -> f32 {
            at(p)
                .iter()
                .zip(target)
                .step_by(step)
                .map(|(a, b)| a * b)
                .sum()
        };
        let pick = |candidates: &mut dyn Iterator<Item = i64>, step| {
            candidates
                .map(|p| (p, score(p, step)))
                .fold(None, |best: Option<(i64, f32)>, (p, s)| match best {
                    Some((_, b)) if b >= s => best,
                    _ => Some((p, s)),
                })
                .map_or(lo, |(p, _)| p)
        };
        let coarse = pick(&mut (lo..=hi).step_by(2), 2);
        pick(&mut ((coarse - 1).max(lo)..=(coarse + 1).min(hi)), 1)
    }
}

fn wrap_pi(x: f64) -> f64 {
    (x + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frames: usize, freq: f64, rate: u32) -> Vec<f32> {
        (0..frames)
            .map(|i| (TAU * freq * i as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    fn dft_mag(samples: &[f32], freq: f64, rate: u32) -> f64 {
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        for (i, &s) in samples.iter().enumerate() {
            let phase = TAU * freq * i as f64 / f64::from(rate);
            re += f64::from(s) * phase.cos();
            im -= f64::from(s) * phase.sin();
        }
        re.hypot(im) / samples.len().max(1) as f64
    }

    #[test]
    fn resampled_shifts_pitch_with_speed_and_reports_input_clock() {
        let mut s = Stretch::for_shuttle_from(100_000.0, 2.0, ShuttleAudio::Varispeed, 48_000, 1);
        let pcm = sine(12_000, 440.0, 48_000);
        let blocks = s.push(&pcm);
        assert!(!blocks.is_empty());
        assert!((blocks[0].at - 100_000.0).abs() < 1e-6);
        assert!((blocks[0].rate - 2.0).abs() < 1e-6);
        assert!((blocks[1].at - (100_000.0 + (s.hop * 2) as f64)).abs() < 1e-6);
        let out: Vec<f32> = blocks.into_iter().flat_map(|b| b.samples).collect();
        assert!(dft_mag(&out, 880.0, 48_000) > 10.0 * dft_mag(&out, 440.0, 48_000));
    }

    #[test]
    fn spectral_vocoder_preserves_pitch_and_tracks_speed_changes() {
        let mut s = Stretch::for_shuttle_from(0.0, 2.0, ShuttleAudio::Spectral, 48_000, 1);
        let pcm = sine(48_000, 440.0, 48_000);
        let mut blocks = s.push(&pcm[..24_000]);
        s.set_speed(4.0);
        blocks.extend(s.push(&pcm[24_000..]));
        blocks.extend(s.finish());
        assert!(blocks.iter().any(|b| (b.rate - 2.0).abs() < 1e-6));
        assert!(blocks.iter().any(|b| (b.rate - 4.0).abs() < 1e-6));
        let first_half: Vec<f32> = blocks
            .iter()
            .filter(|b| (b.rate - 2.0).abs() < 1e-6)
            .flat_map(|b| b.samples.iter().copied())
            .collect();
        assert!(dft_mag(&first_half, 440.0, 48_000) > 10.0 * dft_mag(&first_half, 880.0, 48_000));
    }

    #[test]
    fn set_speed_prunes_old_map_entries() {
        let mut s = Stretch::for_shuttle_from(0.0, 2.0, ShuttleAudio::Spectral, 48_000, 1);
        let pcm = sine(8_192, 440.0, 48_000);
        for chunk in pcm.chunks(512) {
            let _ = s.push(chunk);
            s.set_speed(3.0);
        }
        assert!(s.map.len() <= 2);
    }

    #[test]
    fn spectral_handles_zero_dh_slow_speed_without_pitch_collapse() {
        let mut s = Stretch::for_shuttle_from(0.0, 0.001, ShuttleAudio::Spectral, 48_000, 1);
        let pcm = sine(2_060, 440.0, 48_000);
        let blocks = s.push(&pcm);
        assert!(blocks.len() > 4);
        let out: Vec<f32> = blocks.into_iter().flat_map(|b| b.samples).collect();
        assert!(out.iter().all(|x| x.is_finite()));
        assert!(dft_mag(&out, 440.0, 48_000) > 10.0 * dft_mag(&out, 0.0, 48_000));
    }

    #[test]
    fn spectral_finish_tail_does_not_advance_clock_past_end() {
        let mut s = Stretch::for_shuttle_from(0.0, 8.0, ShuttleAudio::Spectral, 48_000, 1);
        let pcm = sine(48_000, 440.0, 48_000);
        let _ = s.push(&pcm);
        let end = s.end();
        let blocks = s.finish();
        assert!(!blocks.is_empty());
        for b in &blocks {
            let to = b.at + b.samples.len() as f64 * b.rate;
            assert!(to <= end as f64 + 1e-6);
        }
    }
}
