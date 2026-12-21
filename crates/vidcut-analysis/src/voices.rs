use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use vidcut_ai::voices as ai;
use vidcut_media::error::{Error, Result};
use vidcut_plan::render::RenderPlan;
use vidcut_project::transcript::Speech;
use vidcut_project::voices::{Signature, speaker_spans};

use crate::transcribe::{Mix, heard_plan};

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
    ai::get_ready(dir, download)?;
    let path = ai::model_path(dir)?;
    let pcm = heard_plan(plan, mix, &path, Instant::now())?;
    ai::extract_from_pcm(dir, &pcm, &spans, download)
}

pub fn extract_span_from_plan(
    dir: &Path,
    plan: &RenderPlan,
    start: f64,
    end: f64,
    mix: Mix<'_>,
    download: bool,
) -> Result<Signature> {
    if !(start.is_finite() && end.is_finite() && end - start >= ai::MIN_SPEECH_SECS) {
        return Err(Error::Invalid(format!(
            "need at least {:.1} s of speech for a voice signature",
            ai::MIN_SPEECH_SECS
        )));
    }
    ai::get_ready(dir, download)?;
    let path = ai::model_path(dir)?;
    let pcm = heard_plan(plan, mix, &path, Instant::now())?;
    ai::extract_span_from_pcm(dir, &pcm, start, end, download)
}
