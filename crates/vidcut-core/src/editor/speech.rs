use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use crate::transcripts;
use vidcut_commands::{ClipPart, ClipRef, OneOrMany};
use vidcut_edit::ops::{self};
use vidcut_plan::render::ducking::Measured;
use vidcut_plan::render::{
    AudioPiece, RenderPlan, SoundSource, levelled_tracks, sound_of_clip, sound_of_media,
    with_prepared,
};
use vidcut_project::analysis::{self, SilenceSettings, Span, SpeechSettings};
use vidcut_project::error::{Error, Result};
use vidcut_project::model::{Clip, ClipId, Media, Project};
use vidcut_project::retime;
use vidcut_project::speech::{Detect, FindSpeech, HearFrom};
use vidcut_project::time::TimeSpec;
use vidcut_project::transcript::{self, Speech};

use super::resolve::{ctx, hear_speech, length, parakeet_asked, resolve, resolve_clips};
use super::*;
use vidcut_project::lookup;

pub(super) fn transcribed_range(
    p: &Project,
    sheet_id: &SheetId,
    range: Option<&vidcut_project::time::RangeSpec>,
    playhead: Option<i64>,
) -> Result<(i64, i64)> {
    let (a, b) = match range {
        Some(r) => ctx(p, sheet_id, playhead).range(r)?,
        None => match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
            (Some(a), Some(b)) => (a, b),
            _ => (0, p.end(sheet_id)),
        },
    };
    if b <= a {
        return Err(Error::invalid("nothing to transcribe: the range is empty"));
    }
    Ok((a, b))
}

pub(super) fn heard_tracks(
    p: &Project,
    sheet_id: &SheetId,
    tracks: Option<&[String]>,
) -> Result<Vec<String>> {
    let Some(list) = tracks else {
        let solo = p.any_solo(sheet_id);
        return Ok(p
            .tracks(sheet_id)
            .iter()
            .filter(|t| p.audible(*t, solo))
            .map(|t| t.id.clone())
            .collect());
    };
    if list.is_empty() {
        return Err(Error::usage("tracks: name at least one track to hear"));
    }
    if let Some(id) = list.iter().find(|id| p.track(sheet_id, id).is_none()) {
        return Err(Error::not_found(format!("tracks: no track {id}")));
    }
    Ok(p.tracks(sheet_id)
        .iter()
        .filter(|t| list.contains(&t.id))
        .map(|t| t.id.clone())
        .collect())
}

pub(super) fn sounding(p: &Project, sheet_id: &SheetId, heard: &[String]) -> Vec<String> {
    p.tracks(sheet_id)
        .iter()
        .filter(|t| heard.contains(&t.id) && t.every_clip().any(|c| c.audio.is_some()))
        .map(|t| t.id.clone())
        .collect()
}

pub(crate) fn sound_plan(
    p: &Project,
    sheet_id: &SheetId,
    a: i64,
    b: i64,
    heard: &[String],
) -> Result<RenderPlan> {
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
    for t in q.tracks_mut(sheet_id).heads_mut() {
        t.muted = !heard.contains(&t.id);
        t.solo = false;
        t.outputs = vec![vidcut_project::model::FIRST_BUS.to_string()];
    }
    vidcut_plan::render::flatten(&q, sheet_id, a, b)
}

pub(super) fn hearing(hear: Option<HearFrom>, asked: &transcript::Asked) -> Result<HearFrom> {
    let can = asked.model_file.is_none() && asked.model.times_words();
    match hear {
        Some(HearFrom::Media) if !can => Err(Error::invalid(
            "hear: media keeps each file's words with their times, which only parakeet-ultra \
             gives: use it without a model_file, or hear the mix (hear: mix)",
        )),
        Some(h) => Ok(h),
        None if can => Ok(HearFrom::Media),
        None => Ok(HearFrom::Mix),
    }
}

pub(super) fn reuse(from: HearFrom) -> Reuse {
    match from {
        HearFrom::Transcript => Reuse::Any,
        _ => Reuse::MadeOrHeard,
    }
}

pub(super) fn sound_secs(m: &Media, stream: u32) -> f64 {
    match m.info.audio.iter().find(|a| a.index == stream) {
        Some(a) if a.duration > 0.0 => a.duration,
        _ => m.info.duration,
    }
}

pub(super) fn file_count(n: usize) -> String {
    match n {
        1 => "1 file".into(),
        n => format!("{n} files"),
    }
}

pub(super) fn upload_check(
    asked: &transcript::Asked,
    sent: &[(f64, u16)],
    what: &str,
) -> Result<()> {
    if !asked.model.paid() || asked.send {
        return Ok(());
    }
    let secs = sent.iter().map(|&(s, _)| s).sum();
    let mb: f64 = sent.iter().map(|&(s, c)| transcript::upload_mb(s, c)).sum();
    Err(Error::new(
        vidcut_project::error::ErrorCode::Dependency,
        format!(
            "{what} would be sent to {}: {} of audio, about {:.0} MB, {} at ${:.2} an hour. \
             Pass send (--send) to upload it",
            asked.model.company(),
            vidcut_project::subtitles::clock(secs, '.'),
            mb.ceil(),
            transcript::dollars(transcript::cost(asked.model, secs)),
            asked.model.dollars_per_hour()
        ),
    ))
}

pub(super) fn device_json(s: &Speech) -> Value {
    match s.device.is_empty() {
        true => Value::Null,
        false => json!(s.device),
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Reuse {
    Any,
    Made,
    MadeOrHeard,
}

#[derive(Clone)]
pub(super) struct Placed {
    pub(super) track: usize,
    pub(super) clip: ClipId,
    pub(super) start: i64,
    pub(super) end: i64,
    pub(super) word: transcript::Word,
    pub(super) language: Option<String>,
    pub(super) person: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn clip_speech(
    p: &Project,
    sheet_id: &SheetId,
    env: &dyn Env,
    (a, b): (i64, i64),
    heard: &[String],
    asked: &transcript::Asked,
    use_kept: Reuse,
    mut speakers_out: Option<&mut vidcut_project::model::Speakers>,
) -> Result<(Speech, Vec<Value>, Vec<String>)> {
    let fps = p.fps();
    let mut speech = Speech {
        model: asked.model_name(),
        device: String::new(),
        language: asked.language.clone().filter(|_| use_kept != Reuse::Any),
        timing: transcript::Timing::Words,
        pieces: 0,
        longest_piece: 0.0,
        said: Vec::new(),
        warnings: Vec::new(),
        found: asked.find.unwrap_or_default(),
        sound_db: asked.level(),
        speakers: None,
        speakers_by: None,
        signatures: Default::default(),
        notes: Vec::new(),
    };
    let mut clips = Vec::new();
    for (track, t) in p.tracks(sheet_id).iter().enumerate() {
        if !heard.contains(&t.id) {
            continue;
        }
        for (layer, at, from, to) in vidcut_project::layers::showing(t) {
            let c = t.row(layer).expect("a layer of the track").at(at);
            let Some(sound) = &c.audio else {
                continue;
            };
            if !c.enabled || sound.muted || to <= a || from >= b {
                continue;
            }
            if c.is_block() {
                speech.warnings.push(format!(
                    "{}: a compound clip's sound is heard only in the mix (hear: mix)",
                    c.id
                ));
                continue;
            }
            let m = p.clip_media(c).ok_or_else(|| {
                Error::not_found(format!("no media {}", c.media().unwrap_or_default()))
            })?;
            clips.push((track, c, m, sound.stream, (from, to)));
        }
    }
    let mut files: Vec<(&Media, u32)> = Vec::new();
    for &(_, _, m, stream, _) in &clips {
        if !files.iter().any(|(f, s)| f.id == m.id && *s == stream) {
            files.push((m, stream));
        }
    }
    let mut kept: Vec<Option<Arc<Speech>>> = files
        .iter()
        .map(|(m, s)| match use_kept {
            Reuse::Any => Ok(transcripts::read(env, m, *s)?.map(|c| c.speech)),
            _ => transcripts::made(env, m, *s, asked),
        })
        .collect::<Result<_>>()?;
    if use_kept == Reuse::Any
        && let Some(i) = kept.iter().position(Option::is_none)
        && !(asked.model_file.is_none() && asked.model.times_words())
    {
        return Err(Error::invalid(format!(
            "{} has no transcript yet, and hear: transcript transcribes it with a model that \
             times each word: parakeet-ultra, xai or google, without a model_file",
            files[i].0.name
        )));
    }
    if use_kept != Reuse::Made && kept.iter().any(Option::is_none) {
        if use_kept == Reuse::MadeOrHeard && asked.model.paid() && asked.speakers {
            kept.iter_mut().for_each(|k| *k = None);
        }
        let missing: Vec<usize> = (0..files.len()).filter(|&i| kept[i].is_none()).collect();
        let channels = missing
            .iter()
            .map(|&i| {
                transcript::channels_of(asked.model, asked.xai.as_ref(), files[i].0, files[i].1)
                    .map_err(Error::invalid)
            })
            .collect::<Result<Vec<_>>>()?;
        let sent: Vec<(f64, u16)> = missing
            .iter()
            .zip(&channels)
            .map(|(&i, &c)| (sound_secs(files[i].0, files[i].1), c))
            .collect();
        upload_check(asked, &sent, &file_count(missing.len()))?;
        let plans = missing
            .iter()
            .zip(&channels)
            .map(|(&i, &c)| media_sound_plan(p, files[i].0, files[i].1, c))
            .collect::<Result<Vec<_>>>()?;
        let asking: Vec<_> = missing
            .iter()
            .zip(&plans)
            .map(|(&i, plan)| (files[i].0, files[i].1, plan))
            .collect();
        for (&i, s) in missing.iter().zip(env.transcribe_files(&asking, asked)?) {
            kept[i] = Some(s);
        }
    }
    if asked.speakers
        && let Some(sp) = speakers_out.as_deref_mut()
    {
        let targets: std::collections::BTreeSet<String> =
            files.iter().map(|(m, _)| m.id.clone()).collect();
        let opts = MatchOptions {
            target: Some(&targets),
            threshold: vidcut_project::voices::MATCH_THRESHOLD,
            known: true,
            clips: true,
            replace: false,
            download: asked.download,
        };
        if let Err(e) = match_project_voices(p, sp, env, &opts) {
            speech
                .warnings
                .push(format!("voice matching skipped: {}", e.message));
        }
    }
    let resolved_speakers = speakers_out.as_deref().unwrap_or(&p.speakers);
    let mut media = Vec::new();
    let mut devices: Vec<String> = Vec::new();
    let mut models: Vec<String> = Vec::new();
    let mut tellers: Vec<String> = Vec::new();
    for ((m, stream), s) in files.iter().zip(&kept) {
        let Some(s) = s else { continue };
        if !s.device.is_empty() && !devices.contains(&s.device) {
            devices.push(s.device.clone());
        }
        if !models.contains(&s.model) {
            models.push(s.model.clone());
        }
        if let Some(by) = &s.speakers_by
            && !tellers.contains(by)
        {
            tellers.push(by.clone());
        }
        speech.pieces += s.pieces;
        speech.longest_piece = speech.longest_piece.max(s.longest_piece);
        speech
            .warnings
            .extend(s.warnings.iter().map(|w| format!("{}: {w}", m.name)));
        for n in &s.notes {
            if !speech.notes.contains(n) {
                speech.notes.push(n.clone());
            }
        }
        let mut entry = json!({
            "media": m.id,
            "stream": stream,
            "model": s.model,
            "device": s.device,
            "language": s.language,
            "words": transcript::spoken(s).map_or(0, |w| w.len()),
        });
        if let Some(by) = &s.speakers_by {
            entry["speakers_by"] = json!(by);
        }
        media.push(entry);
    }
    let mut placed = Vec::new();
    for (track, c, m, stream, (from, to)) in clips {
        let at = files.iter().position(|(f, s)| f.id == m.id && *s == stream);
        let Some(said) = at.and_then(|i| kept[i].as_ref()) else {
            continue;
        };
        let timed = transcript::spoken(said).map_err(Error::invalid)?;
        let (_, origin) = vidcut_plan::render::media_origin(p, c.media().unwrap_or_default())?;
        let spans = Span::of_clip(c, origin, fps);
        let words = spans
            .iter()
            .flat_map(|span| analysis::words_between(span, (from, to), &timed, m.skipped()));
        for (i, start, end) in words {
            let middle = (start + end) / 2;
            if (a..b).contains(&middle) {
                let w = &timed[i];
                let person = resolved_speakers.word(&m.id, stream, said.speakers.as_deref(), w);
                placed.push(Placed {
                    track,
                    clip: c.id,
                    start,
                    end,
                    word: w.clone(),
                    language: said.language.clone(),
                    person,
                });
            }
        }
    }
    speech.device = devices.join(", ");
    if use_kept == Reuse::Any {
        speech.model = models.join(", ");
    }
    speech.speakers_by = (!tellers.is_empty()).then(|| tellers.join(", "));
    let chosen = first_heard(placed);
    if speech.language.is_none() {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for w in &chosen {
            if let Some(l) = &w.language {
                *counts.entry(l).or_default() += 1;
            }
        }
        speech.language = counts
            .into_iter()
            .max_by_key(|(l, n)| (*n, *l))
            .map(|(l, _)| l.to_string());
    }
    let rate = fps.as_f64();
    let mut people: Vec<String> = Vec::new();
    let words: Vec<transcript::Word> = chosen
        .iter()
        .enumerate()
        .map(|(i, w)| transcript::Word {
            start: (w.start - a) as f64 / rate,
            end: (w.end - a) as f64 / rate,
            text: w.word.text.clone(),
            joined: w.word.joined && i > 0 && chosen[i - 1].clip == w.clip,
            speaker: w.person.as_ref().map(|k| {
                let n = people.iter().position(|o| o == k).unwrap_or_else(|| {
                    people.push(k.clone());
                    people.len() - 1
                });
                n as u32 + 1
            }),
        })
        .collect();
    if !people.is_empty() {
        speech.speakers = Some("timeline".into());
    }
    if let Some((start, end)) = words
        .first()
        .zip(words.last())
        .map(|(f, l)| (f.start, l.end))
    {
        speech.said.push(transcript::Said {
            start,
            end,
            text: String::new(),
            words,
            speech: Vec::new(),
        });
    }
    Ok((speech, media, people))
}

pub(super) fn first_heard(mut placed: Vec<Placed>) -> Vec<Placed> {
    placed.sort_by_key(|w| (w.track, w.start));
    let mut chosen: Vec<Placed> = Vec::new();
    for track in placed.chunk_by(|x, y| x.track == y.track) {
        let longest = chosen.iter().map(|k| k.end - k.start).max().unwrap_or(0);
        let fresh: Vec<Placed> = track
            .iter()
            .filter(|w| {
                let before = chosen.partition_point(|k| k.start < w.end);
                !chosen[..before]
                    .iter()
                    .rev()
                    .take_while(|k| k.start + longest > w.start)
                    .any(|k| k.end > w.start && transcript::same_word(&k.word.text, &w.word.text))
            })
            .cloned()
            .collect();
        chosen.extend(fresh);
        chosen.sort_by_key(|w| w.start);
    }
    chosen
}

pub(super) fn media_sound_plan(
    p: &Project,
    m: &Media,
    stream: u32,
    channels: u16,
) -> Result<RenderPlan> {
    let mut q = p.clone();
    q.settings.sample_rate = transcript::RATE;
    q.settings.channels = channels;
    let (mut plan, _) = vidcut_plan::render::tape(&q, std::slice::from_ref(&m.id))?;
    for piece in plan.audio.iter_mut().flatten() {
        if let AudioPiece::Source {
            from: SoundSource::File(f),
            ..
        } = piece
        {
            f.stream = stream;
        }
    }
    Ok(plan)
}

pub(super) const QUIET_REACH: f64 = 0.12;

pub(super) fn quiet_edges(
    p: &Project,
    sheet_id: &SheetId,
    env: &dyn Env,
    spans: &[(i64, i64)],
) -> Result<Vec<(i64, i64)>> {
    let fps = p.fps();
    let reach = ((fps.as_f64() * QUIET_REACH).round() as i64).max(1);
    let solo = p.any_solo(sheet_id);
    let heard: Vec<String> = (p.tracks(sheet_id).iter())
        .filter(|t| p.audible(*t, solo))
        .map(|t| t.id.clone())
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
        let (id, stream) = (&sound.file.media, sound.file.stream);
        let m = p
            .media(id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        if let Some(chosen) = transcripts::read(env, m, stream)?
            && let Ok(timed) = transcript::spoken(&chosen.speech)
        {
            let words = analysis::words_in(&span, &timed, m.skipped());
            known.extend(words.into_iter().map(|(_, a, b)| (a, b)));
        }
        sounds.push((span, env.audio_levels(m, stream)?, sound));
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

pub(super) fn filler_language(asked: &Option<String>, speech: &Speech) -> Option<String> {
    asked.clone().or_else(|| speech.language.clone())
}

pub(super) fn filler_words(
    p: &Project,
    env: &dyn Env,
    language: Option<&str>,
) -> (Vec<String>, &'static str) {
    let Some(language) = language.and_then(|l| l.split('-').next()) else {
        return (Vec::new(), "built_in");
    };
    if let Some(words) = p.settings.fillers.get(language) {
        return (words.clone(), "project");
    }
    if let Some(words) = env.fillers(language) {
        return (words, "preferences");
    }
    (transcript::built_in_fillers(language), "built_in")
}

pub(super) fn word_json(w: &transcript::Word, start: i64, end: i64, fillers: &[String]) -> Value {
    let mut v = json!({ "text": w.text, "start": start, "end": end, "joined": w.joined });
    if transcript::is_filler(&w.text, fillers) {
        v["filler"] = json!(true);
    }
    v
}

pub(super) fn transcript_json(stream: u32, s: &Speech) -> Value {
    let mut v = json!({
        "stream": stream,
        "model": s.model,
        "language": s.language,
        "timing": s.timing,
        "find": s.found,
        "words": s.said.iter().map(|x| transcript::words(x).len()).sum::<usize>(),
    });
    if let Some(by) = &s.speakers_by {
        v["speakers_by"] = json!(by);
    }
    v
}

pub(super) fn pool_item<'a>(p: &'a Project, media: &str) -> Result<&'a Media> {
    p.pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))
}

pub(super) fn pool_item_mut<'a>(p: &'a mut Project, media: &str) -> Result<&'a mut Media> {
    p.media
        .iter_mut()
        .find(|m| m.id == media && !m.removed)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))
}

pub(super) fn known_transcript<'a>(
    kept: &'a [transcripts::Kept],
    media: &str,
    key: &str,
) -> Result<&'a transcripts::Kept> {
    kept.iter().find(|k| k.key == key).ok_or_else(|| {
        Error::not_found(format!(
            "{media} has no transcript {key}: media.transcripts.list lists them"
        ))
    })
}

pub(super) fn kept_json(stream: u32, kept: &[transcripts::Kept], main: &str) -> Vec<Value> {
    kept.iter()
        .map(|k| {
            let mut v = transcript_json(stream, &k.speech);
            v["key"] = json!(k.key);
            v["label"] = json!(transcripts::label(&k.speech));
            v["made"] = json!(k.made);
            v["main"] = json!(k.key == main);
            v
        })
        .collect()
}

pub(super) fn differences_json(
    words: &[transcript::Word],
    kept: &[transcripts::Kept],
    placed: &[(usize, i64, i64)],
) -> Vec<Value> {
    let at: HashMap<usize, usize> = placed
        .iter()
        .enumerate()
        .map(|(k, &(i, _, _))| (i, k))
        .collect();
    let others: Vec<&transcripts::Kept> = kept.iter().collect();
    transcripts::differences(words, &others)
        .into_iter()
        .filter_map(|d| {
            let (first, last) = (at.get(&d.first)?, at.get(&d.last)?);
            let options: Vec<Value> = d
                .options
                .iter()
                .map(|o| json!({ "transcripts": o.keys, "text": transcripts::text(&o.words) }))
                .collect();
            Some(json!({
                "words": [first, last],
                "start": d.start,
                "end": d.end,
                "options": options,
            }))
        })
        .collect()
}

pub(super) enum Target<'a> {
    Media(&'a Media),
    Clip(&'a Clip),
}

impl Target<'_> {
    pub(super) fn media<'p>(&self, p: &'p Project) -> Result<&'p Media> {
        let id = match self {
            Target::Media(m) => m.id.as_str(),
            Target::Clip(c) => c.media().unwrap_or_default(),
        };
        p.media(id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))
    }

    pub(super) fn spans(&self, p: &Project) -> Result<Vec<Span>> {
        let fps = p.fps();
        Ok(match self {
            Target::Media(m) => {
                let (_, origin) = vidcut_plan::render::media_origin(p, &m.id)?;
                vec![Span {
                    pace: Default::default(),
                    start: 0,
                    end: p.clip_frames(m),
                    source_in: 0,
                    origin,
                    fps: m.rate(p.settings.fps),
                }]
            }
            Target::Clip(c) => {
                let (_, origin) =
                    vidcut_plan::render::media_origin(p, c.media().unwrap_or_default())?;
                Span::of_clip(c, origin, fps)
            }
        })
    }

    pub(super) fn tc(&self, p: &Project, f: i64) -> String {
        match self {
            Target::Media(m) => p.clip_timecode(m, f),
            Target::Clip(_) => p.timecode(f),
        }
    }

    fn length_tc(&self, p: &Project, f: i64) -> String {
        match self {
            Target::Media(m) => p.clip_timecode(m, f),
            Target::Clip(_) => p.length_timecode(f),
        }
    }

    pub(super) fn ranges(&self, p: &Project, ranges: &[(i64, i64)]) -> Vec<Value> {
        ranges
            .iter()
            .map(|&(a, b)| {
                json!({
                    "start": a, "end": b, "start_tc": self.tc(p, a), "end_tc": self.tc(p, b),
                    "duration_tc": self.length_tc(p, b - a),
                })
            })
            .collect()
    }

    pub(super) fn json(&self, p: &Project, sheet_id: &SheetId, mut extra: Value) -> Value {
        match self {
            Target::Media(m) => extra["media"] = json!(m.id),
            Target::Clip(c) => {
                extra["clip"] = json!(c.id);
                let track = p.tracks(sheet_id).iter().find(|t| t.clip(c.id).is_some());
                extra["track"] = json!(track.map(|t| t.id.clone()));
            }
        }
        extra
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Needs {
    Picture,
    Words,
    Sound,
}

pub(super) fn targets<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    media: &Option<String>,
    clips: &Option<OneOrMany<ClipRef>>,
    playhead: Option<i64>,
    needs: Needs,
) -> Result<Vec<Target<'a>>> {
    let takes = |c: &Clip| !c.is_block() || (needs == Needs::Sound && c.audio.is_some());
    match (media, clips) {
        (Some(_), Some(_)) => Err(Error::usage("give `media` or `clips`, not both")),
        (Some(id), None) => {
            let m = p
                .pooled(id)
                .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
            Ok(vec![Target::Media(m)])
        }
        (None, Some(refs)) => {
            let ids = resolve_clips(p, sheet_id, &refs.to_vec(), playhead)?;
            match needs {
                Needs::Picture => ids,
                Needs::Words | Needs::Sound => lookup::linked::sounds(p, sheet_id, &ids),
            }
        }
        .iter()
        .map(|id| {
            let c = p.clip(sheet_id, *id).expect("resolved");
            if !takes(c) {
                return Err(Error::invalid(format!("{id} has no media of its own")));
            }
            Ok(Target::Clip(c))
        })
        .collect(),
        (None, None) => Ok(p
            .tracks(sheet_id)
            .every_clip()
            .filter(|c| takes(c))
            .filter(|c| match needs {
                Needs::Picture => c.video,
                Needs::Words | Needs::Sound => c.audio.is_some(),
            })
            .map(Target::Clip)
            .collect()),
    }
}

pub(super) fn silence_settings(
    p: &Project,
    sheet_id: &SheetId,
    detect: Detect,
    threshold_db: f64,
    pre_head: Option<&TimeSpec>,
    post_tail: Option<&TimeSpec>,
    min: Option<&TimeSpec>,
) -> Result<SilenceSettings> {
    let frames = |t: Option<&TimeSpec>| t.map(|t| length(p, sheet_id, t)).transpose();
    let (pre, post, least) = (frames(pre_head)?, frames(post_tail)?, frames(min)?);
    if detect == Detect::Speech {
        let margin = length(p, sheet_id, &TimeSpec::Seconds(analysis::SPEECH_MARGIN))?;
        let usual = length(p, sheet_id, &TimeSpec::Seconds(analysis::SPEECH_MIN))?;
        return Ok(SilenceSettings {
            threshold_db,
            pre_head: pre.unwrap_or(margin).max(0),
            post_tail: post.unwrap_or(margin).max(0),
            min: least.unwrap_or(usual).max(1),
        });
    }
    let (levels, margins, mins) = (
        analysis::SILENCE_LEVELS,
        analysis::SILENCE_MARGINS,
        analysis::SILENCE_MINS,
    );
    if !levels.contains(&threshold_db) {
        return Err(Error::invalid(format!(
            "threshold {threshold_db} dB is outside {}..{} dB",
            levels.start(),
            levels.end()
        )));
    }
    for (name, v) in [("pre head", pre), ("post tail", post)] {
        if let Some(v) = v.filter(|v| !margins.contains(v)) {
            return Err(Error::invalid(format!(
                "{name} {v} frames is outside {}..{} frames",
                margins.start(),
                margins.end()
            )));
        }
    }
    if let Some(v) = least.filter(|v| !mins.contains(v)) {
        return Err(Error::invalid(format!(
            "minimum {v} frames is outside {}..{} frames",
            mins.start(),
            mins.end()
        )));
    }
    Ok(SilenceSettings {
        threshold_db,
        pre_head: pre.unwrap_or(0),
        post_tail: post.unwrap_or(0),
        min: least.unwrap_or(analysis::SILENCE_MIN),
    })
}

pub(super) fn speech_settings(
    p: &Project,
    sheet_id: &SheetId,
    detect: Detect,
    threshold: f64,
    min_speech: &TimeSpec,
) -> Result<Option<SpeechSettings>> {
    if detect == Detect::Level {
        return Ok(None);
    }
    if !(0.0..=1.0).contains(&threshold) {
        return Err(Error::usage("speech_threshold: a probability, 0 to 1"));
    }
    Ok(Some(SpeechSettings {
        threshold,
        min_speech: length(p, sheet_id, min_speech)?.max(0),
    }))
}

pub(super) fn given_parts(
    p: &Project,
    sheet_id: &SheetId,
    given: &[ClipPart],
    ids: &[ClipId],
    playhead: Option<i64>,
) -> Result<Vec<lookup::ClipSpans>> {
    let chosen: HashSet<ClipId> = ids.iter().copied().collect();
    let mut cuts: HashMap<ClipId, Vec<(i64, i64)>> = HashMap::new();
    for g in given {
        let id = resolve_clip(p, sheet_id, &g.clip, playhead)?;
        if !chosen.contains(&id) {
            return Err(Error::usage(format!("{id} isn't one of `clips`")));
        }
        let (a, b) = (
            resolve(p, sheet_id, &g.start, playhead)?,
            resolve(p, sheet_id, &g.end, playhead)?,
        );
        let c = p.clip(sheet_id, id).expect("resolved");
        if a >= b || a < c.start || b > c.end() {
            return Err(Error::usage(format!(
                "{a}..{b} isn't inside {id} ({}..{})",
                c.start,
                c.end()
            )));
        }
        cuts.entry(id).or_default().push((a, b));
    }
    let mut parts: Vec<lookup::ClipSpans> = Vec::new();
    for &id in ids {
        let Some(mut spans) = cuts.remove(&id) else {
            continue;
        };
        spans.sort_unstable();
        if let Some(w) = spans.windows(2).find(|w| w[1].0 < w[0].1) {
            return Err(Error::usage(format!(
                "{}..{} and {}..{} of {id} overlap",
                w[0].0, w[0].1, w[1].0, w[1].1
            )));
        }
        parts.push((id, spans));
    }
    Ok(parts)
}

pub(super) fn silent_parts(
    p: &Project,
    sheet_id: &SheetId,
    env: &dyn Env,
    target: &Target<'_>,
    settings: &SilenceSettings,
    speech: Option<&SpeechSettings>,
    download: bool,
) -> Result<Vec<(i64, i64)>> {
    let rate = p.settings.sample_rate;
    let (mix, fps, at, runs) = match target {
        Target::Media(m) if m.info.audio.is_empty() => {
            return Err(Error::invalid(format!("{} has no sound", m.id)));
        }
        Target::Media(m) => {
            let fps = m.rate(p.settings.fps);
            (sound_of_media(p, m), fps, 0, vec![(0, p.clip_frames(m))])
        }
        Target::Clip(c) if c.audio.is_none() => {
            return Err(Error::invalid(format!(
                "{} has no sound to find silence in",
                c.id
            )));
        }
        Target::Clip(c) => {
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
        let (id, stream) = (&sound.file.media, sound.file.stream);
        let m = p
            .media(id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        let measured = match speech {
            Some(_) => Measured::Speech(env.voice_activity(m, stream, download)?),
            None => Measured::Levels(env.audio_levels(m, stream)?),
        };
        heard.push((sound, measured));
    }
    let per_frame = f64::from(rate) / fps.as_f64();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (a, b) in (runs.into_iter())
        .flat_map(|run| vidcut_plan::render::quiet_parts(&heard, run, per_frame, settings, speech))
        .map(|(a, b)| (at + a, at + b))
    {
        match out.last_mut() {
            Some(last) if last.1 == a => last.1 = b,
            _ => out.push((a, b)),
        }
    }
    Ok(out)
}

pub(super) fn heard_speech(
    p: &Project,
    sheet_id: &SheetId,
    env: &dyn Env,
    heard: &[String],
    download: bool,
) -> Result<Vec<(f64, f64)>> {
    let mix = with_prepared(p, sheet_id, |p| {
        levelled_tracks(p, sheet_id, heard, (0, p.end(sheet_id)))
    })?;
    let seconds = |x: i64| x as f64 / f64::from(p.settings.sample_rate);
    let speech = vidcut_plan::render::ducking::speech_in(p, &mix, env, download)?;
    Ok((speech.into_iter())
        .map(|(a, b)| (seconds(a), seconds(b)))
        .collect())
}

#[derive(Default)]
pub(super) struct Retime<'a> {
    pub(super) track: Option<&'a str>,
    pub(super) tracks: Option<&'a [String]>,
    pub(super) words: bool,
    pub(super) hear: Option<HearFrom>,
    pub(super) language: Option<&'a String>,
    pub(super) max_offset: Option<&'a TimeSpec>,
    pub(super) download: bool,
    pub(super) find: Option<FindSpeech>,
    pub(super) sound_db: Option<f64>,
}

pub(super) fn signed(secs: f64) -> String {
    format!("{secs:+.2} s")
}

pub(super) fn unheard(track: &str, why: retime::Unlined) -> String {
    match why {
        retime::Unlined::Silent => {
            format!("no speech was heard on the timeline to line {track}'s cues up with")
        }
        retime::Unlined::Throughout => format!(
            "the timeline's speech runs from its start to its end, without a pause to line \
             {track}'s cues up with"
        ),
    }
}

pub(super) fn unclear(track: &str, lined: &retime::Lined, matched: Option<usize>) -> Error {
    let words = match matched {
        Some(n) => format!(
            "; only {n} cue(s) matched the words heard, {} needed",
            retime::MIN_ANCHORS
        ),
        None => "; `words` may match them by their words".into(),
    };
    Error::invalid(match lined {
        Err(retime::Unlined::Silent) if matched.is_none() => {
            unheard(track, retime::Unlined::Silent)
        }
        Err(why) => format!("{}. Nothing moved{words}", unheard(track, *why)),
        Ok(l) => format!(
            "the speech doesn't line up clearly with {track}'s cues: the best offset, {}, scores \
             {:.3}, and the next best, {}, {:.3}: {} times as high, where {} is needed. Nothing \
             moved{words}",
            signed(l.offset),
            l.peak,
            signed(l.rival_offset),
            l.rival,
            l.clarity.map_or("more".into(), |c| format!("{c:.2}")),
            retime::CLEAR
        ),
    })
}

pub(super) fn time_words(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    which: &[usize],
    said: &[transcript::Said],
    a: i64,
) -> (usize, usize, Vec<String>) {
    let fps = p.fps().as_f64();
    let texts: Vec<Vec<String>> = which
        .iter()
        .map(|&ci| vidcut_project::subtitles::words(&p.subtitles(sheet_id)[ti].cues[ci].text))
        .collect();
    let known = retime::word_starts(&texts, &retime::spoken(said));
    let (mut total, mut matched, mut unmatched) = (0, 0, Vec::new());
    for ((&ci, words), known) in which.iter().zip(&texts).zip(known) {
        let c = &p.subtitles(sheet_id)[ti].cues[ci];
        let hits = known.iter().flatten().count();
        total += words.len();
        matched += hits;
        if hits == 0 && !words.is_empty() {
            unmatched.push(c.id.clone());
        }
        let span = ((c.start - a) as f64 / fps, (c.end() - a) as f64 / fps);
        let weights: Vec<f64> = words
            .iter()
            .map(|w| w.chars().count() as f64 + 1.0)
            .collect();
        let starts = vidcut_project::subtitles::fill_times(&known, &weights, span.0, span.1)
            .into_iter()
            .map(|t| a + (t * fps).round() as i64 - c.start)
            .collect();
        ops::subtitles::set_words(p, sheet_id, ti, ci, starts);
    }
    (total, matched, unmatched)
}

pub(super) fn time_from_kept(
    p: &mut Project,
    sheet_id: &SheetId,
    env: &dyn Env,
    id: &str,
) -> Result<()> {
    let Some((ti, ci)) = p.find_cue(sheet_id, id) else {
        return Ok(());
    };
    let (a, b) = {
        let c = &p.subtitles(sheet_id)[ti].cues[ci];
        (c.start, c.end())
    };
    let heard = heard_tracks(p, sheet_id, None)?;
    let asked = parakeet_asked(None, false, None, None);
    let Ok((speech, _, _)) =
        clip_speech(p, sheet_id, env, (a, b), &heard, &asked, Reuse::Made, None)
    else {
        return Ok(());
    };
    if !speech.said.is_empty() {
        time_words(p, sheet_id, ti, &[ci], &speech.said, a);
    }
    Ok(())
}

pub(super) fn rounded(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

pub(super) fn errors_json(e: Option<retime::Errors>) -> Value {
    e.map_or(Value::Null, |e| {
        json!({
            "median": rounded(e.median),
            "p90": rounded(e.p90),
            "within": rounded(e.within),
        })
    })
}

pub(super) fn plan_json(plan: &retime::Plan, cues: &[(f64, f64)]) -> Value {
    let counts = plan.counts(cues);
    json!({
        "kind": plan.kind,
        "speed": plan.speed,
        "ratio": plan.ratio,
        "offset": (plan.sections.len() == 1).then(|| rounded(plan.sections[0].offset)),
        "sections": plan.sections.iter().zip(counts).map(|(s, n)| json!({
            "from": rounded(s.from),
            "offset": rounded(s.offset),
            "cues": n,
        })).collect::<Vec<_>>(),
        "snapped": plan.snapped.len(),
    })
}

pub(super) fn retime_subtitles(
    p: &mut Project,
    sheet_id: &SheetId,
    env: &dyn Env,
    r: &Retime<'_>,
) -> Result<Value> {
    let ti = match r.track {
        Some(id) => p
            .subtitle_index(sheet_id, id)
            .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))?,
        None => lookup::subtitles::shown(p, sheet_id)?,
    };
    ops::subtitles::unlocked(p, sheet_id, ti)?;
    let fps = p.fps().as_f64();
    let id = p.subtitles(sheet_id)[ti].id.clone();
    let cues: Vec<(f64, f64)> = p.subtitles(sheet_id)[ti]
        .cues
        .iter()
        .map(|c| (c.start as f64 / fps, c.end() as f64 / fps))
        .collect();
    if cues.is_empty() {
        return Err(Error::invalid(format!("{id} has no cues to re-time")));
    }
    let max = match r.max_offset {
        Some(t) => length(p, sheet_id, t)? as f64 / fps,
        None => retime::MAX_OFFSET,
    };
    if max <= 0.0 {
        return Err(Error::usage("max_offset: longer than 0"));
    }
    let heard = heard_tracks(p, sheet_id, r.tracks)?;
    let speech = heard_speech(p, sheet_id, env, &heard, r.download)?;
    let lined = retime::line_up(&speech, (0.0, p.end(sheet_id) as f64 / fps), &cues, max);
    let clear = lined.ok().filter(|l| l.clear);
    let mut warnings = Vec::new();
    let mut words = Value::Null;
    let mut chosen_errors = None;
    let plan = if r.words {
        let asked = parakeet_asked(r.language.cloned(), r.download, r.find, r.sound_db);
        let (heard, media, _) = hear_speech(
            p,
            sheet_id,
            env,
            (0, p.end(sheet_id)),
            &heard,
            &asked,
            r.hear,
        )?;
        warnings.extend(heard.warnings.iter().cloned());
        let texts: Vec<String> = p.subtitles(sheet_id)[ti]
            .cues
            .iter()
            .map(|c| vidcut_project::cue_text::plain(&c.text))
            .collect();
        let anchors = retime::anchors(&texts, &retime::spoken(&heard.said));
        let levels = retime::levels(&cues, &anchors);
        let matched: HashSet<usize> = anchors.iter().map(|a| a.cue).collect();
        let checked = lined
            .ok()
            .and_then(|l| retime::errors(&retime::Plan::lined(&l, &cues), &cues, &anchors));
        let enough = anchors.len() >= retime::MIN_ANCHORS;
        let chosen = levels
            .iter()
            .position(|l| l.fits)
            .unwrap_or(levels.len().saturating_sub(1));
        words = json!({
            "media": media,
            "model": heard.model,
            "device": device_json(&heard),
            "language": heard.language,
            "matched": anchors.len(),
            "unmatched": p.subtitles(sheet_id)[ti].cues.iter().enumerate()
                .filter(|(i, _)| !matched.contains(i))
                .map(|(_, c)| c.id.clone())
                .collect::<Vec<_>>(),
            "speech_errors": errors_json(checked),
            "levels": levels.iter().map(|l| {
                let mut v = plan_json(&l.plan, &cues);
                v["errors"] = errors_json(Some(l.errors));
                v["fits"] = json!(l.fits);
                v
            }).collect::<Vec<_>>(),
        });
        match (enough, clear) {
            (true, _) => {
                if let Err(why) = lined {
                    warnings.push(format!(
                        "{}: the words alone placed them",
                        unheard(&id, why)
                    ));
                }
                chosen_errors = Some(levels[chosen].errors);
                levels[chosen].plan.clone()
            }
            (false, Some(l)) => {
                warnings.push(format!(
                    "only {} cue(s) matched the words heard, too few to check the speech's offset",
                    anchors.len()
                ));
                retime::Plan::lined(&l, &cues)
            }
            (false, None) => return Err(unclear(&id, &lined, Some(anchors.len()))),
        }
    } else {
        match clear {
            Some(l) => retime::Plan::lined(&l, &cues),
            None => return Err(unclear(&id, &lined, None)),
        }
    };
    let old: Vec<(String, i64, i64, Vec<i64>)> = p.subtitles(sheet_id)[ti]
        .cues
        .iter()
        .map(|c| (c.id.clone(), c.start, c.end(), c.times()))
        .collect();
    let (mut moved, mut cut, mut removed) = (0, 0, Vec::new());
    for (i, (cue, s0, e0, words)) in old.into_iter().enumerate() {
        let (s, e) = plan.map(i, cues[i]);
        let (s, e) = ((s * fps).round() as i64, (e * fps).round() as i64);
        if e <= 0 {
            removed.push(cue);
            continue;
        }
        if s < 0 {
            cut += 1;
        }
        let s = s.max(0);
        let e = e.max(s + 1);
        if (s, e) != (s0, e0) {
            let words = ops::subtitles::scaled_words(&words, e0 - s0, e - s);
            ops::subtitles::set_cue(p, sheet_id, &cue, None, Some(s), Some(e), None, Some(words))?;
            moved += 1;
        }
    }
    if !removed.is_empty() {
        warnings.push(format!(
            "{} cue(s) would end before the timeline starts, removed",
            removed.len()
        ));
        ops::subtitles::remove_cues(p, sheet_id, &removed)?;
    }
    if cut > 0 {
        warnings.push(format!(
            "{cut} cue(s) would start before the timeline starts, cut to its start"
        ));
    }
    let mut correction = plan_json(&plan, &cues);
    correction["errors"] = errors_json(chosen_errors);
    Ok(json!({
        "track": id,
        "cues": cues.len(),
        "heard": sounding(p, sheet_id, &heard),
        "speech": lined.ok().map(|l| json!({
            "offset": rounded(l.offset),
            "speed": l.speed,
            "ratio": l.ratio,
            "peak": rounded(l.peak),
            "rival": rounded(l.rival),
            "rival_offset": rounded(l.rival_offset),
            "clarity": l.clarity.map(rounded),
            "clear": l.clear,
            "needed": retime::CLEAR,
        })),
        "words": words,
        "correction": correction,
        "moved": moved,
        "removed": removed,
        "warnings": warnings,
    }))
}

pub(super) fn scene_cuts(
    p: &Project,
    env: &dyn Env,
    target: &Target<'_>,
    threshold: f64,
) -> Result<Vec<(i64, f32)>> {
    let m = target.media(p)?;
    if m.info.video.is_none() || matches!(target, Target::Clip(c) if !c.video) {
        return Err(Error::invalid(format!(
            "{} has no picture to find shots in",
            match target {
                Target::Media(m) => &m.id as &dyn std::fmt::Display,
                Target::Clip(c) => &c.id,
            }
        )));
    }
    let stats = env.picture_stats(m)?;
    Ok((target.spans(p)?.iter())
        .flat_map(|span| analysis::scene_cuts(span, &stats, threshold))
        .collect())
}

pub(super) struct MediaTranscribeParams<'a> {
    pub(super) media: &'a vidcut_commands::OneOrMany<String>,
    pub(super) stream: u32,
    pub(super) again: bool,
    pub(super) asked: transcript::Asked,
}

pub(super) fn run_media_transcribe(
    p: &Project,
    speakers_out: Option<&mut vidcut_project::model::Speakers>,
    env: &dyn Env,
    params: &MediaTranscribeParams<'_>,
) -> Result<Value> {
    let asked = &params.asked;
    if asked.model_file.is_none() && !asked.model.times_words() {
        return Err(Error::invalid(format!(
            "{} doesn't time each word, and Transcribe Audio keeps only words \
             with their times: use parakeet-ultra",
            serde_json::to_value(asked.model)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default()
        )));
    }
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    let mut files = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for id in params.media.to_vec() {
        let m = p
            .pooled(&id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        match m.info.audio.len() {
            0 => return Err(Error::invalid(format!("{id} has no sound"))),
            n if params.stream as usize >= n => {
                return Err(Error::invalid(format!(
                    "{id} has {n} sound stream(s), counted from 0"
                )));
            }
            _ => {}
        }
        files.push(m);
    }
    let mut heard: Vec<Option<Arc<Speech>>> = files
        .iter()
        .map(|m| match params.again {
            true => Ok(None),
            false => transcripts::made(env, m, params.stream, asked),
        })
        .collect::<Result<_>>()?;
    if asked.model.paid() && asked.speakers && heard.iter().any(Option::is_none) {
        heard.iter_mut().for_each(|h| *h = None);
    }
    let missing: Vec<usize> = (0..files.len()).filter(|&i| heard[i].is_none()).collect();
    if !missing.is_empty() {
        let channels = missing
            .iter()
            .map(|&i| {
                transcript::channels_of(asked.model, asked.xai.as_ref(), files[i], params.stream)
                    .map_err(Error::invalid)
            })
            .collect::<Result<Vec<_>>>()?;
        let sent: Vec<(f64, u16)> = missing
            .iter()
            .zip(&channels)
            .map(|(&i, &c)| (sound_secs(files[i], params.stream), c))
            .collect();
        upload_check(asked, &sent, &file_count(missing.len()))?;
        let plans = missing
            .iter()
            .zip(&channels)
            .map(|(&i, &c)| media_sound_plan(p, files[i], params.stream, c))
            .collect::<Result<Vec<_>>>()?;
        let asking: Vec<_> = missing
            .iter()
            .zip(&plans)
            .map(|(&i, plan)| (files[i], params.stream, plan))
            .collect();
        for (&i, s) in missing.iter().zip(env.transcribe_files(&asking, asked)?) {
            heard[i] = Some(s);
        }
    }
    for (m, speech) in files.iter().zip(&heard) {
        let Some(speech) = speech else { continue };
        let id = &m.id;
        let mut v = transcript_json(params.stream, speech);
        v["media"] = json!(id);
        v["device"] = json!(speech.device);
        v["warnings"] = json!(speech.warnings);
        warnings.extend(speech.warnings.iter().map(|w| format!("{}: {w}", m.name)));
        for n in &speech.notes {
            if !notes.contains(n) {
                notes.push(n.clone());
            }
        }
        out.push(v);
    }
    let mut matched_known = None;
    let mut matched_clips = None;
    if asked.speakers
        && let Some(sp) = speakers_out
    {
        let targets: std::collections::BTreeSet<String> =
            files.iter().map(|m| m.id.clone()).collect();
        let opts = MatchOptions {
            target: Some(&targets),
            threshold: vidcut_project::voices::MATCH_THRESHOLD,
            known: true,
            clips: true,
            replace: false,
            download: asked.download,
        };
        match match_project_voices(p, sp, env, &opts) {
            Ok((report, _)) => {
                matched_known = Some(report.known);
                matched_clips = Some(report.matched);
            }
            Err(e) => warnings.push(format!("voice matching skipped: {}", e.message)),
        }
    }
    let mut answer = json!({ "media": out, "warnings": warnings, "notes": notes });
    if let Some(known) = matched_known {
        answer["matched_known"] = json!(known);
    }
    if let Some(clips) = matched_clips {
        answer["matched_clips"] = json!(clips);
    }
    Ok(answer)
}

pub(super) struct MatchOptions<'a> {
    pub(super) target: Option<&'a std::collections::BTreeSet<String>>,
    pub(super) threshold: f32,
    pub(super) known: bool,
    pub(super) clips: bool,
    pub(super) replace: bool,
    pub(super) download: bool,
}

pub(super) fn signatures_of_speech(
    p: &Project,
    env: &dyn Env,
    m: &Media,
    stream: u32,
    speech: &Speech,
    download: bool,
) -> Result<std::collections::BTreeMap<u32, vidcut_project::voices::Signature>> {
    if !speech.signatures.is_empty()
        && speech
            .signatures
            .values()
            .all(|s| s.model == vidcut_project::voices::MODEL)
    {
        return Ok(speech.signatures.clone());
    }
    let plan = media_sound_plan(p, m, stream, 1)?;
    env.voice_signatures(m, stream, &plan, speech, download)
}

pub(super) fn match_project_voices(
    p: &Project,
    speakers: &mut vidcut_project::model::Speakers,
    env: &dyn Env,
    opts: &MatchOptions<'_>,
) -> Result<(vidcut_project::voices::MatchReport, usize)> {
    let mut clips: Vec<vidcut_project::voices::ClipVoice> = Vec::new();
    for m in &p.media {
        for a in &m.info.audio {
            let Some(chosen) = transcripts::read(env, m, a.index)? else {
                continue;
            };
            let speech = &chosen.speech;
            let Some(run) = &speech.speakers else {
                continue;
            };
            let need_compute = opts.target.is_none_or(|t| t.contains(&m.id)) || opts.clips;
            let sigs = if !speech.signatures.is_empty()
                && speech
                    .signatures
                    .values()
                    .all(|s| s.model == vidcut_project::voices::MODEL)
            {
                speech.signatures.clone()
            } else if need_compute {
                let plan = media_sound_plan(p, m, a.index, 1)?;
                env.voice_signatures(m, a.index, &plan, speech, opts.download)?
            } else {
                continue;
            };
            for (speaker, signature) in sigs {
                clips.push(vidcut_project::voices::ClipVoice {
                    media: m.id.clone(),
                    stream: a.index,
                    speaker,
                    run: run.clone(),
                    signature,
                });
            }
        }
    }
    let signed = clips.len();
    let library = if opts.known {
        env.known_voices()?
    } else {
        Default::default()
    };
    let report = vidcut_project::voices::match_speakers(
        speakers,
        &clips,
        opts.target,
        &library,
        vidcut_project::voices::MatchConfig {
            threshold: opts.threshold,
            known: opts.known,
            clips: opts.clips,
            replace: opts.replace,
        },
    );
    Ok((report, signed))
}

pub(super) fn relink_cues(
    p: &mut Project,
    sheet_id: &SheetId,
    relinked: &[(String, String)],
) -> usize {
    let mut cues = 0;
    let Ok(tracks) = p.subtitles_mut(sheet_id) else {
        return 0;
    };
    for (old_person, new_person) in relinked {
        for t in tracks.iter_mut().filter(|t| !t.locked) {
            for c in t
                .cues
                .iter_mut()
                .filter(|c| c.speaker.as_deref() == Some(old_person.as_str()))
            {
                c.speaker = Some(new_person.clone());
                cues += 1;
            }
        }
    }
    cues
}

pub fn known_voice_json(v: &vidcut_project::voices::KnownVoice) -> Value {
    json!({
        "id": v.id,
        "name": v.name,
        "color": v.color,
        "model": v.model,
        "samples": v.samples.len(),
        "secs": (v.total_secs() * 10.0).round() / 10.0,
    })
}
