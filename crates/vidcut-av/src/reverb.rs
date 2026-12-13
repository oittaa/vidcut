use vidcut_project::equalizer::graphic::Graphic;
use vidcut_project::equalizer::{Biquad, Filter, flushed};
use vidcut_project::model::Reverb;
use vidcut_project::reverb::{self, Echo, Tone};

pub(crate) struct Reverberator {
    channels: usize,
    echoes: Vec<Echo>,
    direct: f64,
    early: f64,
    tone: Filter<Tone>,
    late: Option<Late>,
    past: Vec<f64>,
    span: usize,
    at: usize,
    wet: Vec<f32>,
}

struct Line {
    buffer: Vec<f64>,
    at: usize,
    gain: f64,
    stages: Vec<Biquad>,
    memory: Vec<[f64; 2]>,
    feed: [f64; 2],
    take: [f64; 2],
}

struct Late {
    lines: Vec<Line>,
    mixed: Vec<f64>,
    delay: usize,
    gain: f64,
    shape: Filter<Graphic>,
    tone: Filter<Tone>,
    sound: Vec<f32>,
}

fn mix(v: &mut [f64]) {
    let n = v.len();
    let mut h = 1;
    while h < n {
        for i in (0..n).step_by(2 * h) {
            for j in i..i + h {
                let (a, b) = (v[j], v[j + h]);
                v[j] = a + b;
                v[j + h] = a - b;
            }
        }
        h *= 2;
    }
    let scale = (n as f64).sqrt().recip();
    for x in v {
        *x *= scale;
    }
}

impl Late {
    fn new(settings: &Reverb, rate: u32, channels: u16) -> Option<Self> {
        let gain = reverb::late_gain(settings);
        if gain == 0.0 {
            return None;
        }
        let tail = reverb::tail(settings, rate);
        let lines: Vec<Line> = (tail.lines.into_iter())
            .map(|l| Line {
                buffer: vec![0.0; l.length],
                at: 0,
                gain: l.gain,
                memory: vec![[0.0; 2]; l.stages.len()],
                stages: l.stages,
                feed: l.feed,
                take: l.take,
            })
            .collect();
        Some(Self {
            mixed: vec![0.0; lines.len()],
            lines,
            delay: tail.delay,
            gain: gain * tail.output.gain,
            shape: Filter::new(&tail.output, rate, channels),
            tone: Filter::new(&Tone::late(settings), rate, channels),
            sound: Vec::new(),
        })
    }

    fn step(&mut self, input: [f64; 2]) -> [f64; 2] {
        for (line, m) in self.lines.iter_mut().zip(&mut self.mixed) {
            let mut v = line.buffer[line.at];
            for (stage, memory) in line.stages.iter().zip(&mut line.memory) {
                v = stage.step(v, memory);
                *memory = memory.map(flushed);
            }
            *m = v * line.gain;
        }
        let out = std::array::from_fn(|c| {
            (self.lines.iter().zip(&self.mixed))
                .map(|(l, m)| l.take[c] * m)
                .sum()
        });
        mix(&mut self.mixed);
        for (line, m) in self.lines.iter_mut().zip(&self.mixed) {
            line.buffer[line.at] = flushed(m + line.feed[0] * input[0] + line.feed[1] * input[1]);
            line.at = (line.at + 1) % line.buffer.len();
        }
        out
    }
}

impl Reverberator {
    pub(crate) fn new(settings: Reverb, rate: u32, channels: u16) -> Option<Self> {
        let ch = usize::from(channels);
        if ch == 0 || ch > reverb::MOST_CHANNELS {
            return None;
        }
        let echoes = reverb::echoes(&settings, rate);
        let late = Late::new(&settings, rate, channels);
        let span = (echoes.iter().map(|e| e.delay))
            .chain(late.as_ref().map(|l| l.delay))
            .max()
            .unwrap_or(0)
            + 1;
        Some(Self {
            channels: ch,
            direct: reverb::direct_gain(&settings),
            early: reverb::early_gain(&settings),
            tone: Filter::new(&Tone::early(&settings), rate, channels),
            late,
            echoes,
            past: vec![0.0; span * ch],
            span,
            at: 0,
            wet: Vec::new(),
        })
    }

    fn heard(&self, delay: usize, c: usize) -> f64 {
        let i = (self.at + self.span - delay) % self.span;
        self.past[i * self.channels + c]
    }

    pub(crate) fn run(&mut self, samples: &mut [f32]) {
        let ch = self.channels;
        let mut wet = std::mem::take(&mut self.wet);
        wet.clear();
        wet.resize(samples.len(), 0.0);
        let mut late = self.late.take();
        if let Some(l) = late.as_mut() {
            l.sound.clear();
            l.sound.resize(samples.len(), 0.0);
        }
        let frames = samples.chunks_exact(ch).zip(wet.chunks_exact_mut(ch));
        for (f, (frame, out)) in frames.enumerate() {
            for (c, s) in frame.iter().enumerate() {
                self.past[self.at * ch + c] = f64::from(*s);
            }
            if self.early != 0.0 {
                for (c, w) in out.iter_mut().enumerate() {
                    let sum: f64 = (self.echoes.iter())
                        .map(|e| match ch {
                            1 => e.mono * self.heard(e.delay, 0),
                            _ => self.heard(e.delay, c) + e.cross * self.heard(e.delay, 1 - c),
                        } * e.gain)
                        .sum();
                    *w = (sum * self.early) as f32;
                }
            }
            if let Some(l) = late.as_mut() {
                let input =
                    std::array::from_fn(|c| if c < ch { self.heard(l.delay, c) } else { 0.0 });
                let y = l.step(input);
                for (s, v) in l.sound[f * ch..(f + 1) * ch].iter_mut().zip(y) {
                    *s = v as f32;
                }
            }
            self.at = (self.at + 1) % self.span;
        }
        if self.early != 0.0 {
            self.tone.run(&mut wet);
            self.tone.flush_subnormals();
        }
        if let Some(l) = late.as_mut() {
            l.shape.run(&mut l.sound);
            l.tone.run(&mut l.sound);
            l.shape.flush_subnormals();
            l.tone.flush_subnormals();
            for (w, s) in wet.iter_mut().zip(&l.sound) {
                *w += (f64::from(*s) * l.gain) as f32;
            }
        }
        self.late = late;
        for (s, w) in samples.iter_mut().zip(&wet) {
            let v = (f64::from(*s) * self.direct) as f32 + w;
            *s = if v.is_subnormal() { 0.0 } else { v };
        }
        self.wet = wet;
    }
}
