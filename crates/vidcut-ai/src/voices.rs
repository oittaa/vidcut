use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use tract_onnx::prelude::*;
use vidcut_base::lru::Lru;
use vidcut_plan::render::RenderPlan;
use vidcut_project::transcript::{RATE, Speech};
use vidcut_project::voices::{MODEL, Signature, centroid, normalize, speaker_spans};

use crate::models::{self, Fetch};
use vidcut_media::error::{Error, Result};
use vidcut_media::sound::Mix;

pub use vidcut_project::catalog::WESPEAKER_ONNX as WESPEAKER;

const FRAME_LEN: usize = 400;
const FRAME_SHIFT: usize = 160;
const FFT_SIZE: usize = 512;
const MEL_BINS: usize = 80;
const LOW_FREQ: f64 = 20.0;
const HIGH_FREQ: f64 = 8000.0;
const PREEMPH: f32 = 0.97;
const PCM_SCALE: f32 = 32768.0;
const CHUNK_FRAMES: usize = 200;
const CHUNK_SAMPLES: usize = (CHUNK_FRAMES - 1) * FRAME_SHIFT + FRAME_LEN;
const CHUNK_HOP_SAMPLES: usize = RATE as usize;
const MIN_SPEECH_SECS: f64 = 0.8;
const MAX_SPEECH_SECS: f64 = 30.0;
const MAX_CHUNKS: usize = 20;
const EMBED_DIM: usize = 512;
const MODELS_KEPT: usize = 2;

pub(crate) fn get_ready(dir: &Path, download: bool) -> Result<()> {
    if models::present(dir, &WESPEAKER) {
        return Ok(());
    }
    if !download {
        return Err(Error::Missing(format!(
            "{} ({}) isn't on this computer yet: pass download (--download) to download it into \
             {}, checked against its SHA-256",
            WESPEAKER.title,
            models::size(WESPEAKER.bytes),
            dir.display()
        )));
    }
    models::network();
    models::fetch(&Fetch::of(&WESPEAKER), dir)?;
    Ok(())
}

pub(crate) fn inspect(dir: &Path, download: bool) -> Result<()> {
    get_ready(dir, download)?;
    models::verify(dir, &[WESPEAKER])?;
    let m = Model::load(&models::file_path(dir, WESPEAKER.name)?)?;
    let probe = vec![0.0f32; CHUNK_FRAMES * MEL_BINS];
    let emb = m.embed_fbank(&probe)?;
    if emb.len() != EMBED_DIM {
        return Err(Error::Invalid(format!(
            "{}: expected {EMBED_DIM}-dim embedding, got {}",
            WESPEAKER.name,
            emb.len()
        )));
    }
    Ok(())
}

struct Frontend {
    window: [f32; FRAME_LEN],
    filters: Vec<Vec<(usize, f32)>>,
    fft: Arc<dyn Fft<f32>>,
}

impl Frontend {
    fn new() -> Self {
        let mut window = [0.0f32; FRAME_LEN];
        for (i, w) in window.iter_mut().enumerate() {
            let phase = 2.0 * PI * i as f64 / (FRAME_LEN - 1) as f64;
            *w = (0.54 - 0.46 * phase.cos()) as f32;
        }
        let filters = mel_filters();
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        Self {
            window,
            filters,
            fft,
        }
    }

    fn fbank(&self, pcm: &[f32]) -> Vec<f32> {
        if pcm.len() < FRAME_LEN {
            return Vec::new();
        }
        let frames = 1 + (pcm.len() - FRAME_LEN) / FRAME_SHIFT;
        let mut out = vec![0.0f32; frames * MEL_BINS];
        let mut buf = [Complex32::new(0.0, 0.0); FFT_SIZE];
        let mut centered = [0.0f32; FRAME_LEN];
        let mut power = [0.0f32; FFT_SIZE / 2];
        for t in 0..frames {
            let slice = &pcm[t * FRAME_SHIFT..t * FRAME_SHIFT + FRAME_LEN];
            let mean = slice.iter().map(|&s| s * PCM_SCALE).sum::<f32>() / FRAME_LEN as f32;
            for (dst, &s) in centered.iter_mut().zip(slice) {
                *dst = s * PCM_SCALE - mean;
            }
            buf[0] = Complex32::new(centered[0] * (1.0 - PREEMPH) * self.window[0], 0.0);
            for i in 1..FRAME_LEN {
                let pre = centered[i] - PREEMPH * centered[i - 1];
                buf[i] = Complex32::new(pre * self.window[i], 0.0);
            }
            for slot in &mut buf[FRAME_LEN..] {
                *slot = Complex32::new(0.0, 0.0);
            }
            self.fft.process(&mut buf);
            for (p, c) in power.iter_mut().zip(&buf[..FFT_SIZE / 2]) {
                *p = c.re * c.re + c.im * c.im;
            }
            let row = &mut out[t * MEL_BINS..(t + 1) * MEL_BINS];
            for (bin, weights) in row.iter_mut().zip(&self.filters) {
                let energy: f32 = weights.iter().map(|&(k, w)| power[k] * w).sum();
                *bin = energy.max(f32::EPSILON).ln();
            }
        }
        let mut means = [0.0f64; MEL_BINS];
        for t in 0..frames {
            for b in 0..MEL_BINS {
                means[b] += f64::from(out[t * MEL_BINS + b]);
            }
        }
        for m in &mut means {
            *m /= frames as f64;
        }
        for t in 0..frames {
            for b in 0..MEL_BINS {
                out[t * MEL_BINS + b] -= means[b] as f32;
            }
        }
        out
    }
}

fn hz_to_mel(hz: f64) -> f64 {
    1127.0 * (1.0 + hz / 700.0).ln()
}

fn mel_filters() -> Vec<Vec<(usize, f32)>> {
    let mel_lo = hz_to_mel(LOW_FREQ);
    let mel_hi = hz_to_mel(HIGH_FREQ);
    let delta = (mel_hi - mel_lo) / (MEL_BINS + 1) as f64;
    let bin_hz = f64::from(RATE) / FFT_SIZE as f64;
    let mut filters = Vec::with_capacity(MEL_BINS);
    for b in 0..MEL_BINS {
        let left = mel_lo + b as f64 * delta;
        let center = mel_lo + (b + 1) as f64 * delta;
        let right = mel_lo + (b + 2) as f64 * delta;
        let mut weights = Vec::new();
        for k in 0..(FFT_SIZE / 2) {
            let mel = hz_to_mel(k as f64 * bin_hz);
            let up = (mel - left) / (center - left);
            let down = (right - mel) / (right - center);
            let w = up.min(down);
            if w > 0.0 {
                weights.push((k, w as f32));
            }
        }
        filters.push(weights);
    }
    filters
}

struct Model {
    plan: Arc<TypedRunnableModel>,
    frontend: Frontend,
}

fn bad(path: &Path, what: impl Display) -> Error {
    Error::Invalid(format!("{}: {what}", path.display()))
}

impl Model {
    fn load(path: &Path) -> Result<Self> {
        let onnx = tract_onnx::onnx()
            .with_ignore_output_shapes(true)
            .with_ignore_value_info(true);
        let mut model = onnx.model_for_path(path).map_err(|e| bad(path, e))?;
        model
            .set_input_fact(0, f32::fact([1, CHUNK_FRAMES, MEL_BINS]).into())
            .map_err(|e| bad(path, e))?;
        let plan = model
            .into_optimized()
            .and_then(|m| m.into_runnable())
            .map_err(|e| bad(path, e))?;
        Ok(Self {
            plan,
            frontend: Frontend::new(),
        })
    }

    fn embed_fbank(&self, feats: &[f32]) -> Result<Vec<f32>> {
        let input = Tensor::from_shape(&[1, CHUNK_FRAMES, MEL_BINS], feats)
            .map_err(|e| Error::Invalid(format!("voice features: {e}")))?;
        let out = self
            .plan
            .run(tvec!(input.into()))
            .map_err(|e| Error::Invalid(format!("voice embedding failed: {e}")))?;
        let view = out[0]
            .to_plain_array_view::<f32>()
            .map_err(|e| Error::Invalid(format!("voice embedding output: {e}")))?;
        let raw = view
            .as_slice()
            .ok_or_else(|| Error::Invalid("voice embedding output was not contiguous".into()))?;
        normalize(raw)
            .ok_or_else(|| Error::Invalid("voice embedding was zero or non-finite".into()))
    }

    fn embed_chunks(&self, pcm: &[f32], spans: &[(f64, f64)]) -> Result<Option<Signature>> {
        let (picked, total_secs) = select_spans(spans);
        if total_secs < MIN_SPEECH_SECS {
            return Ok(None);
        }

        let mut windows: Vec<(f64, Vec<f32>)> = Vec::new();
        let mut short_buf: Vec<f32> = Vec::new();
        for &(a, b) in &picked {
            let s0 = ((a * f64::from(RATE)).round().max(0.0) as usize).min(pcm.len());
            let s1 = ((b * f64::from(RATE)).round().max(0.0) as usize).min(pcm.len());
            if s1 <= s0 {
                continue;
            }
            let seg = &pcm[s0..s1];
            if seg.len() < (MIN_SPEECH_SECS * f64::from(RATE)) as usize {
                short_buf.extend_from_slice(seg);
                continue;
            }
            if seg.len() <= CHUNK_SAMPLES {
                let secs = seg.len() as f64 / f64::from(RATE);
                windows.push((secs, fit_chunk(seg)));
            } else {
                let mut pos = 0;
                while pos < seg.len() && windows.len() < MAX_CHUNKS {
                    let end = (pos + CHUNK_SAMPLES).min(seg.len());
                    let slice = &seg[pos..end];
                    let secs = slice.len() as f64 / f64::from(RATE);
                    if secs >= MIN_SPEECH_SECS {
                        windows.push((secs, fit_chunk(slice)));
                    }
                    if end == seg.len() {
                        break;
                    }
                    pos += CHUNK_HOP_SAMPLES;
                }
            }
        }
        if windows.is_empty() && short_buf.len() >= (MIN_SPEECH_SECS * f64::from(RATE)) as usize {
            let mut pos = 0;
            while pos < short_buf.len() && windows.len() < MAX_CHUNKS {
                let end = (pos + CHUNK_SAMPLES).min(short_buf.len());
                let slice = &short_buf[pos..end];
                let secs = slice.len() as f64 / f64::from(RATE);
                if secs >= MIN_SPEECH_SECS {
                    windows.push((secs, fit_chunk(slice)));
                }
                if end == short_buf.len() {
                    break;
                }
                pos += CHUNK_HOP_SAMPLES;
            }
        }
        if windows.is_empty() {
            return Ok(None);
        }
        let mut embs: Vec<(f64, Vec<f32>)> = Vec::with_capacity(windows.len());
        for (secs, chunk) in windows.into_iter().take(MAX_CHUNKS) {
            vidcut_media::cancel::stop()?;
            let feats = self.frontend.fbank(&chunk);
            if feats.len() != CHUNK_FRAMES * MEL_BINS {
                continue;
            }
            embs.push((secs, self.embed_fbank(&feats)?));
        }
        let items: Vec<(f64, &[f32])> = embs.iter().map(|(s, v)| (*s, v.as_slice())).collect();
        let Some(vector) = centroid(&items) else {
            return Ok(None);
        };
        Ok(Some(Signature {
            model: MODEL.to_string(),
            secs: total_secs,
            vector,
        }))
    }
}

fn select_spans(spans: &[(f64, f64)]) -> (Vec<(f64, f64)>, f64) {
    let mut ordered: Vec<(f64, f64)> = spans.iter().copied().filter(|&(a, b)| b > a).collect();
    ordered.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
    let mut picked = Vec::new();
    let mut total_secs = 0.0;
    for (a, b) in ordered {
        let remaining = MAX_SPEECH_SECS - total_secs;
        if remaining <= 0.0 {
            break;
        }
        let raw = b - a;
        let len = raw.min(remaining);
        if total_secs >= MIN_SPEECH_SECS && len < MIN_SPEECH_SECS && raw > remaining {
            break;
        }
        picked.push((a, a + len));
        total_secs += len;
    }
    picked.sort_by(|a, b| a.0.total_cmp(&b.0));
    (picked, total_secs.min(MAX_SPEECH_SECS))
}

fn fit_chunk(seg: &[f32]) -> Vec<f32> {
    if seg.len() >= CHUNK_SAMPLES {
        return seg[..CHUNK_SAMPLES].to_vec();
    }
    let mut out = Vec::with_capacity(CHUNK_SAMPLES);
    while out.len() < CHUNK_SAMPLES {
        let need = CHUNK_SAMPLES - out.len();
        let take = need.min(seg.len());
        out.extend_from_slice(&seg[..take]);
    }
    out
}

static MODELS: Mutex<Lru<PathBuf, Arc<Model>, MODELS_KEPT>> = Mutex::new(Lru::new());

fn cached(dir: &Path, download: bool) -> Result<Arc<Model>> {
    get_ready(dir, download)?;
    let path = models::file_path(dir, WESPEAKER.name)?;
    let mut guard = MODELS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(m) = guard.get(&path) {
        return Ok(m.clone());
    }
    drop(guard);
    let loaded = Arc::new(Model::load(&path)?);
    let mut guard = MODELS.lock().unwrap_or_else(PoisonError::into_inner);
    guard.insert(path, loaded.clone());
    Ok(loaded)
}

pub(crate) fn extract_from_pcm(
    dir: &Path,
    pcm: &[f32],
    spans: &BTreeMap<u32, Vec<(f64, f64)>>,
    download: bool,
) -> Result<BTreeMap<u32, Signature>> {
    if spans.is_empty() || pcm.len() < FRAME_LEN {
        return Ok(BTreeMap::new());
    }
    let model = cached(dir, download)?;
    let mut out = BTreeMap::new();
    for (&speaker, list) in spans {
        vidcut_media::cancel::stop()?;
        if let Some(sig) = model.embed_chunks(pcm, list)? {
            out.insert(speaker, sig);
        }
    }
    Ok(out)
}

pub fn extract_from_plan(
    dir: &Path,
    plan: &RenderPlan,
    speech: &Speech,
    mix: Mix<'_>,
    download: bool,
) -> Result<BTreeMap<u32, Signature>> {
    let spans = speaker_spans(&speech.said);
    if spans.is_empty() {
        return Ok(BTreeMap::new());
    }
    get_ready(dir, download)?;
    let path = models::file_path(dir, WESPEAKER.name)?;
    let pcm = crate::transcribe::heard_plan(plan, mix, &path, std::time::Instant::now())?;
    extract_from_pcm(dir, &pcm, &spans, download)
}

pub fn extract_span_from_plan(
    dir: &Path,
    plan: &RenderPlan,
    start: f64,
    end: f64,
    mix: Mix<'_>,
    download: bool,
) -> Result<Signature> {
    if !(start.is_finite() && end.is_finite() && end - start >= MIN_SPEECH_SECS) {
        return Err(Error::Invalid(format!(
            "need at least {MIN_SPEECH_SECS:.1} s of speech for a voice signature"
        )));
    }
    get_ready(dir, download)?;
    let path = models::file_path(dir, WESPEAKER.name)?;
    let pcm = crate::transcribe::heard_plan(plan, mix, &path, std::time::Instant::now())?;
    let model = cached(dir, download)?;
    model.embed_chunks(&pcm, &[(start, end)])?.ok_or_else(|| {
        Error::Invalid("not enough audio in that range for a voice signature".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mel_filters_have_eighty_normalized_triangular_bins() {
        let filters = mel_filters();
        assert_eq!(filters.len(), MEL_BINS);
        assert!(filters.iter().all(|f| !f.is_empty()));
        assert_eq!(filters[0][0].0, 1);
        assert!(filters[79].last().unwrap().0 <= 255);
    }

    #[test]
    fn fbank_has_expected_shape_and_zero_mean_per_bin() {
        let fe = Frontend::new();
        let pcm: Vec<f32> = (0..CHUNK_SAMPLES)
            .map(|i| 0.25 * (2.0 * PI * 440.0 * i as f64 / f64::from(RATE)).sin() as f32)
            .collect();
        let feats = fe.fbank(&pcm);
        assert_eq!(feats.len(), CHUNK_FRAMES * MEL_BINS);
        for b in 0..MEL_BINS {
            let mean: f32 = (0..CHUNK_FRAMES)
                .map(|t| feats[t * MEL_BINS + b])
                .sum::<f32>()
                / CHUNK_FRAMES as f32;
            assert!(mean.abs() < 1e-4, "bin {b} mean {mean}");
        }
    }

    #[test]
    fn fit_chunk_repeats_short_audio_to_chunk_samples() {
        let got = fit_chunk(&[1.0, 2.0, 3.0]);
        assert_eq!(got.len(), CHUNK_SAMPLES);
        assert_eq!(&got[..6], &[1.0, 2.0, 3.0, 1.0, 2.0, 3.0]);
    }

    #[test]
    fn select_spans_caps_a_single_long_span_at_max_speech_secs() {
        let (picked, total) = select_spans(&[(5.0, 125.0)]);
        assert_eq!(picked, vec![(5.0, 5.0 + MAX_SPEECH_SECS)]);
        assert_eq!(total, MAX_SPEECH_SECS);
    }
}
