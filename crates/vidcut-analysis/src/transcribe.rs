use std::path::Path;
use std::time::Instant;

use vidcut_ai::transcribe::{self as ai, Options};
use vidcut_media::error::{Error, Result};
use vidcut_media::sound::Reads;
use vidcut_plan::render::{AudioPiece, RenderPlan, SoundFile, SoundSource, Strip};
use vidcut_project::analysis::VoiceActivity;
use vidcut_project::model::Media;
use vidcut_project::transcript::{Asked, RATE, Speech};

pub type Mix<'a> = &'a dyn Fn(&[Vec<AudioPiece>], &[Strip], u32, u16) -> Reads;

pub(crate) fn heard_plan(
    plan: &RenderPlan,
    mix: Mix<'_>,
    path: &Path,
    started: Instant,
) -> Result<Vec<f32>> {
    if plan.sample_rate != RATE {
        return Err(Error::Invalid(format!(
            "speech is heard at {RATE} Hz, not {} Hz",
            plan.sample_rate
        )));
    }
    let total = plan.samples().max(0);
    let channels = plan.channels.max(1);
    let mut pcm = Vec::with_capacity(total as usize * usize::from(channels));
    let mix = mix(&plan.audio, &plan.strips, RATE, channels);
    ai::listen(mix, total, path, started, |more| {
        pcm.extend_from_slice(more);
        Ok(())
    })?;
    Ok(pcm)
}

pub fn voice_activity(
    media: &Media,
    stream: u32,
    models: &Path,
    download: bool,
    mix: Mix<'_>,
) -> Result<VoiceActivity> {
    let a = media
        .info
        .audio
        .iter()
        .find(|a| a.index == stream)
        .ok_or_else(|| Error::Invalid(format!("{}: no audio stream {stream}", media.id)))?;
    let secs = if a.duration > 0.0 {
        a.duration
    } else {
        media.info.duration
    };
    let total = (secs * f64::from(RATE)).ceil() as i64;
    let lane = vec![AudioPiece::Source {
        from: SoundSource::File(Box::new(SoundFile {
            media: media.id,
            path: media.file(),
            stream,
            heard: None,
            origin: a.first_pts,
        })),
        source_sample: 0,
        samples: total,
        gain_db: 0.0,
        silent: false,
        speed: 1.0,
        joined: false,
        elastic_wave: vidcut_project::model::ElasticWave::Off,
        opens: true,
        fade: None,
        edges: Box::default(),
        isolation: None,
        keyed: None,
        pan: 0.0,
        pan_keyed: None,
        equalizer: None,
        leveler: None,
        compressor: None,
        noise_reduction: None,
        reverb: None,
        plugins: Box::default(),
        clip: None,
        plugin_slots: Box::default(),
    }];
    ai::voice_activity_reads(
        mix(&[lane], &[], RATE, 1),
        total,
        &media.path,
        a.first_pts,
        models,
        download,
    )
}

pub fn transcribe_files(
    plans: &[&RenderPlan],
    asked: &Asked,
    options: &Options<'_>,
    mix: Mix<'_>,
) -> Result<Vec<Speech>> {
    let started = Instant::now();
    let label = ai::progress_path(asked, options.models)?;
    let mut pcms = Vec::with_capacity(plans.len());
    for plan in plans {
        let pcm = heard_plan(plan, mix, &label, started)?;
        pcms.push((pcm, plan.channels));
    }
    let refs: Vec<(&[f32], u16)> = pcms.iter().map(|(p, c)| (p.as_slice(), *c)).collect();
    ai::transcribe_pcms(&refs, asked, options, started)
}

pub fn transcribe(
    plan: &RenderPlan,
    asked: &Asked,
    options: &Options<'_>,
    mix: Mix<'_>,
) -> Result<Speech> {
    let started = Instant::now();
    let label = ai::progress_path(asked, options.models)?;
    let pcm = heard_plan(plan, mix, &label, started)?;
    ai::transcribe_pcm(&pcm, plan.channels, asked, options, started)
}
