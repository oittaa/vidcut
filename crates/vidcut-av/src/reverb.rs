use vidcut_core::equalizer::Filter;
use vidcut_core::model::Reverb;
use vidcut_core::reverb::{self, Echo, Tone};

pub(crate) struct Reverberator {
    channels: usize,
    echoes: Vec<Echo>,
    direct: f64,
    early: f64,
    tone: Filter<Tone>,
    past: Vec<f64>,
    span: usize,
    at: usize,
    wet: Vec<f32>,
}

impl Reverberator {
    pub(crate) fn new(settings: Reverb, rate: u32, channels: u16) -> Option<Self> {
        let ch = usize::from(channels);
        if ch == 0 || ch > reverb::MOST_CHANNELS {
            return None;
        }
        let echoes = reverb::echoes(&settings, rate);
        let span = echoes.iter().map(|e| e.delay).max().unwrap_or(0) + 1;
        Some(Self {
            channels: ch,
            direct: reverb::direct_gain(&settings),
            early: reverb::early_gain(&settings),
            tone: Filter::new(&Tone::early(&settings), rate, channels),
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
        for (frame, out) in samples.chunks_exact(ch).zip(wet.chunks_exact_mut(ch)) {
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
            self.at = (self.at + 1) % self.span;
        }
        if self.early != 0.0 {
            self.tone.run(&mut wet);
        }
        for (s, w) in samples.iter_mut().zip(&wet) {
            *s = (f64::from(*s) * self.direct) as f32 + w;
        }
        self.wet = wet;
    }
}
