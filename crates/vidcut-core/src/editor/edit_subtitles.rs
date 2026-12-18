use std::sync::Arc;
use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use crate::transcripts;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    EditCommand, MediaCommand, ProjectCommand, Request, SoundCommand, SubtitlesCommand,
    TimelineCommand,
};
use vidcut_edit::ops::{self};
use vidcut_project::model::{CueId, Project, SubtitleTrack};
use vidcut_project::speech::HearFrom;
use vidcut_project::transcript::{self};

use super::edit::{Pass, batch};
use super::import::*;
use super::resolve::*;
use super::speech::*;
use super::*;
use vidcut_project::lookup;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut vidcut_project::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let mut matched = true;
    let out = (|| -> Result<Value> {
        Ok(match request {
            Request::Subtitles(SubtitlesCommand::SubtitlesSet(vidcut_commands::SubtitlesSet {
                cue,
                text,
                start,
                end,
                place,
                words,
                speaker,
                color,
                style,
            })) => {
                let id = resolve_cue(p, sheet_id, cue, playhead)?;
                let start = start
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                let end = end
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                let how = ops::subtitles::set_cue(
                    p,
                    sheet_id,
                    id,
                    text.as_deref(),
                    start,
                    end,
                    *place,
                    words.clone(),
                )?;
                if how == ops::subtitles::Words::Spread {
                    time_from_kept(p, sheet_id, env, id)?;
                }
                ops::subtitles::set_who(p, sheet_id, id, speaker.as_deref(), color.as_deref())?;
                if let Some(style) = style {
                    ops::subtitles::set_style(p, sheet_id, id, style.clone())?;
                }
                Value::Null
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesSetWord { cue, word, style }) => {
                let id = resolve_cue(p, sheet_id, cue, playhead)?;
                ops::subtitles::set_word_style(p, sheet_id, id, *word, style.clone())?;
                Value::Null
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesMatchSpeaker { cue }) => {
                let id = resolve_cue(p, sheet_id, cue, playhead)?;
                json!({ "cues": ops::subtitles::match_speaker(p, sheet_id, id)? })
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesMove {
                cues,
                by,
                to,
                track,
            }) => {
                let ids = resolve_cues(p, sheet_id, &cues.to_vec(), playhead)?;
                let by = by.as_ref().map(|d| length(p, sheet_id, d)).transpose()?;
                let to = to
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                let dest = track
                    .as_ref()
                    .map(|t| resolve_subtitle_track(p, sheet_id, t))
                    .transpose()?;
                ops::subtitles::move_cues(p, sheet_id, &ids, by, to, dest)?;
                Value::Null
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesRemove { cues }) => {
                let ids = resolve_cues(p, sheet_id, &cues.to_vec(), playhead)?;
                ops::subtitles::remove_cues(p, sheet_id, &ids)?;
                Value::Null
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesSplit { cue, at }) => {
                let id = resolve_cue(p, sheet_id, cue, playhead)?;
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                json!({ "cue": ops::subtitles::split_cue(p, sheet_id, id, at)? })
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesJoin { cues }) => {
                let ids = resolve_cues(p, sheet_id, &cues.to_vec(), playhead)?;
                json!({ "cue": ops::subtitles::join_cues(p, sheet_id, &ids)? })
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesImport(
                vidcut_commands::SubtitlesImport {
                    path,
                    media,
                    track,
                    at,
                    timecode,
                    time_base,
                },
            )) => {
                let path = match (path, media) {
                    (Some(path), None) => path.clone(),
                    (None, Some(id)) => {
                        let m = pool_item(p, *id)?;
                        if m.subtitles.is_none() {
                            return Err(Error::invalid(format!("{id} isn't a subtitle file")));
                        }
                        m.path.clone()
                    }
                    _ => return Err(Error::usage("name the subtitle file: path or media")),
                };
                let bytes = env.read_file(&path)?;
                let (read, format, encoding) = vidcut_project::subtitles::parse(&bytes, &path)?;
                let at = at
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                let mut warnings = read.warnings.clone();
                let slot = track
                    .as_ref()
                    .map(|t| resolve_subtitle_slot(p, sheet_id, t))
                    .transpose()?;
                let placed =
                    ops::subtitles::import(p, sheet_id, read, slot, at, *timecode, *time_base)?;
                if placed.before_start > 0 {
                    warnings.push(format!(
                        "{} cue(s) start before the timeline starts, left out",
                        placed.before_start
                    ));
                }
                let fps = p.fps().as_f64();
                let mut v = json!({
                    "track": placed.track,
                    "cues": placed.cues,
                    "placed": placed.placed,
                    "format": format,
                    "encoding": encoding.name(),
                    "time_base": placed.time_base,
                    "time_base_why": placed.why,
                    "moved_by": format!("{:+.3}s", 0.0 - placed.offset as f64 / fps),
                    "moved_by_frames": -placed.offset,
                    "warnings": warnings,
                });
                if at.is_none()
                    && let Some(end) = placed.end
                {
                    v["playhead"] = json!(end);
                }
                v
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesTranscribe(
                vidcut_commands::SubtitlesTranscribe {
                    range,
                    tracks,
                    track,
                    look,
                    chars,
                    lines,
                    gap,
                    hear,
                    speech,
                },
            )) => {
                let looked = look
                    .as_deref()
                    .map(|l| {
                        vidcut_edit::ops::looks::subtitle_look(
                            env.looks(vidcut_settings::looks::LookKind::Subtitles),
                            l,
                        )
                    })
                    .transpose()?;
                let chars = &chars
                    .or(looked.as_ref().and_then(|l| l.chars))
                    .unwrap_or(42);
                let lines = &lines.or(looked.as_ref().and_then(|l| l.lines)).unwrap_or(1);
                let style = looked.map(|l| l.style);
                if !(1..=60).contains(chars) {
                    return Err(Error::usage("chars: 1 to 60 characters per line"));
                }
                if !(1..=2).contains(lines) {
                    return Err(Error::usage("lines: 1 or 2"));
                }
                if *gap > 10 {
                    return Err(Error::usage("gap: 0 to 10 frames"));
                }
                let (a, b) = transcribed_range(p, sheet_id, range.as_ref(), playhead)?;
                let heard = heard_tracks(p, sheet_id, tracks.as_deref())?;
                let asked = speech.to_asked();
                let part = a > 0 || b < p.end(sheet_id);
                let from = match hear {
                    None if part => HearFrom::Mix,
                    _ => hearing(*hear, &asked)?,
                };
                let (speech, media, people) = match from {
                    HearFrom::Media | HearFrom::Transcript => {
                        let mut sp = p.speakers.clone();
                        let (s, media, people) = clip_speech(
                            p,
                            sheet_id,
                            env,
                            (a, b),
                            &heard,
                            &asked,
                            reuse(from),
                            asked.speakers.then_some(&mut sp),
                        )?;
                        if asked.speakers {
                            p.speakers = sp;
                        }
                        (Arc::new(s), json!(media), people)
                    }
                    HearFrom::Mix => {
                        upload_check(&asked, &[((b - a) as f64 / p.fps().as_f64(), 1)], "The mix")?;
                        let s = env.transcribe(&sound_plan(p, sheet_id, a, b, &heard)?, &asked)?;
                        let people = match &s.speakers {
                            Some(run) => {
                                let count = transcript::speaker_count(&s.said);
                                let mut names: Vec<String> = (1..=count)
                                    .map(|n| vidcut_project::speakers::heard_person(run, n))
                                    .collect();
                                if !s.signatures.is_empty()
                                    && let Ok(lib) = env.known_voices()
                                {
                                    let known: Vec<_> = lib
                                        .voices
                                        .iter()
                                        .filter_map(|kv| Some((kv, kv.centroid()?)))
                                        .collect();
                                    let signed: Vec<(u32, &vidcut_project::voices::Signature)> =
                                        s.signatures.iter().map(|(&n, sig)| (n, sig)).collect();
                                    if !known.is_empty() && !signed.is_empty() {
                                        let mut scores =
                                            vec![vec![0.0f32; known.len()]; signed.len()];
                                        for (r, (_, sig)) in signed.iter().enumerate() {
                                            for (c, (kv, vec)) in known.iter().enumerate() {
                                                if sig.model == kv.model {
                                                    scores[r][c] = vidcut_project::voices::cosine(
                                                        &sig.vector,
                                                        vec,
                                                    );
                                                }
                                            }
                                        }
                                        for (r, c, _) in vidcut_project::voices::best_assignment(
                                            &scores,
                                            vidcut_project::voices::MATCH_THRESHOLD,
                                        ) {
                                            let spk = signed[r].0 as usize;
                                            let kv = known[c].0;
                                            let person = p
                                                .speakers
                                                .names
                                                .iter()
                                                .find(|(_, n)| n.eq_ignore_ascii_case(&kv.name))
                                                .map(|(k, _)| k.clone())
                                                .unwrap_or_else(|| {
                                                    vidcut_project::voices::known_person(&kv.id)
                                                });
                                            p.speakers
                                                .names
                                                .entry(person.clone())
                                                .or_insert_with(|| kv.name.clone());
                                            if let Some(color) = &kv.color {
                                                p.speakers
                                                    .colors
                                                    .entry(person.clone())
                                                    .or_insert_with(|| color.clone());
                                            }
                                            if let Some(slot) =
                                                spk.checked_sub(1).and_then(|i| names.get_mut(i))
                                            {
                                                *slot = person;
                                            }
                                        }
                                    }
                                }
                                names
                            }
                            None => Vec::new(),
                        };
                        (s, Value::Null, people)
                    }
                };
                let made = transcript::cues(
                    &speech.said,
                    p.fps(),
                    transcript::Layout {
                        chars: *chars as usize,
                        lines: *lines as usize,
                        gap: i64::from(*gap),
                    },
                );
                let mut warnings = speech.warnings.clone();
                let made: Vec<_> = made.into_iter().filter(|m| a + m.start < b).collect();
                let mut ids = Vec::new();
                let mut on = None;
                if made.is_empty() {
                    warnings.push("no speech found".into());
                } else {
                    let ti = match track {
                        Some(t) => {
                            let slot = resolve_subtitle_slot(p, sheet_id, t)?;
                            ops::subtitles::target(p, sheet_id, Some(slot))?
                        }
                        None if look.is_some() || p.subtitles(sheet_id).is_empty() => {
                            ops::subtitles::add_shown_track(p, sheet_id, None)?
                        }
                        None => p.subtitles(sheet_id).len() - 1,
                    };
                    if let Some(s) = style {
                        ops::subtitles::unlocked(p, sheet_id, ti)?;
                        p.subtitles_mut(sheet_id)?[ti].style = s;
                    }
                    if p.subtitles(sheet_id)[ti].language.is_none() {
                        p.subtitles_mut(sheet_id)?[ti].language = speech.language.clone();
                    }
                    for m in &made {
                        let (start, end) = (a + m.start, (a + m.end).min(b));
                        let id = ops::subtitles::add_cue(
                            p,
                            sheet_id,
                            ti,
                            start,
                            Some(end.max(start + 1)),
                            None,
                            &m.text,
                            None,
                            m.words.clone(),
                        )?;
                        let who = m.speaker.and_then(|n| people.get(n as usize - 1));
                        ops::subtitles::set_who(p, sheet_id, id, who.map(String::as_str), None)?;
                        ids.push(id);
                    }
                    on = Some(SubtitleTrack::place(ti));
                }
                let mut v = json!({
                    "track": on,
                    "cues": ids,
                    "from": a, "to": b,
                    "heard": sounding(p, sheet_id, &heard),
                    "hear": from,
                    "media": media,
                    "model": speech.model,
                    "device": device_json(&speech),
                    "language": speech.language,
                    "timing": speech.timing,
                    "find": speech.found,
                    "pieces": speech.pieces,
                    "longest_piece": speech.longest_piece,
                    "warnings": warnings,
                    "notes": speech.notes,
                });
                if let Some(by) = &speech.speakers_by {
                    v["speakers_by"] = json!(by);
                }
                v
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesTimeWords(
                vidcut_commands::SubtitlesTimeWords {
                    track,
                    cues,
                    range,
                    tracks,
                    hear,
                    language,
                    download,
                    find,
                    sound_db,
                },
            )) => {
                let named = match cues {
                    Some(c) => {
                        let ids = resolve_cues(p, sheet_id, &c.to_vec(), playhead)?;
                        if ids.is_empty() {
                            return Err(Error::usage("cues: name at least one cue"));
                        }
                        Some(ids)
                    }
                    None => None,
                };
                let ti = match (track, &named) {
                    (Some(id), Some(ids)) => {
                        let ti = resolve_subtitle_index(p, sheet_id, id)?;
                        let at = lookup::subtitles::places(p, sheet_id, ids);
                        let on = |id: &&CueId| at.get(id).is_some_and(|x| x.0 == ti);
                        if let Some(other) = ids.iter().find(|id| !on(id)) {
                            return Err(Error::invalid(format!(
                                "{other} is not on {}",
                                SubtitleTrack::place(ti)
                            )));
                        }
                        ti
                    }
                    (Some(id), None) => resolve_subtitle_index(p, sheet_id, id)?,
                    (None, Some(ids)) => {
                        let at = lookup::subtitles::places(p, sheet_id, ids);
                        let on = |id: &CueId| at.get(id).map(|x| x.0);
                        let first = on(&ids[0])
                            .ok_or_else(|| Error::not_found(format!("no cue {}", ids[0])))?;
                        if ids.iter().any(|id| on(id) != Some(first)) {
                            return Err(Error::invalid("the cues to time are on different tracks"));
                        }
                        first
                    }
                    (None, None) => lookup::subtitles::shown(p, sheet_id)?,
                };
                ops::subtitles::unlocked(p, sheet_id, ti)?;
                let span = match (range.as_ref(), named.is_some()) {
                    (Some(r), _) => Some(transcribed_range(p, sheet_id, Some(r), playhead)?),
                    (None, false) => Some(transcribed_range(p, sheet_id, None, playhead)?),
                    (None, true) => None,
                };
                let which: Vec<usize> = p.subtitles(sheet_id)[ti]
                    .cues
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| span.is_none_or(|(a, b)| c.start < b && c.end() > a))
                    .filter(|(_, c)| named.as_ref().is_none_or(|n| n.contains(&c.id)))
                    .map(|(i, _)| i)
                    .collect();
                if which.is_empty() {
                    return Err(Error::invalid(format!(
                        "{} has no cues there to time",
                        SubtitleTrack::place(ti)
                    )));
                }
                let (a, b) = which.iter().fold((i64::MAX, i64::MIN), |(lo, hi), &i| {
                    let c = &p.subtitles(sheet_id)[ti].cues[i];
                    (lo.min(c.start), hi.max(c.end()))
                });
                let heard = heard_tracks(p, sheet_id, tracks.as_deref())?;
                let asked = parakeet_asked(language.clone(), *download, *find, *sound_db);
                let (speech, media, from) =
                    hear_speech(p, sheet_id, env, (a, b), &heard, &asked, *hear)?;
                let (words, matched, unmatched) =
                    time_words(p, sheet_id, ti, &which, &speech.said, a);
                json!({
                    "track": SubtitleTrack::place(ti),
                    "cues": which.len(),
                    "words": words,
                    "matched": matched,
                    "unmatched": unmatched,
                    "heard": sounding(p, sheet_id, &heard),
                    "hear": from,
                    "media": media,
                    "model": speech.model,
                    "device": device_json(&speech),
                    "language": speech.language,
                    "warnings": speech.warnings,
                })
            }
            Request::Edit(EditCommand::EditRippleDeleteWords {
                words,
                quiet,
                clear_marks,
                lift,
            }) => {
                if words.is_empty() {
                    return Err(Error::usage("name the words to cut"));
                }
                let mut spans = Vec::with_capacity(words.len());
                for w in words {
                    let start = resolve(p, sheet_id, &w.start, playhead)?;
                    let end = resolve(p, sheet_id, &w.end, playhead)?;
                    spans.push((start, end));
                }
                let spans = match quiet {
                    true => quiet_edges(p, sheet_id, env, &spans)?,
                    false => spans,
                };
                let removed = ops::cut_ranges(p, sheet_id, &spans, *lift)?;
                if *clear_marks {
                    p.marks_mut(sheet_id).mark_in = None;
                    p.marks_mut(sheet_id).mark_out = None;
                }
                json!({
                    "removed": removed
                        .iter()
                        .map(|(s, e)| json!({"start": s, "end": e}))
                        .collect::<Vec<_>>(),
                    "frames": removed.iter().map(|(s, e)| e - s).sum::<i64>(),
                })
            }
            Request::Subtitles(SubtitlesCommand::SubtitlesRetime(
                vidcut_commands::SubtitlesRetime {
                    track,
                    tracks,
                    words,
                    hear,
                    language,
                    max_offset,
                    download,
                    find,
                    sound_db,
                },
            )) => retime_subtitles(
                p,
                sheet_id,
                env,
                &Retime {
                    track: track.as_ref(),
                    tracks: tracks.as_deref(),
                    words: *words,
                    hear: *hear,
                    language: language.as_ref(),
                    max_offset: max_offset.as_ref(),
                    download: *download,
                    find: *find,
                    sound_db: *sound_db,
                },
            )?,
            Request::Timeline(TimelineCommand::TimelineImport(
                vidcut_commands::TimelineImport {
                    path,
                    otio,
                    mode,
                    bin,
                    name,
                    search,
                    unpack,
                    flatten,
                },
            )) => import_timeline(
                p,
                sheet_id,
                &Import {
                    path: path.as_deref(),
                    doc: otio.as_ref(),
                    mode: *mode,
                    bin: bin.as_deref().unwrap_or_default(),
                    name: name.as_deref(),
                    search,
                    unpack: unpack.as_deref(),
                    write: !dry_run,
                    flatten: *flatten,
                    adopt_rate: true,
                },
                env,
            )?,
            Request::Edit(EditCommand::EditCompound(vidcut_commands::EditCompound {
                clips,
                name,
                bin,
                start_tc,
                alone,
            })) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let start_tc = match start_tc {
                    Some(tc) => p.flat_settings().start_frames(tc)?,
                    None => 0,
                };
                let nested = ops::linked::apart(p, sheet_id, *alone, &ids, |p| {
                    ops::compound::nest(
                        p,
                        sheet_id,
                        &ids,
                        name.as_deref(),
                        bin.as_deref().unwrap_or(""),
                        start_tc,
                    )
                })?;
                json!({ "clips": nested.clips, "warnings": nested.warnings })
            }
            Request::Edit(EditCommand::EditCompoundRange {
                range,
                name,
                bin,
                start_tc,
            }) => {
                let span = marked_span(p, sheet_id, playhead, range.as_ref())?;
                let bin = bin.as_deref().unwrap_or("");
                let start_tc = match start_tc {
                    Some(tc) => p.flat_settings().start_frames(tc)?,
                    None => 0,
                };
                let nested =
                    ops::compound::nest_range(p, sheet_id, span, name.as_deref(), bin, start_tc)?;
                json!({ "clips": nested.clips, "warnings": nested.warnings })
            }
            Request::Media(MediaCommand::MediaCompound {
                range,
                name,
                bin,
                start_tc,
            }) => {
                let span = marked_span(p, sheet_id, playhead, range.as_ref())?;
                let bin = bin.as_deref().unwrap_or("");
                let start_tc = match start_tc {
                    Some(tc) => p.flat_settings().start_frames(tc)?,
                    None => 0,
                };
                let (id, warnings) =
                    ops::compound::pool_range(p, sheet_id, span, name.as_deref(), bin, start_tc)?;
                json!({ "compound": id, "warnings": warnings })
            }
            Request::Media(MediaCommand::MediaCompoundRemove { compound }) => {
                ops::compound::remove_pooled(p, *compound)?;
                json!({ "removed": compound })
            }
            Request::Edit(EditCommand::EditDecompose { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let ids = ops::compound::leads(p, sheet_id, &ids);
                let (mut made, mut warnings, mut played) = (Vec::new(), Vec::new(), Vec::new());
                let mut joined = Joined::kept(p);
                for &id in &ids {
                    if let Some(k) = p.clip(sheet_id, id).and_then(|c| p.clip_played(c.clip)) {
                        played.extend(p.compound_files(k));
                    }
                    made.extend(decompose(
                        p,
                        sheet_id,
                        id,
                        env,
                        (Lookup::default(), false),
                        &mut joined,
                        &mut warnings,
                    )?);
                }
                let at = Lookup {
                    played: &played,
                    ..Lookup::default()
                };
                fill_contents(p, sheet_id, &made, env, at, &mut joined, &mut warnings);
                json!({ "clips": made, "warnings": warnings })
            }
            Request::Project(ProjectCommand::Apply { commands, .. }) => {
                batch(p, pg, commands, env, playhead, Pass::edit(dry_run), None)?
            }
            Request::Sound(SoundCommand::SpeakersSet {
                person,
                name,
                color,
            }) => {
                let person = person.trim();
                if person.is_empty() {
                    return Err(Error::usage("name a person from speakers.list"));
                }
                match color.as_deref().map(str::trim) {
                    None => {}
                    Some("") => {
                        p.speakers.colors.remove(person);
                    }
                    Some(c) => {
                        let c = lookup::subtitles::checked_color(Some(c), "person's")?;
                        p.speakers
                            .colors
                            .insert(person.to_string(), c.unwrap_or_default());
                    }
                }
                match name.as_deref().map(str::trim) {
                    None => None,
                    Some("") => p.speakers.names.remove(person),
                    Some(n) => p.speakers.names.insert(person.to_string(), n.to_string()),
                };
                json!({
                    "person": person,
                    "name": p.speakers.name(person),
                    "color": p.speakers.colors.get(person),
                })
            }
            Request::Sound(SoundCommand::SpeakersJoin { person, into }) => {
                let (from, to) = (p.speakers.key_for(person), p.speakers.key_for(into));
                if from.is_empty() || to.is_empty() {
                    return Err(Error::usage("person and into: people from speakers.list"));
                }
                if from == to {
                    return Err(Error::invalid(format!("{from} is {to} already")));
                }
                let mut voices = Vec::new();
                for m in &p.media {
                    for a in &m.info.audio {
                        let Some(chosen) = transcripts::read(env, m, a.index)? else {
                            continue;
                        };
                        let speech = &chosen.speech;
                        let Some(run) = &speech.speakers else {
                            continue;
                        };
                        for n in 1..=transcript::speaker_count(&speech.said) {
                            let voice = vidcut_project::speakers::voice(m.id, a.index, n);
                            let is = p.speakers.links.get(&voice).cloned();
                            if is.unwrap_or_else(|| vidcut_project::speakers::heard_person(run, n))
                                == from
                            {
                                voices.push(voice);
                            }
                        }
                    }
                }
                let voiced = voices.len();
                p.speakers.join(&from, &to, voices);
                let mut cues = 0;
                let tracks = p
                    .subtitles_mut(sheet_id)
                    .into_iter()
                    .flat_map(|t| t.iter_mut());
                for t in tracks.filter(|t| !t.locked) {
                    for c in t
                        .cues
                        .iter_mut()
                        .filter(|c| c.speaker.as_deref() == Some(&from))
                    {
                        c.speaker = Some(to.clone());
                        cues += 1;
                    }
                }
                json!({ "person": from, "into": to, "cues": cues, "voices": voiced })
            }
            Request::Sound(SoundCommand::SpeakersLink {
                media,
                stream,
                speaker,
                person,
            }) => {
                pool_item(p, *media)?;
                let voice = vidcut_project::speakers::voice(*media, *stream, *speaker);
                match person.as_deref().map(str::trim) {
                    Some("") => return Err(Error::usage("person: a name from speakers.list")),
                    Some(k) => p.speakers.links.insert(voice.clone(), k.to_string()),
                    None => p.speakers.links.remove(&voice),
                };
                json!({ "voice": voice, "person": p.speakers.links.get(&voice) })
            }
            Request::Sound(SoundCommand::SpeakersAssign(vidcut_commands::SpeakersAssign {
                media,
                stream,
                start,
                end,
                person,
            })) => {
                pool_item(p, *media)?;
                if !(start.is_finite() && end.is_finite() && end > start) {
                    return Err(Error::usage("start and end: seconds, end after start"));
                }
                let person = person.as_deref().map(str::trim).unwrap_or_default();
                p.speakers.assign(vidcut_project::speakers::Assigned {
                    media: *media,
                    stream: *stream,
                    start: *start,
                    end: *end,
                    person: person.to_string(),
                });
                json!({ "media": media, "stream": stream, "start": start, "end": end, "person": person })
            }
            Request::Sound(SoundCommand::SpeakersMatch(vidcut_commands::SpeakersMatch {
                media,
                threshold,
                known,
                clips,
                replace,
                download,
            })) => {
                let threshold = threshold.unwrap_or(vidcut_project::voices::MATCH_THRESHOLD);
                if !threshold.is_finite() || !(0.0..=1.0).contains(&threshold) {
                    return Err(Error::usage("threshold: a number from 0 to 1"));
                }
                let target = match media {
                    Some(list) => {
                        let mut set = std::collections::BTreeSet::new();
                        for id in list.to_vec() {
                            pool_item(p, id)?;
                            set.insert(id);
                        }
                        Some(set)
                    }
                    None => None,
                };
                let mut sp = p.speakers.clone();
                let opts = MatchOptions {
                    target: target.as_ref(),
                    threshold,
                    known: *known,
                    clips: *clips,
                    replace: *replace,
                    download: *download,
                };
                let (report, signed) = match_project_voices(p, &mut sp, env, &opts)?;
                p.speakers = sp;
                let cues = relink_cues(p, sheet_id, &report.relinked);
                json!({
                    "known": report.known,
                    "matched": report.matched,
                    "cues": cues,
                    "signed": signed,
                    "threshold": threshold,
                })
            }
            Request::Sound(SoundCommand::SpeakersReset {}) => {
                let names = p.speakers.names.len();
                let links = p.speakers.links.len();
                let assigned = p.speakers.assigned.len();
                let colors = p.speakers.colors.len();
                p.speakers = Default::default();
                json!({
                    "names": names,
                    "links": links,
                    "assigned": assigned,
                    "colors": colors,
                })
            }
            Request::Media(MediaCommand::MediaTranscribe {
                media,
                stream,
                speech,
                again,
            }) => {
                let mut sp = p.speakers.clone();
                let ask = MediaTranscribeParams {
                    media,
                    stream: *stream,
                    again: *again,
                    asked: speech.to_asked(),
                };
                let out = run_media_transcribe(p, Some(&mut sp), env, &ask)?;
                p.speakers = sp;
                out
            }
            _ => {
                matched = false;
                Value::Null
            }
        })
    })();
    matched.then_some(out)
}
