use std::collections::{BTreeSet, HashSet};

use crate::ops;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    AutomationClear, AutomationListedPoint, AutomationPaste, AutomationPointAnswer,
    AutomationRemove, AutomationSet, AutomationTrackRow, AutomationTrim, BusAddAnswer, BusSet,
    CopiedAutomationAnswer, DynamicsPresetSavedAnswer, FrameSpanAnswer, ListedBus, ListedVca,
    RecordedAutomation, Request, SendAdd, SendSet, SoundAnswer, SoundCommand, SpeakerInfo,
    SpeakerSetAnswer, SpeakerVoice, SpeakersAssign, SpeakersAssignAnswer, SpeakersJoinAnswer,
    SpeakersLinkAnswer, SpeakersListAnswer, SpeakersMatch, SpeakersMatchAnswer,
    SpeakersResetAnswer, StripRef, TrackNames, TrackOrBusRef, TrackOrVcaRef, VcaSet,
};
use vidcut_project::automation::{CopiedLine, Param};
use vidcut_project::lookup;
use vidcut_project::lookup::automation::Strip as AutoStrip;
use vidcut_project::model::{
    BusId, BusOrTrack, Copied, MediaId, Project, SheetId, Strip, TrackId, TrackKind, TrackOrVca,
    TrackView, VcaId,
};
use vidcut_project::sound_sets::TrackDynamicsSet;
use vidcut_project::time::{RangeSpec, TimeSpec};
use vidcut_project::transcript;

use crate::describe::{Words, db, param_title, set};
use crate::transcripts;

use super::import::{automation_pick, marked_span};
use super::resolve::*;
use super::speech::*;
use super::{Ask, CalcCtx, EditSettings, Missing};

fn note_track(names: &mut TrackNames, p: &Project, sheet_id: &SheetId, id: TrackId) {
    if let Some(place) = p.tracks(sheet_id).place_of(id) {
        names.tracks.insert(id, place);
    }
}

fn note_bus_or_track(names: &mut TrackNames, p: &Project, sheet_id: &SheetId, id: BusOrTrack) {
    if let BusOrTrack::Track(tid) = id {
        note_track(names, p, sheet_id, tid);
    }
}

fn note_track_or_vca(names: &mut TrackNames, p: &Project, sheet_id: &SheetId, id: TrackOrVca) {
    if let TrackOrVca::Track(tid) = id {
        note_track(names, p, sheet_id, tid);
    }
}

fn note_strip(names: &mut TrackNames, p: &Project, sheet_id: &SheetId, id: Strip) {
    if let Strip::Track(tid) = id {
        note_track(names, p, sheet_id, tid);
    }
}

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Option<Ask<(SoundAnswer, TrackNames)>> {
    let settings = calc.settings;
    let Request::Sound(cmd) = request else {
        return None;
    };
    let plain = |r: Result<(SoundAnswer, TrackNames)>| r.map_err(Missing::from);
    let out: Ask<(SoundAnswer, TrackNames)> = match cmd {
        SoundCommand::SpeakersSet {
            person,
            name,
            color,
        } => plain(speakers_set(p, person, name.as_deref(), color.as_deref())),
        SoundCommand::SpeakersJoin { person, into } => {
            speakers_join(p, sheet_id, person, into, calc)
        }
        SoundCommand::SpeakersLink {
            media,
            stream,
            speaker,
            person,
        } => plain(speakers_link(
            p,
            *media,
            *stream,
            *speaker,
            person.as_deref(),
        )),
        SoundCommand::SpeakersAssign(params) => plain(speakers_assign(p, params)),
        SoundCommand::SpeakersMatch(params) => speakers_match(p, sheet_id, params, calc),
        SoundCommand::SpeakersReset {} => plain(speakers_reset(p)),
        SoundCommand::BusAdd {
            format,
            name,
            color,
        } => plain(bus_add(p, *format, name.as_deref(), color.as_deref())),
        SoundCommand::BusSet(params) => plain(bus_set(p, sheet_id, params, settings)),
        SoundCommand::BusRemove { bus } => plain(bus_remove(p, sheet_id, *bus)),
        SoundCommand::SendAdd(params) => plain(send_add(p, sheet_id, params)),
        SoundCommand::SendSet(params) => plain(send_set(p, sheet_id, params)),
        SoundCommand::SendRemove { track, bus, only } => {
            plain(send_remove(p, sheet_id, track, *bus, *only))
        }
        SoundCommand::AutomationButton { on, at } => {
            plain(automation_button(p, sheet_id, *on, at.as_ref(), playhead))
        }
        SoundCommand::AutomationAdd {
            track,
            param,
            at,
            value,
        } => plain(automation_add(
            p,
            sheet_id,
            track,
            *param,
            at.as_ref(),
            *value,
            playhead,
        )),
        SoundCommand::AutomationSet(params) => plain(automation_set(p, sheet_id, params, playhead)),
        SoundCommand::AutomationRemove(params) => {
            plain(automation_remove(p, sheet_id, params, playhead))
        }
        SoundCommand::AutomationTrim(params) => {
            plain(automation_trim(p, sheet_id, params, playhead))
        }
        SoundCommand::AutomationNudge {
            track,
            param,
            range,
            by,
        } => plain(automation_nudge(
            p, sheet_id, track, *param, range, *by, playhead,
        )),
        SoundCommand::AutomationDraw {
            track,
            param,
            points,
        } => plain(automation_draw(p, sheet_id, track, *param, points)),
        SoundCommand::AutomationCut {
            track,
            param,
            at,
            range,
        } => plain(automation_cut(
            p,
            sheet_id,
            track,
            *param,
            at.as_ref(),
            range.as_ref(),
            playhead,
        )),
        SoundCommand::AutomationPaste(params) => {
            plain(automation_paste(p, sheet_id, params, playhead))
        }
        SoundCommand::AutomationRecord { stop, moves } => plain(automation_record(
            p,
            sheet_id,
            stop.as_ref(),
            moves,
            settings,
            playhead,
        )),
        SoundCommand::AutomationClear { track, mode, at } => plain(automation_clear(
            p,
            sheet_id,
            track,
            *mode,
            at.as_ref(),
            playhead,
        )),
        SoundCommand::VcaAssign { strip, vca } => plain(vca_assign(p, sheet_id, strip, *vca)),
        SoundCommand::VcaSet(params) => plain(vca_set(p, params)),
        SoundCommand::SpeakersList {}
        | SoundCommand::BusList {}
        | SoundCommand::VcaList {}
        | SoundCommand::AutomationList { .. }
        | SoundCommand::AutomationCopy { .. }
        | SoundCommand::DynamicsPresetsList {}
        | SoundCommand::DynamicsPresetsSave { .. }
        | SoundCommand::DynamicsPresetsDelete { .. }
        | SoundCommand::MixerPreview { .. }
        | SoundCommand::LoudnessGet {}
        | SoundCommand::LoudnessSet { .. }
        | SoundCommand::LoudnessReset {} => return None,
    };
    Some(out)
}

pub(super) fn try_query(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<(SoundAnswer, TrackNames)>> {
    let Request::Sound(cmd) = request else {
        return None;
    };
    let plain = |r: Result<(SoundAnswer, TrackNames)>| r.map_err(Missing::from);
    let out: Ask<(SoundAnswer, TrackNames)> = match cmd {
        SoundCommand::SpeakersList {} => speakers_list(p, sheet_id, calc),
        SoundCommand::BusList {} => plain(bus_list(p, sheet_id)),
        SoundCommand::VcaList {} => plain(vca_list(p, sheet_id)),
        SoundCommand::AutomationList { track } => {
            plain(automation_list(p, sheet_id, track.as_ref()))
        }
        SoundCommand::AutomationCopy {
            track,
            param,
            at,
            range,
        } => plain(automation_copy(
            p,
            sheet_id,
            track,
            *param,
            at.as_ref(),
            range.as_ref(),
            playhead,
        )),
        SoundCommand::DynamicsPresetsSave {
            name,
            track: Some(target),
            dynamics,
            overwrite,
        } => plain(dynamics_presets_save(
            p,
            sheet_id,
            name,
            target,
            dynamics.as_deref(),
            *overwrite,
            dry_run,
            calc,
        )),
        SoundCommand::DynamicsPresetsList {}
        | SoundCommand::DynamicsPresetsSave { track: None, .. }
        | SoundCommand::DynamicsPresetsDelete { .. } => {
            return Some(Err(Error::internal(format!(
                "{} is answered by the session, not the editor",
                request.method()
            ))
            .into()));
        }
        SoundCommand::SpeakersSet { .. }
        | SoundCommand::SpeakersJoin { .. }
        | SoundCommand::SpeakersLink { .. }
        | SoundCommand::SpeakersAssign(_)
        | SoundCommand::SpeakersMatch(_)
        | SoundCommand::SpeakersReset {}
        | SoundCommand::BusAdd { .. }
        | SoundCommand::BusSet(_)
        | SoundCommand::BusRemove { .. }
        | SoundCommand::SendAdd(_)
        | SoundCommand::SendSet(_)
        | SoundCommand::SendRemove { .. }
        | SoundCommand::AutomationButton { .. }
        | SoundCommand::AutomationAdd { .. }
        | SoundCommand::AutomationSet(_)
        | SoundCommand::AutomationRemove(_)
        | SoundCommand::AutomationNudge { .. }
        | SoundCommand::AutomationTrim(_)
        | SoundCommand::AutomationDraw { .. }
        | SoundCommand::AutomationCut { .. }
        | SoundCommand::AutomationPaste(_)
        | SoundCommand::AutomationRecord { .. }
        | SoundCommand::AutomationClear { .. }
        | SoundCommand::VcaAssign { .. }
        | SoundCommand::VcaSet(_)
        | SoundCommand::MixerPreview { .. }
        | SoundCommand::LoudnessGet {}
        | SoundCommand::LoudnessSet { .. }
        | SoundCommand::LoudnessReset {} => return None,
    };
    Some(out)
}

fn speakers_list(
    p: &Project,
    sheet_id: &SheetId,
    calc: &CalcCtx<'_>,
) -> Ask<(SoundAnswer, TrackNames)> {
    let mut people: Vec<(String, Vec<SpeakerVoice>, usize, usize, bool, f64)> = Vec::new();
    let mut counted_sigs: HashSet<(String, MediaId, u32, u32)> = HashSet::new();
    for m in &p.media {
        for a in &m.info.audio {
            let kept = calc.transcripts(m, a.index)??;
            let Some(chosen) = transcripts::read_from(&kept, m, a.index) else {
                continue;
            };
            let speech = &chosen.speech;
            let Some(run) = &speech.speakers else {
                continue;
            };
            for w in speech.said.iter().flat_map(|s| s.words.iter()) {
                let Some(n) = w.speaker else { continue };
                let at = (w.start + w.end) / 2.0;
                let person = p.speakers.person(m.id, a.index, run, n, at);
                let voice = SpeakerVoice {
                    media: m.id,
                    stream: a.index,
                    speaker: n,
                };
                let sig = speech.signatures.get(&n);
                let sig_key = (person.clone(), m.id, a.index, n);
                let add_secs = if sig.is_some() && counted_sigs.insert(sig_key) {
                    sig.map_or(0.0, |s| s.secs)
                } else {
                    0.0
                };
                match people.iter_mut().find(|(k, ..)| *k == person) {
                    Some((_, voices, words, _, signed, secs)) => {
                        *words += 1;
                        if !voices.contains(&voice) {
                            voices.push(voice);
                        }
                        if sig.is_some() {
                            *signed = true;
                            *secs += add_secs;
                        }
                    }
                    None => people.push((person, vec![voice], 1, 0, sig.is_some(), add_secs)),
                }
            }
        }
    }
    for c in p.subtitles(sheet_id).iter().flat_map(|t| t.cues.iter()) {
        let Some(person) = &c.speaker else { continue };
        match people.iter_mut().find(|(k, ..)| k == person) {
            Some((_, _, _, cues, _, _)) => *cues += 1,
            None => people.push((person.clone(), Vec::new(), 0, 1, false, 0.0)),
        }
    }
    let people = people
        .into_iter()
        .map(|(person, voices, words, cues, signed, secs)| SpeakerInfo {
            name: p.speakers.name(&person),
            color: p.speakers.colors.get(&person).cloned(),
            known_voice: vidcut_project::voices::known_id(&person).map(String::from),
            signed,
            speech_secs: (secs * 10.0).round() / 10.0,
            voices,
            words,
            cues,
            person,
        })
        .collect();
    Ok((
        SoundAnswer::SpeakersList(SpeakersListAnswer { people }),
        TrackNames::default(),
    ))
}

fn speakers_set(
    p: &mut Project,
    person: &str,
    name: Option<&str>,
    color: Option<&str>,
) -> Result<(SoundAnswer, TrackNames)> {
    let person = person.trim();
    if person.is_empty() {
        return Err(Error::usage("name a person from speakers.list"));
    }
    match color.map(str::trim) {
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
    match name.map(str::trim) {
        None => None,
        Some("") => p.speakers.names.remove(person),
        Some(n) => p.speakers.names.insert(person.to_string(), n.to_string()),
    };
    Ok((
        SoundAnswer::SpeakersSet(SpeakerSetAnswer {
            person: person.to_string(),
            name: p.speakers.name(person),
            color: p.speakers.colors.get(person).cloned(),
        }),
        TrackNames::default(),
    ))
}

fn speakers_join(
    p: &mut Project,
    sheet_id: &SheetId,
    person: &str,
    into: &str,
    calc: &CalcCtx<'_>,
) -> Ask<(SoundAnswer, TrackNames)> {
    let (from, to) = (p.speakers.key_for(person), p.speakers.key_for(into));
    if from.is_empty() || to.is_empty() {
        return Err(Error::usage("person and into: people from speakers.list").into());
    }
    if from == to {
        return Err(Error::invalid(format!("{from} is {to} already")).into());
    }
    let mut voices = Vec::new();
    for m in &p.media {
        for a in &m.info.audio {
            let kept = calc.transcripts(m, a.index)??;
            let Some(chosen) = transcripts::read_from(&kept, m, a.index) else {
                continue;
            };
            let speech = &chosen.speech;
            let Some(run) = &speech.speakers else {
                continue;
            };
            for n in 1..=transcript::speaker_count(&speech.said) {
                let voice = vidcut_project::speakers::voice(m.id, a.index, n);
                let is = p.speakers.links.get(&voice).cloned();
                if is.unwrap_or_else(|| vidcut_project::speakers::heard_person(run, n)) == from {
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
    Ok((
        SoundAnswer::SpeakersJoin(SpeakersJoinAnswer {
            person: from,
            into: to,
            cues,
            voices: voiced,
        }),
        TrackNames::default(),
    ))
}

fn speakers_link(
    p: &mut Project,
    media: MediaId,
    stream: u32,
    speaker: u32,
    person: Option<&str>,
) -> Result<(SoundAnswer, TrackNames)> {
    pool_item(p, media)?;
    let voice = vidcut_project::speakers::voice(media, stream, speaker);
    match person.map(str::trim) {
        Some("") => return Err(Error::usage("person: a name from speakers.list")),
        Some(k) => p.speakers.links.insert(voice.clone(), k.to_string()),
        None => p.speakers.links.remove(&voice),
    };
    let person = p.speakers.links.get(&voice).cloned();
    Ok((
        SoundAnswer::SpeakersLink(SpeakersLinkAnswer { voice, person }),
        TrackNames::default(),
    ))
}

fn speakers_assign(p: &mut Project, params: &SpeakersAssign) -> Result<(SoundAnswer, TrackNames)> {
    let SpeakersAssign {
        media,
        stream,
        start,
        end,
        person,
    } = params;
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
    Ok((
        SoundAnswer::SpeakersAssign(SpeakersAssignAnswer {
            media: *media,
            stream: *stream,
            start: *start,
            end: *end,
            person: person.to_string(),
        }),
        TrackNames::default(),
    ))
}

fn speakers_match(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &SpeakersMatch,
    calc: &CalcCtx<'_>,
) -> Ask<(SoundAnswer, TrackNames)> {
    let SpeakersMatch {
        media,
        threshold,
        known,
        clips,
        replace,
        download,
    } = params;
    let threshold = threshold.unwrap_or(vidcut_project::voices::MATCH_THRESHOLD);
    if !threshold.is_finite() || !(0.0..=1.0).contains(&threshold) {
        return Err(Error::usage("threshold: a number from 0 to 1").into());
    }
    let target = match media {
        Some(list) => {
            let mut set = BTreeSet::new();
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
    let (report, signed) = match_project_voices(p, &mut sp, calc, &opts, &[])?;
    p.speakers = sp;
    let cues = relink_cues(p, sheet_id, &report.relinked);
    Ok((
        SoundAnswer::SpeakersMatch(SpeakersMatchAnswer {
            known: report.known,
            matched: report.matched,
            cues,
            signed,
            threshold,
        }),
        TrackNames::default(),
    ))
}

fn speakers_reset(p: &mut Project) -> Result<(SoundAnswer, TrackNames)> {
    let names = p.speakers.names.len();
    let links = p.speakers.links.len();
    let assigned = p.speakers.assigned.len();
    let colors = p.speakers.colors.len();
    p.speakers = Default::default();
    Ok((
        SoundAnswer::SpeakersReset(SpeakersResetAnswer {
            names,
            links,
            assigned,
            colors,
        }),
        TrackNames::default(),
    ))
}

fn bus_list(p: &Project, sheet_id: &SheetId) -> Result<(SoundAnswer, TrackNames)> {
    let buses = p.buses();
    let mut names = TrackNames::default();
    let rows = buses
        .iter()
        .map(|b| {
            let id = b.id;
            let mut audio = |of: &dyn Fn(TrackView<'_>) -> bool| -> Vec<TrackId> {
                match p.compound_path.is_empty() {
                    true => (p.tracks(sheet_id).iter())
                        .filter(|t| t.kind == TrackKind::Audio && of(*t))
                        .map(|t| {
                            names.tracks.insert(t.id, t.place());
                            t.id
                        })
                        .collect(),
                    false => Vec::new(),
                }
            };
            let tracks = audio(&|t| t.outputs.contains(&id));
            let mut sends: Vec<BusOrTrack> = audio(&|t| t.sends.iter().any(|s| s.targets(id)))
                .into_iter()
                .map(BusOrTrack::Track)
                .collect();
            sends.extend(
                buses
                    .iter()
                    .filter(|other| other.sends.iter().any(|s| s.targets(id)))
                    .map(|other| BusOrTrack::Bus(other.id)),
            );
            if let Some(src) = b.dynamics.as_ref().and_then(|d| d.sidechain.source) {
                note_bus_or_track(&mut names, p, sheet_id, src);
            }
            ListedBus {
                id,
                name: b.name.clone(),
                format: b.format,
                channels: b.format.channels(),
                volume_db: b.volume_db,
                muted: b.muted,
                outputs: b.outputs.clone(),
                pan: b.pan,
                tracks,
                sends,
                bus_sends: b.sends.clone(),
                vca: b.vca,
                inserts: b.inserts.clone(),
                effects_in: b.effects_in,
                effects_order: b.effects_order,
                dynamics: b.dynamics.clone(),
                color: b.color.clone(),
            }
        })
        .collect();
    Ok((SoundAnswer::BusList(rows), names))
}

fn bus_add(
    p: &mut Project,
    format: Option<vidcut_project::model::TrackFormat>,
    name: Option<&str>,
    color: Option<&str>,
) -> Result<(SoundAnswer, TrackNames)> {
    let bus = ops::buses::add(p, format, name, color)?;
    Ok((
        SoundAnswer::BusAdd(BusAddAnswer { bus }),
        TrackNames::default(),
    ))
}

fn bus_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &BusSet,
    settings: &EditSettings,
) -> Result<(SoundAnswer, TrackNames)> {
    let BusSet {
        bus,
        name,
        format,
        volume_db,
        muted,
        outputs,
        pan,
        effects_in,
        effects_order,
        inserts,
        dynamics,
        color,
    } = params;
    let sidechain_source = match p.bus(*bus).is_some() {
        true => resolve_bus_sidechain(p, sheet_id, *bus, dynamics)?,
        false => None,
    };
    let props = ops::buses::BusProps {
        name: name.clone(),
        format: *format,
        volume_db: *volume_db,
        muted: *muted,
        outputs: outputs.clone(),
        pan: *pan,
        effects_in: *effects_in,
        effects_order: *effects_order,
        inserts: inserts.clone(),
        dynamics: dynamics.clone(),
        sidechain_source,
        color: color.as_ref().map(|c| (!c.is_empty()).then(|| c.clone())),
    };
    ops::buses::set(p, sheet_id, *bus, &props, &settings.dynamics_presets)?;
    Ok((SoundAnswer::BusSet, TrackNames::default()))
}

fn bus_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    bus: BusId,
) -> Result<(SoundAnswer, TrackNames)> {
    ops::buses::remove(p, sheet_id, bus)?;
    Ok((SoundAnswer::BusRemove, TrackNames::default()))
}

fn send_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &SendAdd,
) -> Result<(SoundAnswer, TrackNames)> {
    let SendAdd {
        track,
        bus,
        level_db,
        pan,
        pre,
    } = params;
    let props = ops::buses::SendProps {
        level_db: *level_db,
        pan: *pan,
        pre: *pre,
        mute: None,
    };
    let buses = bus.to_vec();
    let strip = resolve_send_strip(p, sheet_id, track)?;
    ops::buses::add_send(p, sheet_id, strip, &buses, &props)?;
    Ok((SoundAnswer::SendAdd, TrackNames::default()))
}

fn send_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &SendSet,
) -> Result<(SoundAnswer, TrackNames)> {
    let SendSet {
        track,
        bus,
        level_db,
        pan,
        pre,
        mute,
    } = params;
    let props = ops::buses::SendProps {
        level_db: *level_db,
        pan: *pan,
        pre: *pre,
        mute: *mute,
    };
    let strip = resolve_send_strip(p, sheet_id, track)?;
    ops::buses::set_send(p, sheet_id, strip, *bus, &props)?;
    Ok((SoundAnswer::SendSet, TrackNames::default()))
}

fn send_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrBusRef,
    bus: BusId,
    only: bool,
) -> Result<(SoundAnswer, TrackNames)> {
    let strip = resolve_send_strip(p, sheet_id, track)?;
    ops::buses::remove_send(p, sheet_id, strip, bus, only)?;
    Ok((SoundAnswer::SendRemove, TrackNames::default()))
}

fn automation_list(
    p: &Project,
    sheet_id: &SheetId,
    track: Option<&TrackOrVcaRef>,
) -> Result<(SoundAnswer, TrackNames)> {
    let id = track
        .map(|t| resolve_track_or_vca(p, sheet_id, t))
        .transpose()?;
    let targets: Vec<AutoStrip<'_>> =
        match id {
            Some(TrackOrVca::Vca(vca)) => vec![AutoStrip::Vca(p.vca(vca).ok_or_else(|| {
                Error::not_found(format!("no VCA {vca}: put a strip on it first"))
            })?)],
            Some(TrackOrVca::Track(track_id)) => {
                let t = p
                    .tracks(sheet_id)
                    .by_id(track_id)
                    .ok_or_else(|| Error::not_found(format!("no track {track_id}")))?;
                if t.kind != TrackKind::Audio {
                    return Err(Error::invalid(format!(
                        "{} is a video track: it has no sound",
                        t.place()
                    )));
                }
                vec![AutoStrip::from(t)]
            }
            None => p
                .tracks(sheet_id)
                .iter()
                .filter(|t| t.kind == TrackKind::Audio)
                .map(AutoStrip::from)
                .chain(p.vcas().iter().map(AutoStrip::Vca))
                .collect(),
        };
    let points_of = |t: AutoStrip<'_>, param: Param| -> Vec<AutomationListedPoint> {
        t.automation()
            .points(param)
            .iter()
            .map(|k| AutomationListedPoint {
                frame: k.frame,
                tc: p.timecode(k.frame),
                value: k.value,
            })
            .collect()
    };
    let mut names = TrackNames::default();
    let rows = targets
        .into_iter()
        .map(|t| {
            let track = match t {
                AutoStrip::Track(tv) => {
                    names.tracks.insert(tv.id, tv.place());
                    TrackOrVca::Track(tv.id)
                }
                AutoStrip::Vca(v) => TrackOrVca::Vca(v.id),
            };
            let pan = t
                .params()
                .contains(&Param::Pan)
                .then(|| points_of(t, Param::Pan));
            AutomationTrackRow {
                track,
                fader: points_of(t, Param::Fader),
                pan,
                mute: points_of(t, Param::Mute),
            }
        })
        .collect();
    Ok((SoundAnswer::AutomationList(rows), names))
}

fn automation_button(
    p: &mut Project,
    sheet_id: &SheetId,
    on: Option<bool>,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let on = on.unwrap_or(!p.automation_on());
    let held = !on
        && p.automation_on()
        && (p.tracks(sheet_id).iter().any(|t| !t.automation.is_empty())
            || p.vcas().iter().any(|v| !v.automation.is_empty()));
    let at = match held {
        true => speed_at(p, sheet_id, at, playhead, "automation.button")?,
        false => 0,
    };
    ops::automation::button(p, sheet_id, on, at)?;
    Ok((SoundAnswer::AutomationButton, TrackNames::default()))
}

fn automation_add(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: Param,
    at: Option<&TimeSpec>,
    value: Option<f64>,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let at = speed_at(p, sheet_id, at, playhead, "automation.add")?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    let point = ops::automation::add(p, sheet_id, id, param, at, value)?;
    Ok((
        SoundAnswer::AutomationAdd(AutomationPointAnswer {
            frame: point.frame,
            value: point.value,
        }),
        TrackNames::default(),
    ))
}

fn automation_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &AutomationSet,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let AutomationSet {
        track,
        param,
        at,
        value,
        by,
        travel,
        to,
        shift,
    } = params;
    let at = (at.to_vec().iter())
        .map(|t| resolve(p, sheet_id, t, playhead))
        .collect::<Result<Vec<_>>>()?;
    let change = ops::automation::Change {
        value: *value,
        lift: lookup::automation::Lift::of(*by, *travel)?,
        to: to
            .as_ref()
            .map(|t| resolve(p, sheet_id, t, playhead))
            .transpose()?,
        shift: *shift,
    };
    let id = resolve_shown_automation(p, sheet_id, track)?;
    ops::automation::set(p, sheet_id, id, *param, &at, &change)?;
    Ok((SoundAnswer::AutomationSet, TrackNames::default()))
}

fn automation_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &AutomationRemove,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let AutomationRemove {
        track,
        param,
        at,
        range,
        ripple,
    } = params;
    if let Some(range) = range {
        if at.is_some() {
            return Err(Error::usage("give `at` or `range`, not both"));
        }
        let span = ctx(p, sheet_id, playhead).range(range)?;
        let id = resolve_shown_automation(p, sheet_id, track)?;
        match ripple {
            true => ops::automation::close(p, sheet_id, id, *param, span)?,
            false => ops::automation::erase(p, sheet_id, id, *param, span)?,
        }
        return Ok((SoundAnswer::AutomationRemove, TrackNames::default()));
    }
    if *ripple {
        return Err(Error::usage("`ripple` needs a `range`"));
    }
    let at = (at.as_ref())
        .map(|a| {
            (a.to_vec().iter())
                .map(|t| resolve(p, sheet_id, t, playhead))
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    ops::automation::remove(p, sheet_id, id, *param, at.as_deref())?;
    Ok((SoundAnswer::AutomationRemove, TrackNames::default()))
}

fn automation_trim(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &AutomationTrim,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let AutomationTrim {
        track,
        param,
        range,
        by,
        travel,
    } = params;
    let span = marked_span(p, sheet_id, playhead, range.as_ref())?;
    let lift = lookup::automation::Lift::of(*by, *travel)?
        .ok_or_else(|| Error::usage("automation.trim needs `by` or `travel`"))?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    ops::automation::trim(p, sheet_id, id, *param, span, lift)?;
    Ok((SoundAnswer::AutomationTrim, TrackNames::default()))
}

fn automation_nudge(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: Param,
    range: &RangeSpec,
    by: i64,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let span = ctx(p, sheet_id, playhead).range(range)?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    let (from, to) = ops::automation::nudge(p, sheet_id, id, param, span, by)?;
    Ok((
        SoundAnswer::AutomationNudge(FrameSpanAnswer { from, to }),
        TrackNames::default(),
    ))
}

fn automation_draw(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: Param,
    points: &[vidcut_project::automation::Point],
) -> Result<(SoundAnswer, TrackNames)> {
    let id = resolve_shown_automation(p, sheet_id, track)?;
    ops::automation::draw(p, sheet_id, id, param, points)?;
    Ok((SoundAnswer::AutomationDraw, TrackNames::default()))
}

fn copied_automation(
    p: &Project,
    sheet_id: &SheetId,
    track: TrackOrVca,
    copied: Copied<CopiedLine>,
) -> (CopiedAutomationAnswer, TrackNames) {
    let mut names = TrackNames::default();
    note_track_or_vca(&mut names, p, sheet_id, track);
    (
        CopiedAutomationAnswer {
            track,
            automation: copied.raw().clone(),
            fps: copied.fps(),
        },
        names,
    )
}

fn automation_copy(
    p: &Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: Param,
    at: Option<&vidcut_commands::OneOrMany<TimeSpec>>,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let pick = automation_pick(p, sheet_id, playhead, at, range)?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    let copied = ops::automation::copy(p, sheet_id, id, param, &pick)?;
    let (ans, names) = copied_automation(p, sheet_id, id, copied);
    Ok((SoundAnswer::AutomationCopy(ans), names))
}

fn automation_cut(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: Param,
    at: Option<&vidcut_commands::OneOrMany<TimeSpec>>,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let pick = automation_pick(p, sheet_id, playhead, at, range)?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    let copied = ops::automation::cut(p, sheet_id, id, param, &pick)?;
    let (ans, names) = copied_automation(p, sheet_id, id, copied);
    Ok((SoundAnswer::AutomationCut(ans), names))
}

fn automation_paste(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &AutomationPaste,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let AutomationPaste {
        track,
        at,
        param,
        automation,
        fps,
    } = params;
    let copied = automation.clone().ok_or_else(|| {
        Error::usage("automation.paste needs `automation` (the GUI pastes its clipboard)")
    })?;
    let at = speed_at(p, sheet_id, at.as_ref(), playhead, "automation.paste")?;
    let copied = Copied::sent(copied, *fps, p);
    let id = resolve_shown_automation(p, sheet_id, track)?;
    let (from, to) = ops::automation::paste(p, sheet_id, id, at, &copied, *param)?;
    Ok((
        SoundAnswer::AutomationPaste(FrameSpanAnswer { from, to }),
        TrackNames::default(),
    ))
}

fn automation_record(
    p: &mut Project,
    sheet_id: &SheetId,
    stop: Option<&TimeSpec>,
    moves: &[vidcut_project::automation::Move<TrackOrVcaRef>],
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let stop = match stop {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => {
            playhead.ok_or_else(|| Error::usage("automation.record needs `stop` (no playhead)"))?
        }
    };
    if stop < 0 && !moves.is_empty() {
        return Err(Error::invalid(
            "the stop is before the start of the timeline",
        ));
    }
    let resolved: Vec<vidcut_project::automation::Move<TrackOrVca>> = moves
        .iter()
        .map(|m| {
            Ok(vidcut_project::automation::Move {
                track: resolve_shown_automation(p, sheet_id, &m.track)?,
                param: m.param,
                points: m.points.clone(),
                release: m.release,
            })
        })
        .collect::<Result<_>>()?;
    let spans = ops::recording::record(p, sheet_id, &resolved, stop, settings.automation_glide_ms)?;
    let mut names = TrackNames::default();
    let rows = spans
        .into_iter()
        .map(|s| {
            note_track_or_vca(&mut names, p, sheet_id, s.track);
            RecordedAutomation {
                track: s.track,
                param: s.param,
                from: s.from,
                to: s.to,
            }
        })
        .collect();
    Ok((SoundAnswer::AutomationRecord(rows), names))
}

fn automation_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    mode: AutomationClear,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(SoundAnswer, TrackNames)> {
    let how = match mode {
        AutomationClear::Reset => ops::automation::Clear::Reset,
        AutomationClear::Hold => {
            ops::automation::Clear::Hold(speed_at(p, sheet_id, at, playhead, "automation.clear")?)
        }
    };
    let id = resolve_clear_automation(p, sheet_id, track)?;
    ops::automation::clear(p, sheet_id, id, how)?;
    Ok((SoundAnswer::AutomationClear, TrackNames::default()))
}

fn vca_list(p: &Project, sheet_id: &SheetId) -> Result<(SoundAnswer, TrackNames)> {
    let mut names = TrackNames::default();
    let rows = p
        .vcas()
        .iter()
        .map(|v| {
            let id = v.id;
            let on = |vca: Option<VcaId>| vca == Some(id);
            let mut members: Vec<Strip> = (p.tracks(sheet_id).iter())
                .filter(|t| on(t.vca))
                .map(|t| {
                    let s = Strip::Track(t.id);
                    note_strip(&mut names, p, sheet_id, s);
                    s
                })
                .collect();
            members.extend(
                p.buses()
                    .iter()
                    .filter(|b| on(b.vca))
                    .map(|b| Strip::Bus(b.id)),
            );
            members.extend(
                p.vcas()
                    .iter()
                    .filter(|other| on(other.vca))
                    .map(|other| Strip::Vca(other.id)),
            );
            ListedVca {
                id,
                name: v.name(),
                volume_db: v.volume_db,
                muted: v.muted,
                solo: v.solo,
                vca: v.vca,
                members,
                automation_armed: v.automation_armed,
            }
        })
        .collect();
    Ok((SoundAnswer::VcaList(rows), names))
}

fn vca_assign(
    p: &mut Project,
    sheet_id: &SheetId,
    strip: &StripRef,
    vca: Option<VcaId>,
) -> Result<(SoundAnswer, TrackNames)> {
    let strip = resolve_vca_strip(p, sheet_id, strip)?;
    ops::vcas::assign(p, sheet_id, strip, vca)?;
    Ok((SoundAnswer::VcaAssign, TrackNames::default()))
}

fn vca_set(p: &mut Project, params: &VcaSet) -> Result<(SoundAnswer, TrackNames)> {
    let VcaSet {
        vca,
        volume_db,
        muted,
        solo,
        automation_armed,
    } = params;
    let props = ops::vcas::VcaProps {
        volume_db: *volume_db,
        muted: *muted,
        solo: *solo,
        automation_armed: *automation_armed,
    };
    ops::vcas::set(p, *vca, &props)?;
    Ok((SoundAnswer::VcaSet, TrackNames::default()))
}

#[allow(clippy::too_many_arguments)]
fn dynamics_presets_save(
    p: &Project,
    sheet_id: &SheetId,
    name: &str,
    target: &TrackOrBusRef,
    dynamics: Option<&TrackDynamicsSet>,
    overwrite: bool,
    dry_run: bool,
    calc: &mut CalcCtx<'_>,
) -> Result<(SoundAnswer, TrackNames)> {
    if dynamics.is_some() {
        return Err(Error::usage(
            "dynamics.presets.save takes `track` or `dynamics`, not both",
        ));
    }
    let track_dynamics = |t: Option<TrackView<'_>>| {
        let t = t.ok_or_else(|| Error::not_found(format!("no track or bus {target}")))?;
        if !t.has_sound() {
            return Err(Error::invalid(format!(
                "{} is a video track: it has no Dynamics",
                t.place()
            )));
        }
        Ok(t.dynamics
            .clone()
            .unwrap_or_else(vidcut_project::dynamics::first))
    };
    let current = match target {
        TrackOrBusRef::Id(BusOrTrack::Bus(id)) => p
            .bus(*id)
            .ok_or_else(|| Error::not_found(format!("no track or bus {id}")))?
            .dynamics
            .unwrap_or_else(vidcut_project::dynamics::first),
        TrackOrBusRef::Id(BusOrTrack::Track(id)) => track_dynamics(p.tracks(sheet_id).by_id(*id))?,
        TrackOrBusRef::Slot(slot) => track_dynamics(p.tracks(sheet_id).by_slot(*slot))?,
        TrackOrBusRef::Name(_) => track_dynamics(None)?,
    };
    let preset = vidcut_settings::dynamics::check_save(
        &calc.settings.dynamics_presets,
        name,
        &current,
        overwrite,
    )?;
    let path = calc
        .settings
        .dynamics_preset_paths
        .get(&preset.name.to_lowercase())
        .cloned()
        .unwrap_or_else(|| {
            calc.settings
                .dynamics_presets_dir
                .join(format!("{}.toml", preset.name))
        });
    if !dry_run {
        let text = vidcut_settings::dynamics::format_toml(&preset)?;
        calc.write_file(path.clone(), text.into_bytes());
    }
    Ok((
        SoundAnswer::DynamicsPresetsSave(DynamicsPresetSavedAnswer { preset, path }),
        TrackNames::default(),
    ))
}

pub(crate) fn describe(d: &Words<'_>, sheet_id: &SheetId, cmd: &SoundCommand) -> String {
    match cmd {
        SoundCommand::SpeakersList {} => "speakers.list".into(),
        SoundCommand::SpeakersSet {
            person,
            name,
            color,
        } => set::speaker_set(d, person, name.as_deref(), color.as_deref()),
        SoundCommand::SpeakersJoin { .. } => "Join speakers".into(),
        SoundCommand::SpeakersLink { .. } => "Link speaker".into(),
        SoundCommand::SpeakersAssign(_) => "Assign words to speaker".into(),
        SoundCommand::SpeakersMatch(_) => "Match speakers by voice".into(),
        SoundCommand::SpeakersReset {} => "Reset speaker data".into(),
        SoundCommand::BusList {} => "bus.list".into(),
        SoundCommand::BusAdd { format, .. } => {
            format!(
                "Add Bus {}",
                format.map_or_else(|| "?".into(), |f| f.name())
            )
        }
        SoundCommand::BusSet(p) => set::bus_set(
            d,
            sheet_id,
            set::BusSet {
                bus: p.bus,
                name: p.name.as_deref(),
                format: p.format,
                volume_db: p.volume_db,
                muted: p.muted,
                outputs: p.outputs.as_deref(),
                pan: p.pan,
                effects_in: p.effects_in,
                effects_order: p.effects_order,
                inserts: p.inserts.as_deref(),
                dynamics: &p.dynamics,
            },
        ),
        SoundCommand::BusRemove { bus } => format!("Delete Bus {bus}"),
        SoundCommand::SendAdd(p) => {
            let target = p
                .bus
                .to_vec()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" + ");
            format!(
                "Add Bus Send {} to {target}",
                d.track_or_bus_name(sheet_id, &p.track)
            )
        }
        SoundCommand::SendSet(p) => {
            format!(
                "Bus Send {} to {}",
                d.track_or_bus_name(sheet_id, &p.track),
                p.bus
            )
        }
        SoundCommand::SendRemove { track, bus, .. } => {
            format!(
                "Delete Bus Send {} to {bus}",
                d.track_or_bus_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationList { .. } => "automation.list".into(),
        SoundCommand::AutomationButton { on, .. } => match on {
            Some(true) => "Automation On".into(),
            Some(false) => "Automation Off".into(),
            None => "Toggle Automation".into(),
        },
        SoundCommand::AutomationAdd { track, param, .. } => {
            format!(
                "Add {} Point on {}",
                param_title(*param),
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationSet(a) => {
            let p = param_title(a.param);
            let what = match (a.to.is_some(), a.shift.is_some()) {
                (true, _) => format!("Move {p} Point"),
                (false, true) => format!("Move {p} Points"),
                (false, false) => format!("Change {p} Points"),
            };
            format!("{what} on {}", d.track_or_vca_name(sheet_id, &a.track))
        }
        SoundCommand::AutomationRemove(p) => {
            format!(
                "Remove {} Points on {}",
                param_title(p.param),
                d.track_or_vca_name(sheet_id, &p.track)
            )
        }
        SoundCommand::AutomationTrim(p) => {
            format!(
                "Trim {} Range on {}",
                param_title(p.param),
                d.track_or_vca_name(sheet_id, &p.track)
            )
        }
        SoundCommand::AutomationNudge { track, param, .. } => {
            format!(
                "Nudge {} Range on {}",
                param_title(*param),
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationDraw { track, param, .. } => {
            format!(
                "Draw {} Points on {}",
                param_title(*param),
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationCopy { track, param, .. } => {
            format!(
                "Copy {} Points on {}",
                param_title(*param),
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationCut { track, param, .. } => {
            format!(
                "Cut {} Points on {}",
                param_title(*param),
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationPaste(p) => {
            format!(
                "Paste Automation on {}",
                d.track_or_vca_name(sheet_id, &p.track)
            )
        }
        SoundCommand::AutomationClear { track, .. } => {
            format!(
                "Clear Track Automation of {}",
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationRecord { .. } => "Record Automation".into(),
        SoundCommand::VcaList {} => "vca.list".into(),
        SoundCommand::VcaAssign { strip, vca } => {
            let s = d.strip_name(sheet_id, strip);
            match vca {
                Some(vca) => format!("Assign {s} to {vca}"),
                None => format!("No VCA for {s}"),
            }
        }
        SoundCommand::VcaSet(p) => set::vca_set(
            d,
            set::VcaSet {
                vca: p.vca,
                volume_db: p.volume_db,
                muted: p.muted,
                solo: p.solo,
                automation_armed: p.automation_armed,
            },
        ),
        SoundCommand::DynamicsPresetsList {} => "dynamics.presets.list".into(),
        SoundCommand::DynamicsPresetsSave { name, .. } => {
            format!("Save dynamics preset {name}")
        }
        SoundCommand::DynamicsPresetsDelete { name } => {
            format!("Delete dynamics preset {name}")
        }
        SoundCommand::MixerPreview { strip, volume_db } => {
            format!(
                "{} fader at {} (heard, not kept)",
                d.strip_name(sheet_id, strip),
                db(*volume_db)
            )
        }
        SoundCommand::LoudnessGet {} => "Read the loudness meter".into(),
        SoundCommand::LoudnessReset {} => "Reset the loudness meter".into(),
        SoundCommand::LoudnessSet { running, absolute } => {
            let mut parts = Vec::new();
            match running {
                Some(true) => parts.push("start"),
                Some(false) => parts.push("pause"),
                None => {}
            }
            match absolute {
                Some(true) => parts.push("show LUFS"),
                Some(false) => parts.push("show LU"),
                None => {}
            }
            match parts.is_empty() {
                true => "Loudness meter".into(),
                false => format!("Loudness meter: {}", parts.join(", ")),
            }
        }
    }
}
