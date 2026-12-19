use std::collections::HashSet;
use std::sync::Arc;

use crate::describe::{Words, file_name, quoted, set};
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    CueAnswer, CueOnTrack, CueRef, CuesAnswer, ListedCue, RetimeCorrection, RetimeErrors,
    RetimeLevel, RetimePlan, RetimeSection, RetimeSpeech, RetimeWords, SubtitleTrackList,
    SubtitleTrackRef, SubtitlesAdd, SubtitlesAnswer, SubtitlesCommand, SubtitlesExport,
    SubtitlesExportAnswer, SubtitlesImport, SubtitlesImportAnswer, SubtitlesRetime,
    SubtitlesRetimeAnswer, SubtitlesSet, SubtitlesTimeWords, SubtitlesTimeWordsAnswer,
    SubtitlesTranscribe, SubtitlesTranscribeAnswer, TrackNames,
};
use vidcut_edit::ops;
use vidcut_project::lookup;
use vidcut_project::model::{
    CueId, Project, SheetId, SubtitleSlot, SubtitleStyle, SubtitleTrack, SubtitleTrackId, TrackId,
};
use vidcut_project::retime;
use vidcut_project::speech::HearFrom;
use vidcut_project::time::{RangeSpec, TimeSpec};
use vidcut_project::transcript;

use super::resolve::*;
use super::speech::*;
use super::{Ask, CalcCtx, Env, Missing};

fn note_subtitle(
    names: &mut TrackNames,
    p: &Project,
    sheet_id: &SheetId,
    ti: usize,
) -> SubtitleTrackId {
    let id = p.subtitles(sheet_id)[ti].id;
    names.subtitles.insert(id, SubtitleTrack::place(ti));
    id
}

fn sounding_ids(p: &Project, sheet_id: &SheetId, heard: &[TrackId]) -> Vec<TrackId> {
    p.tracks(sheet_id)
        .iter()
        .filter(|t| heard.contains(&t.id) && t.every_clip().any(|c| c.audio.is_some()))
        .map(|t| t.id)
        .collect()
}

fn note_heard(names: &mut TrackNames, p: &Project, sheet_id: &SheetId, heard: &[TrackId]) {
    for &id in heard {
        if let Some(t) = p.tracks(sheet_id).by_id(id) {
            names.tracks.insert(id, t.place());
        }
    }
}

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &vidcut_commands::Request,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
) -> Option<Ask<(SubtitlesAnswer, TrackNames)>> {
    let vidcut_commands::Request::Subtitles(cmd) = request else {
        return None;
    };
    Some(match cmd {
        SubtitlesCommand::SubtitlesAdd(params) => {
            add(p, sheet_id, params, playhead).map_err(Missing::from)
        }
        SubtitlesCommand::SubtitlesSet(params) => {
            set(p, sheet_id, params, env, playhead).map_err(Missing::from)
        }
        SubtitlesCommand::SubtitlesSetWord { cue, word, style } => {
            set_word(p, sheet_id, cue, *word, style, playhead).map_err(Missing::from)
        }
        SubtitlesCommand::SubtitlesMatchSpeaker { cue } => {
            match_speaker(p, sheet_id, cue, playhead).map_err(Missing::from)
        }
        SubtitlesCommand::SubtitlesMove {
            cues,
            by,
            to,
            track,
        } => move_cues(
            p,
            sheet_id,
            &cues.to_vec(),
            by.as_ref(),
            to.as_ref(),
            track.as_ref(),
            playhead,
        )
        .map_err(Missing::from),
        SubtitlesCommand::SubtitlesRemove { cues } => {
            remove(p, sheet_id, &cues.to_vec(), playhead).map_err(Missing::from)
        }
        SubtitlesCommand::SubtitlesSplit { cue, at } => {
            split(p, sheet_id, cue, at.as_ref(), playhead).map_err(Missing::from)
        }
        SubtitlesCommand::SubtitlesJoin { cues } => {
            join(p, sheet_id, &cues.to_vec(), playhead).map_err(Missing::from)
        }
        SubtitlesCommand::SubtitlesImport(params) => import(p, sheet_id, params, calc, playhead),
        SubtitlesCommand::SubtitlesTranscribe(params) => {
            transcribe(p, sheet_id, params, env, calc, playhead)
        }
        SubtitlesCommand::SubtitlesTimeWords(params) => {
            time_words_cmd(p, sheet_id, params, env, calc, playhead)
        }
        SubtitlesCommand::SubtitlesRetime(params) => retime_cmd(p, sheet_id, params, env, calc),
        SubtitlesCommand::SubtitlesList { .. } | SubtitlesCommand::SubtitlesExport(_) => {
            return None;
        }
    })
}

pub(super) fn try_query(
    p: &Project,
    sheet_id: &SheetId,
    request: &vidcut_commands::Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<(SubtitlesAnswer, TrackNames)>> {
    let vidcut_commands::Request::Subtitles(cmd) = request else {
        return None;
    };
    Some(match cmd {
        SubtitlesCommand::SubtitlesList { track, range } => {
            list(p, sheet_id, track.as_ref(), range.as_ref(), playhead).map_err(Missing::from)
        }
        SubtitlesCommand::SubtitlesExport(params) => {
            export(p, sheet_id, params, calc, playhead, dry_run)
        }
        _ => return None,
    })
}

fn list(
    p: &Project,
    sheet_id: &SheetId,
    track: Option<&SubtitleTrackRef>,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
) -> Result<(SubtitlesAnswer, TrackNames)> {
    let (a, b) = match range {
        Some(r) => ctx(p, sheet_id, playhead).range(r)?,
        None => (0, i64::MAX),
    };
    let tracks: Vec<usize> = match track {
        Some(id) => vec![resolve_subtitle_index(p, sheet_id, id)?],
        None => (0..p.subtitles(sheet_id).len()).collect(),
    };
    let mut names = TrackNames::default();
    let mut out = Vec::with_capacity(tracks.len());
    for at in tracks {
        let t = &p.subtitles(sheet_id)[at];
        let id = note_subtitle(&mut names, p, sheet_id, at);
        let cues = t
            .cues
            .iter()
            .filter(|c| c.start < b && c.end() > a)
            .map(|c| ListedCue {
                end: c.end(),
                start_tc: p.timecode(c.start),
                end_tc: p.timecode(c.end()),
                cue: c.clone(),
            })
            .collect();
        out.push(SubtitleTrackList {
            track: id,
            name: t.display_name(at),
            language: t.language.clone(),
            shown: t.shown,
            locked: t.locked,
            cues,
        });
    }
    Ok((SubtitlesAnswer::List(out), names))
}

fn add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &SubtitlesAdd,
    playhead: Option<i64>,
) -> Result<(SubtitlesAnswer, TrackNames)> {
    let SubtitlesAdd {
        text,
        at,
        end,
        duration,
        track,
        place,
        words,
        speaker,
        color,
    } = params;
    let start = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => need(playhead, "at")?,
    };
    let end = end
        .as_ref()
        .map(|t| resolve(p, sheet_id, t, playhead))
        .transpose()?;
    let duration = duration
        .as_ref()
        .map(|d| length(p, sheet_id, d))
        .transpose()?;
    let slot = track
        .as_ref()
        .map(|t| resolve_subtitle_slot(p, sheet_id, t))
        .transpose()?;
    let ti = ops::subtitles::target(p, sheet_id, slot)?;
    if let Some(w) = words {
        let text = vidcut_project::subtitles::normalize(text);
        let frames = match (end, duration) {
            (Some(e), _) => e - start,
            (None, Some(d)) => d,
            (None, None) => i64::MAX,
        };
        lookup::subtitles::checked_words(&text, frames, w)?;
    }
    let id = ops::subtitles::add_cue(
        p,
        sheet_id,
        ti,
        start,
        end,
        duration,
        text,
        *place,
        words.clone().unwrap_or_default(),
    )?;
    ops::subtitles::set_who(p, sheet_id, id, speaker.as_deref(), color.as_deref())?;
    let mut names = TrackNames::default();
    let track = note_subtitle(&mut names, p, sheet_id, ti);
    Ok((SubtitlesAnswer::Add(CueOnTrack { cue: id, track }), names))
}

fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &SubtitlesSet,
    env: &dyn Env,
    playhead: Option<i64>,
) -> Result<(SubtitlesAnswer, TrackNames)> {
    let SubtitlesSet {
        cue,
        text,
        start,
        end,
        place,
        words,
        speaker,
        color,
        style,
    } = params;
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
    Ok((SubtitlesAnswer::Set, TrackNames::default()))
}

fn set_word(
    p: &mut Project,
    sheet_id: &SheetId,
    cue: &CueRef,
    word: usize,
    style: &SubtitleStyle,
    playhead: Option<i64>,
) -> Result<(SubtitlesAnswer, TrackNames)> {
    let id = resolve_cue(p, sheet_id, cue, playhead)?;
    ops::subtitles::set_word_style(p, sheet_id, id, word, style.clone())?;
    Ok((SubtitlesAnswer::SetWord, TrackNames::default()))
}

fn match_speaker(
    p: &mut Project,
    sheet_id: &SheetId,
    cue: &CueRef,
    playhead: Option<i64>,
) -> Result<(SubtitlesAnswer, TrackNames)> {
    let id = resolve_cue(p, sheet_id, cue, playhead)?;
    let cues = ops::subtitles::match_speaker(p, sheet_id, id)?;
    Ok((
        SubtitlesAnswer::MatchSpeaker(CuesAnswer { cues }),
        TrackNames::default(),
    ))
}

fn move_cues(
    p: &mut Project,
    sheet_id: &SheetId,
    cues: &[CueRef],
    by: Option<&TimeSpec>,
    to: Option<&TimeSpec>,
    track: Option<&SubtitleTrackRef>,
    playhead: Option<i64>,
) -> Result<(SubtitlesAnswer, TrackNames)> {
    let ids = resolve_cues(p, sheet_id, cues, playhead)?;
    let by = by.map(|d| length(p, sheet_id, d)).transpose()?;
    let to = to.map(|t| resolve(p, sheet_id, t, playhead)).transpose()?;
    let dest = track
        .map(|t| resolve_subtitle_track(p, sheet_id, t))
        .transpose()?;
    ops::subtitles::move_cues(p, sheet_id, &ids, by, to, dest)?;
    Ok((SubtitlesAnswer::Move, TrackNames::default()))
}

fn remove(
    p: &mut Project,
    sheet_id: &SheetId,
    cues: &[CueRef],
    playhead: Option<i64>,
) -> Result<(SubtitlesAnswer, TrackNames)> {
    let ids = resolve_cues(p, sheet_id, cues, playhead)?;
    ops::subtitles::remove_cues(p, sheet_id, &ids)?;
    Ok((SubtitlesAnswer::Remove, TrackNames::default()))
}

fn split(
    p: &mut Project,
    sheet_id: &SheetId,
    cue: &CueRef,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(SubtitlesAnswer, TrackNames)> {
    let id = resolve_cue(p, sheet_id, cue, playhead)?;
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => need(playhead, "at")?,
    };
    let cue = ops::subtitles::split_cue(p, sheet_id, id, at)?;
    Ok((
        SubtitlesAnswer::Split(CueAnswer { cue }),
        TrackNames::default(),
    ))
}

fn join(
    p: &mut Project,
    sheet_id: &SheetId,
    cues: &[CueRef],
    playhead: Option<i64>,
) -> Result<(SubtitlesAnswer, TrackNames)> {
    let ids = resolve_cues(p, sheet_id, cues, playhead)?;
    let cue = ops::subtitles::join_cues(p, sheet_id, &ids)?;
    Ok((
        SubtitlesAnswer::Join(CueAnswer { cue }),
        TrackNames::default(),
    ))
}

fn import(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &SubtitlesImport,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(SubtitlesAnswer, TrackNames)> {
    let SubtitlesImport {
        path,
        media,
        track,
        at,
        timecode,
        time_base,
    } = params;
    let path = match (path, media) {
        (Some(path), None) => path.clone(),
        (None, Some(id)) => {
            let m = pool_item(p, *id)?;
            if m.subtitles.is_none() {
                return Err(Error::invalid(format!("{id} isn't a subtitle file")).into());
            }
            m.path.clone()
        }
        _ => return Err(Error::usage("name the subtitle file: path or media").into()),
    };
    let bytes = calc.read_file(&path)??;
    let (read, format, encoding) = calc.parse_subtitles(&bytes, &path)??;
    let at = at
        .as_ref()
        .map(|t| resolve(p, sheet_id, t, playhead))
        .transpose()?;
    let mut warnings = read.warnings.clone();
    let slot = track
        .as_ref()
        .map(|t| resolve_subtitle_slot(p, sheet_id, t))
        .transpose()?;
    let placed = ops::subtitles::import(p, sheet_id, read, slot, at, *timecode, *time_base)?;
    if placed.before_start > 0 {
        warnings.push(format!(
            "{} cue(s) start before the timeline starts, left out",
            placed.before_start
        ));
    }
    let mut names = TrackNames::default();
    let track_id = placed
        .track
        .as_deref()
        .and_then(|s| SubtitleSlot::parse(s).ok())
        .and_then(|s| p.subtitles(sheet_id).get(s.index()).map(|_| s.index()))
        .map(|ti| note_subtitle(&mut names, p, sheet_id, ti));
    let fps = p.fps().as_f64();
    let playhead = at.is_none().then_some(placed.end).flatten();
    Ok((
        SubtitlesAnswer::Import(Box::new(SubtitlesImportAnswer {
            track: track_id,
            cues: placed.cues,
            placed: placed.placed.to_string(),
            format,
            encoding: encoding.name().to_string(),
            time_base: placed.time_base,
            time_base_why: placed.why,
            moved_by: format!("{:+.3}s", 0.0 - placed.offset as f64 / fps),
            moved_by_frames: -placed.offset,
            warnings,
            playhead,
        })),
        names,
    ))
}

fn export(
    p: &Project,
    sheet_id: &SheetId,
    params: &SubtitlesExport,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(SubtitlesAnswer, TrackNames)> {
    let SubtitlesExport {
        out,
        track,
        format,
        range,
        timecode,
        overwrite,
    } = params;
    let ti = match track {
        Some(id) => resolve_subtitle_index(p, sheet_id, id)?,
        None => lookup::subtitles::shown(p, sheet_id)?,
    };
    let format = format
        .or_else(|| vidcut_project::subtitles::format_of(out))
        .ok_or_else(|| {
            Error::usage(format!(
                "{}: name a format (srt, vtt, ttml) or use one of their extensions",
                out.display()
            ))
        })?;
    if !overwrite && calc.exists(out)? {
        return Err(Error::invalid(format!(
            "{} exists; pass overwrite to replace it",
            out.display()
        ))
        .into());
    }
    let span = match range {
        Some(r) => ctx(p, sheet_id, playhead).range(r)?,
        None => (0, i64::MAX),
    };
    let cues = vidcut_project::subtitles::collect(p, sheet_id, ti, span, timecode.unwrap_or(true));
    let t = &p.subtitles(sheet_id)[ti];
    let writing = vidcut_project::imported::SubtitleWriting {
        language: t.language.clone(),
        frame_rate: Some(p.fps().as_f64()),
        positions: true,
        style: t.style.clone(),
        timeline_height: p.height(),
    };
    let written = calc.format_subtitles(&cues, format, &writing)?;
    if !dry_run {
        calc.write_file(out.clone(), written.text.into_bytes());
    }
    let mut names = TrackNames::default();
    let track = note_subtitle(&mut names, p, sheet_id, ti);
    Ok((
        SubtitlesAnswer::Export(SubtitlesExportAnswer {
            path: out.clone(),
            track,
            format,
            cues: cues.len(),
            warnings: written.warnings,
        }),
        names,
    ))
}

fn device_opt(device: &str) -> Option<String> {
    (!device.is_empty()).then(|| device.to_string())
}

fn transcribe(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &SubtitlesTranscribe,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(SubtitlesAnswer, TrackNames)> {
    let SubtitlesTranscribe {
        range,
        tracks,
        track,
        look,
        chars,
        lines,
        gap,
        hear,
        speech,
    } = params;
    let looked = look
        .as_deref()
        .map(|l| {
            vidcut_edit::ops::looks::subtitle_look(
                calc.settings
                    .looks(vidcut_settings::looks::LookKind::Subtitles),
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
        return Err(Error::usage("chars: 1 to 60 characters per line").into());
    }
    if !(1..=2).contains(lines) {
        return Err(Error::usage("lines: 1 or 2").into());
    }
    if *gap > 10 {
        return Err(Error::usage("gap: 0 to 10 frames").into());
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
                calc,
                (a, b),
                &heard,
                &asked,
                reuse(from),
                asked.speakers.then_some(&mut sp),
            )?;
            if asked.speakers {
                p.speakers = sp;
            }
            (Arc::new(s), Some(media), people)
        }
        HearFrom::Mix => {
            upload_check(&asked, &[((b - a) as f64 / p.fps().as_f64(), 1)], "The mix")?;
            let s = calc.transcribe(p, &sound_plan(p, sheet_id, a, b, &heard)?, &asked)?;
            let people = match &s.speakers {
                Some(run) => {
                    let count = transcript::speaker_count(&s.said);
                    let mut names: Vec<String> = (1..=count)
                        .map(|n| vidcut_project::speakers::heard_person(run, n))
                        .collect();
                    if !s.signatures.is_empty()
                        && let Ok(lib) = calc.known_voices()?
                    {
                        let known: Vec<_> = lib
                            .voices
                            .iter()
                            .filter_map(|kv| Some((kv, kv.centroid()?)))
                            .collect();
                        let signed: Vec<(u32, &vidcut_project::voices::Signature)> =
                            s.signatures.iter().map(|(&n, sig)| (n, sig)).collect();
                        if !known.is_empty() && !signed.is_empty() {
                            let mut scores = vec![vec![0.0f32; known.len()]; signed.len()];
                            for (r, (_, sig)) in signed.iter().enumerate() {
                                for (c, (kv, vec)) in known.iter().enumerate() {
                                    if sig.model == kv.model {
                                        scores[r][c] =
                                            vidcut_project::voices::cosine(&sig.vector, vec);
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
            (s, None, people)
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
    let mut names = TrackNames::default();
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
        on = Some(note_subtitle(&mut names, p, sheet_id, ti));
    }
    let heard = sounding_ids(p, sheet_id, &heard);
    note_heard(&mut names, p, sheet_id, &heard);
    Ok((
        SubtitlesAnswer::Transcribe(Box::new(SubtitlesTranscribeAnswer {
            track: on,
            cues: ids,
            from: a,
            to: b,
            heard,
            hear: from,
            media,
            model: speech.model.clone(),
            device: device_opt(&speech.device),
            language: speech.language.clone(),
            timing: speech.timing,
            find: speech.found,
            pieces: speech.pieces,
            longest_piece: speech.longest_piece,
            warnings,
            notes: speech.notes.clone(),
            speakers_by: speech.speakers_by.clone(),
        })),
        names,
    ))
}

fn time_words_cmd(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &SubtitlesTimeWords,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(SubtitlesAnswer, TrackNames)> {
    let SubtitlesTimeWords {
        track,
        cues,
        range,
        tracks,
        hear,
        language,
        download,
        find,
        sound_db,
    } = params;
    let named = match cues {
        Some(c) => {
            let ids = resolve_cues(p, sheet_id, &c.to_vec(), playhead)?;
            if ids.is_empty() {
                return Err(Error::usage("cues: name at least one cue").into());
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
                ))
                .into());
            }
            ti
        }
        (Some(id), None) => resolve_subtitle_index(p, sheet_id, id)?,
        (None, Some(ids)) => {
            let at = lookup::subtitles::places(p, sheet_id, ids);
            let on = |id: &CueId| at.get(id).map(|x| x.0);
            let first =
                on(&ids[0]).ok_or_else(|| Error::not_found(format!("no cue {}", ids[0])))?;
            if ids.iter().any(|id| on(id) != Some(first)) {
                return Err(Error::invalid("the cues to time are on different tracks").into());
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
        ))
        .into());
    }
    let (a, b) = which.iter().fold((i64::MAX, i64::MIN), |(lo, hi), &i| {
        let c = &p.subtitles(sheet_id)[ti].cues[i];
        (lo.min(c.start), hi.max(c.end()))
    });
    let heard = heard_tracks(p, sheet_id, tracks.as_deref())?;
    let asked = parakeet_asked(language.clone(), *download, *find, *sound_db);
    let (speech, media, from) = hear_speech(p, sheet_id, env, calc, (a, b), &heard, &asked, *hear)?;
    let (words, matched, unmatched) = time_words(p, sheet_id, ti, &which, &speech.said, a);
    let mut names = TrackNames::default();
    let track = note_subtitle(&mut names, p, sheet_id, ti);
    let heard = sounding_ids(p, sheet_id, &heard);
    note_heard(&mut names, p, sheet_id, &heard);
    Ok((
        SubtitlesAnswer::TimeWords(Box::new(SubtitlesTimeWordsAnswer {
            track,
            cues: which.len(),
            words,
            matched,
            unmatched,
            heard,
            hear: from,
            media,
            model: speech.model.clone(),
            device: device_opt(&speech.device),
            language: speech.language.clone(),
            warnings: speech.warnings.clone(),
        })),
        names,
    ))
}

fn signed(secs: f64) -> String {
    format!("{secs:+.2} s")
}

fn unheard(track: &str, why: retime::Unlined) -> String {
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

fn unclear(track: &str, lined: &retime::Lined, matched: Option<usize>) -> Error {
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

fn rounded(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn retime_errors(e: Option<retime::Errors>) -> Option<RetimeErrors> {
    e.map(|e| RetimeErrors {
        median: rounded(e.median),
        p90: rounded(e.p90),
        within: rounded(e.within),
    })
}

fn retime_plan(plan: &retime::Plan, cues: &[(f64, f64)]) -> RetimePlan {
    let counts = plan.counts(cues);
    RetimePlan {
        kind: plan.kind,
        speed: plan.speed,
        ratio: plan.ratio.map(str::to_string),
        offset: (plan.sections.len() == 1).then(|| rounded(plan.sections[0].offset)),
        sections: plan
            .sections
            .iter()
            .zip(counts)
            .map(|(s, n)| RetimeSection {
                from: rounded(s.from),
                offset: rounded(s.offset),
                cues: n,
            })
            .collect(),
        snapped: plan.snapped.len(),
    }
}

fn retime_cmd(
    p: &mut Project,
    sheet_id: &SheetId,
    r: &SubtitlesRetime,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
) -> Ask<(SubtitlesAnswer, TrackNames)> {
    let ti = match &r.track {
        Some(id) => resolve_subtitle_index(p, sheet_id, id)?,
        None => lookup::subtitles::shown(p, sheet_id)?,
    };
    ops::subtitles::unlocked(p, sheet_id, ti)?;
    let fps = p.fps().as_f64();
    let id = SubtitleTrack::place(ti);
    let cues: Vec<(f64, f64)> = p.subtitles(sheet_id)[ti]
        .cues
        .iter()
        .map(|c| (c.start as f64 / fps, c.end() as f64 / fps))
        .collect();
    if cues.is_empty() {
        return Err(Error::invalid(format!("{id} has no cues to re-time")).into());
    }
    let max = match &r.max_offset {
        Some(t) => length(p, sheet_id, t)? as f64 / fps,
        None => retime::MAX_OFFSET,
    };
    if max <= 0.0 {
        return Err(Error::usage("max_offset: longer than 0").into());
    }
    let heard = heard_tracks(p, sheet_id, r.tracks.as_deref())?;
    let speech = calc.heard_speech(p, sheet_id, &heard, r.download)?;
    let lined = retime::line_up(&speech, (0.0, p.end(sheet_id) as f64 / fps), &cues, max);
    let clear = lined.ok().filter(|l| l.clear);
    let mut warnings = Vec::new();
    let mut words = None;
    let mut chosen_errors = None;
    let plan = if r.words {
        let asked = parakeet_asked(r.language.clone(), r.download, r.find, r.sound_db);
        let (heard, media, _) = hear_speech(
            p,
            sheet_id,
            env,
            calc,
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
        words = Some(RetimeWords {
            media,
            model: heard.model.clone(),
            device: device_opt(&heard.device),
            language: heard.language.clone(),
            matched: anchors.len(),
            unmatched: p.subtitles(sheet_id)[ti]
                .cues
                .iter()
                .enumerate()
                .filter(|(i, _)| !matched.contains(i))
                .map(|(_, c)| c.id)
                .collect(),
            speech_errors: retime_errors(checked),
            levels: levels
                .iter()
                .map(|l| RetimeLevel {
                    plan: retime_plan(&l.plan, &cues),
                    errors: retime_errors(Some(l.errors)),
                    fits: l.fits,
                })
                .collect(),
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
            (false, None) => return Err(unclear(&id, &lined, Some(anchors.len())).into()),
        }
    } else {
        match clear {
            Some(l) => retime::Plan::lined(&l, &cues),
            None => return Err(unclear(&id, &lined, None).into()),
        }
    };
    let old: Vec<(CueId, i64, i64, Vec<i64>)> = p.subtitles(sheet_id)[ti]
        .cues
        .iter()
        .map(|c| (c.id, c.start, c.end(), c.times()))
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
            ops::subtitles::set_cue(p, sheet_id, cue, None, Some(s), Some(e), None, Some(words))?;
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
    let mut names = TrackNames::default();
    let track = note_subtitle(&mut names, p, sheet_id, ti);
    let heard = sounding_ids(p, sheet_id, &heard);
    note_heard(&mut names, p, sheet_id, &heard);
    let speech = lined.ok().map(|l| RetimeSpeech {
        offset: rounded(l.offset),
        speed: l.speed,
        ratio: l.ratio.map(str::to_string),
        peak: rounded(l.peak),
        rival: rounded(l.rival),
        rival_offset: rounded(l.rival_offset),
        clarity: l.clarity.map(rounded),
        clear: l.clear,
        needed: retime::CLEAR,
    });
    let correction = RetimeCorrection {
        plan: retime_plan(&plan, &cues),
        errors: retime_errors(chosen_errors),
    };
    Ok((
        SubtitlesAnswer::Retime(Box::new(SubtitlesRetimeAnswer {
            track,
            cues: cues.len(),
            heard,
            speech,
            words,
            correction,
            moved,
            removed,
            warnings,
        })),
        names,
    ))
}

pub(crate) fn describe(d: &Words<'_>, sheet_id: &SheetId, cmd: &SubtitlesCommand) -> String {
    match cmd {
        SubtitlesCommand::SubtitlesAdd(p) => {
            format!(
                "Subtitle {} at {}",
                quoted(&p.text),
                d.time(sheet_id, p.at.as_ref())
            )
        }
        SubtitlesCommand::SubtitlesSet(p) => set::cue_set(
            d,
            sheet_id,
            set::CueSet {
                cue: &p.cue,
                text: p.text.as_deref(),
                start: p.start.as_ref(),
                end: p.end.as_ref(),
                place: p.place,
                words: p.words.as_deref(),
                speaker: p.speaker.as_deref(),
                color: p.color.as_deref(),
            },
        ),
        SubtitlesCommand::SubtitlesSetWord { cue, word, .. } => format!(
            "Style word {} of {}",
            word + 1,
            d.cues(sheet_id, std::slice::from_ref(cue))
        ),
        SubtitlesCommand::SubtitlesMove {
            cues,
            track: Some(track),
            ..
        } => format!(
            "Move {} to {}",
            d.cues(sheet_id, &cues.to_vec()),
            d.subtitle_name(sheet_id, track)
        ),
        SubtitlesCommand::SubtitlesMove { cues, by, to, .. } => format!(
            "Move {} {}",
            d.cues(sheet_id, &cues.to_vec()),
            d.by_spec(sheet_id, by.as_ref(), to.as_ref())
        ),
        SubtitlesCommand::SubtitlesRemove { cues } => {
            format!("Remove {}", d.cues(sheet_id, &cues.to_vec()))
        }
        SubtitlesCommand::SubtitlesSplit { cue, at } => format!(
            "Split {} at {}",
            d.cues(sheet_id, std::slice::from_ref(cue)),
            d.time(sheet_id, at.as_ref())
        ),
        SubtitlesCommand::SubtitlesJoin { cues } => {
            format!("Join {}", d.cues(sheet_id, &cues.to_vec()))
        }
        SubtitlesCommand::SubtitlesMatchSpeaker { cue } => format!(
            "Match the speaker's cues to {}",
            d.cues(sheet_id, std::slice::from_ref(cue))
        ),
        SubtitlesCommand::SubtitlesImport(p) => match (&p.media, &p.path) {
            (Some(media), _) => format!("Insert subtitles {}", d.media(&[*media])),
            (None, Some(path)) => format!("Import subtitles {}", file_name(path)),
            (None, None) => "Import subtitles ?".into(),
        },
        SubtitlesCommand::SubtitlesExport(p) => {
            format!("Export subtitles to {}", file_name(&p.out))
        }
        SubtitlesCommand::SubtitlesTranscribe(p) => match &p.range {
            Some(range) => format!(
                "Create Subtitles from Audio in {}",
                d.range(sheet_id, Some(range))
            ),
            None => "Create Subtitles from Audio".into(),
        },
        SubtitlesCommand::SubtitlesRetime(p) => match &p.track {
            Some(track) => format!("Re-time {} to the speech", d.subtitle_name(sheet_id, track)),
            None => "Re-time subtitles to the speech".into(),
        },
        SubtitlesCommand::SubtitlesTimeWords(p) => match (&p.cues, &p.track) {
            (Some(cues), _) if !cues.to_vec().is_empty() => {
                let ids = cues.to_vec();
                format!("Update Word Timings on {}", d.cues(sheet_id, &ids))
            }
            (_, Some(track)) => format!(
                "Synchronize Word Timings on {}",
                d.subtitle_name(sheet_id, track)
            ),
            _ => "Synchronize Word Timings".into(),
        },
        SubtitlesCommand::SubtitlesList { .. } => "subtitles.list".into(),
    }
}
