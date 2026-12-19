use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use crate::transcripts;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    EditCommand, MediaCommand, ProjectCommand, Request, SoundCommand, TimelineCommand,
};
use vidcut_edit::ops::{self};
use vidcut_project::model::Project;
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
