use vidcut_base::error::{Error, Result};
use vidcut_project::analysis::{self, SilenceSettings, Span, SpeechSettings};
use vidcut_project::measure::{PlanSpec, SilentTarget};
use vidcut_project::model::{Duck, FIRST_BUS, Media, Project, SheetId, TrackId};
use vidcut_project::transcript;

use super::audio::{AudioPiece, SoundSource, levelled_tracks, sound_of_clip};
use super::clip::{
    lens_source, node_input, own_picture, sound_alone, sound_of_media, tape, with_only,
};
use super::ducking::{AudioSources, Measured, graph, hear_with, measure, speech_in};
use super::plan::{RenderPlan, flatten, flatten_video, with_prepared};
use super::quiet::quiet_parts;

pub fn build(p: &Project, spec: &PlanSpec) -> Result<RenderPlan> {
    match spec {
        PlanSpec::Flatten {
            sheet, from, to, ..
        } => flatten(p, sheet, *from, *to),
        PlanSpec::FlattenVideo { sheet, from, to } => flatten_video(p, sheet, *from, *to),
        PlanSpec::OwnPicture { sheet, clip } => own_picture(p, sheet, *clip),
        PlanSpec::NodeInput { sheet, clip, node } => node_input(p, sheet, *clip, node),
        PlanSpec::LensSource { sheet, clip } => lens_source(p, sheet, *clip),
        PlanSpec::SoundAlone { sheet, clip } => sound_alone(p, sheet, *clip),
        PlanSpec::Solo {
            sheet,
            clip,
            pre,
            grade,
            effects,
            from,
            to,
        } => {
            let mut solo = with_only(p, sheet, [*clip]);
            if let Ok(subtitles) = solo.subtitles_mut(sheet) {
                subtitles.clear();
            }
            for track in 0..solo.tracks(sheet).len() {
                let mut track = solo.tracks_mut(sheet).track_mut(track);
                track.transitions.clear();
                track.video_enabled = true;
                track.each_clip(
                    |_| true,
                    |k| {
                        k.enabled = true;
                        k.color_group = None;
                    },
                );
            }
            let (ti, ci) = (solo.find_clip(sheet, *clip))
                .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?;
            let mut c = solo.tracks_mut(sheet).clip_mut(ti, ci);
            let picture = c.picture.get_or_insert_with(Default::default);
            picture.opacity = None;
            picture.opacity_keys.clear();
            picture.composite_mode = None;
            picture.pre_clip_grade = pre.clone();
            picture.grade = grade.clone();
            if let Some(n) = effects {
                picture.effects.truncate(*n);
            }
            drop(c);
            let mut plan = flatten(&solo, sheet, *from, *to)?;
            plan.timeline_grade = None;
            Ok(plan)
        }
        PlanSpec::MediaSound {
            media,
            stream,
            channels,
        } => {
            let mut q = p.clone();
            q.settings.sample_rate = transcript::RATE;
            q.settings.channels = *channels;
            let (mut plan, _) = tape(&q, std::slice::from_ref(media))?;
            for piece in plan.audio.iter_mut().flatten() {
                if let AudioPiece::Source {
                    from: SoundSource::File(f),
                    ..
                } = piece
                {
                    f.stream = *stream;
                }
            }
            Ok(plan)
        }
        PlanSpec::TranscriptMix {
            sheet,
            from,
            to,
            tracks,
        } => {
            let mut q = p.clone();
            q.settings.sample_rate = transcript::RATE;
            q.settings.channels = 1;
            if let Some(t) = q.timeline_mut() {
                t.buses = None;
                t.monitor = None;
                for v in &mut t.vcas {
                    (v.muted, v.solo) = (false, false);
                }
            }
            for t in q.tracks_mut(sheet).heads_mut() {
                t.muted = !tracks.contains(&t.id);
                t.solo = false;
                t.outputs = vec![FIRST_BUS];
            }
            flatten(&q, sheet, *from, *to)
        }
    }
}

pub fn build_heard(p: &Project, spec: &PlanSpec, sources: &AudioSources<'_>) -> Result<RenderPlan> {
    let mut plan = build(p, spec)?;
    if matches!(
        spec,
        PlanSpec::Flatten {
            hear_ducking: true,
            ..
        }
    ) {
        hear_with(&mut plan, p, sources, false)?;
    }
    Ok(plan)
}

pub fn ducking_graph_with(
    p: &Project,
    sheet_id: &SheetId,
    target: TrackId,
    d: &Duck,
    range: (i64, i64),
    sources: &AudioSources<'_>,
    present: &dyn Fn(&Media) -> bool,
) -> Result<vidcut_project::duck::Graph> {
    graph(p, sheet_id, target, d, range, sources, present)
}

pub fn measure_ducking_with(
    p: &Project,
    sheet_id: &SheetId,
    target: TrackId,
    d: &Duck,
    sources: &AudioSources<'_>,
    present: &dyn Fn(&Media) -> bool,
    download: bool,
) -> Result<()> {
    measure(p, sheet_id, target, d, sources, present, download)
}

pub fn heard_speech_with(
    p: &Project,
    sheet_id: &SheetId,
    heard: &[TrackId],
    sources: &AudioSources<'_>,
    download: bool,
) -> Result<Vec<(f64, f64)>> {
    let mix = with_prepared(p, sheet_id, |p| {
        levelled_tracks(p, sheet_id, heard, (0, p.end(sheet_id)))
    })?;
    let seconds = |x: i64| x as f64 / f64::from(p.settings.sample_rate);
    let speech = speech_in(p, &mix, sources, download)?;
    Ok((speech.into_iter())
        .map(|(a, b)| (seconds(a), seconds(b)))
        .collect())
}

pub fn silent_parts_with(
    p: &Project,
    sheet_id: &SheetId,
    target: SilentTarget,
    settings: &SilenceSettings,
    speech: Option<&SpeechSettings>,
    sources: &AudioSources<'_>,
    download: bool,
) -> Result<Vec<(i64, i64)>> {
    let rate = p.settings.sample_rate;
    let (mix, fps, at, runs) = match target {
        SilentTarget::Media(id) => {
            let m: &Media = p
                .media(id)
                .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
            if m.info.audio.is_empty() {
                return Err(Error::invalid(format!("{} has no sound", m.id)));
            }
            let fps = m.rate(p.settings.fps);
            (sound_of_media(p, m), fps, 0, vec![(0, p.clip_frames(m))])
        }
        SilentTarget::Clip(id) => {
            let c = p
                .any_clip(sheet_id, id)
                .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
            if c.audio.is_none() {
                return Err(Error::invalid(format!(
                    "{} has no sound to find silence in",
                    c.id
                )));
            }
            let runs = c.runs(c.start, c.end()).into_iter();
            let heard = runs
                .filter(|(a, _)| c.pace().speed_at(a - c.start) != 0.0)
                .map(|(a, b)| (a - c.start, b - c.start));
            (
                sound_of_clip(p, sheet_id, c.id)?,
                p.fps(),
                c.start,
                heard.collect(),
            )
        }
    };
    let mut heard = Vec::new();
    for sound in mix.parts().sounds(rate) {
        let (id, stream) = (sound.file.media, sound.file.stream);
        let m = p
            .media(id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        let measured = match speech {
            Some(_) => Measured::Speech((sources.voice_activity)(m, stream, download)?),
            None => Measured::Levels((sources.audio_levels)(m, stream)?),
        };
        heard.push((sound, measured));
    }
    let per_frame = f64::from(rate) / fps.as_f64();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (a, b) in (runs.into_iter())
        .flat_map(|run| quiet_parts(&heard, run, per_frame, settings, speech))
        .map(|(a, b)| (at + a, at + b))
    {
        match out.last_mut() {
            Some(last) if last.1 == a => last.1 = b,
            _ => out.push((a, b)),
        }
    }
    Ok(out)
}

pub fn quiet_edges_with(
    p: &Project,
    sheet_id: &SheetId,
    spans: &[(i64, i64)],
    reach_secs: f64,
    sources: &AudioSources<'_>,
    mut known_words: impl FnMut(&Media, u32, &Span) -> Vec<(i64, i64)>,
) -> Result<Vec<(i64, i64)>> {
    let fps = p.fps();
    let reach = ((fps.as_f64() * reach_secs).round() as i64).max(1);
    let solo = p.any_solo(sheet_id);
    let heard: Vec<TrackId> = (p.tracks(sheet_id).iter())
        .filter(|t| p.audible(*t, solo))
        .map(|t| t.id)
        .collect();
    let from = spans.iter().map(|s| s.0 - reach).min().unwrap_or(0).max(0);
    let to = spans.iter().map(|s| s.1 + reach).max().unwrap_or(0);
    let mix = with_prepared(p, sheet_id, |p| {
        levelled_tracks(p, sheet_id, &heard, (from, to.max(from)))
    })?;
    let mut sounds = Vec::new();
    let mut known: Vec<(i64, i64)> = Vec::new();
    for sound in mix.parts().sounds(p.settings.sample_rate) {
        let span = sound.span(fps, from);
        let near = (spans.iter()).any(|&(s, e)| span.start <= e + reach && span.end >= s - reach);
        if !near {
            continue;
        }
        let (id, stream) = (sound.file.media, sound.file.stream);
        let m = p
            .media(id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        known.extend(known_words(m, stream, &span));
        sounds.push((span, (sources.audio_levels)(m, stream)?, sound));
    }
    let per_frame = f64::from(p.settings.sample_rate) / fps.as_f64();
    let level = |frame: i64| -> f64 {
        let x = (frame - from) as f64 * per_frame;
        (sounds.iter())
            .filter(|(span, ..)| span.start <= frame && frame <= span.end)
            .map(|(_, levels, s)| levels.peak_around(s.time(x)) * analysis::linear(s.db(x)))
            .sum()
    };
    Ok(spans
        .iter()
        .map(|&(s, e)| {
            let inside = known.iter().filter(|w| s <= w.0 && w.1 <= e);
            let first = inside
                .clone()
                .map(|w| w.0 - s + (w.1 - w.0) / 3)
                .min()
                .unwrap_or(0);
            let last = inside.map(|w| e - w.1 + (w.1 - w.0) / 3).min().unwrap_or(0);
            let before = known.iter().filter(|w| w.1 <= s).map(|w| w.1).max();
            let after = known.iter().filter(|w| w.0 >= e).map(|w| w.0).min();
            let from = before.map_or(s, |end| end.max(s - reach)).max(0);
            let to = after.map_or(e, |start| start.min(e + reach));
            let a = analysis::quietest(level, s, from..=(s + first).min(e - 1));
            let b = analysis::quietest(level, e, (e - last).max(a + 1)..=to.max(a + 1));
            (a, b)
        })
        .collect())
}
