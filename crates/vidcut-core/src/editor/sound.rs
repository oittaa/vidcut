use std::collections::{BTreeSet, HashSet};

use serde_json::{Value, json};
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    AutomationClear, AutomationPaste, AutomationRemove, AutomationSet, AutomationTrim, BusSet,
    Request, SendAdd, SendSet, SoundCommand, SpeakersAssign, SpeakersMatch, StripRef,
    TrackOrBusRef, TrackOrVcaRef, VcaSet,
};
use vidcut_edit::ops;
use vidcut_project::lookup;
use vidcut_project::model::{
    BusId, BusOrTrack, Copied, MediaId, Project, SheetId, TrackFormat, TrackOrVca, TrackView, VcaId,
};
use vidcut_project::sound_sets::TrackDynamicsSet;
use vidcut_project::time::{RangeSpec, TimeSpec};
use vidcut_project::transcript;

use crate::describe::{Words, db, fallback, param_title, serde_str, set};
use crate::transcripts;

use super::Env;
use super::import::{automation_pick, marked_span};
use super::resolve::*;
use super::speech::*;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
) -> Option<Result<Value>> {
    let Request::Sound(cmd) = request else {
        return None;
    };
    Some(match cmd {
        SoundCommand::SpeakersSet {
            person,
            name,
            color,
        } => speakers_set(p, person, name.as_deref(), color.as_deref()),
        SoundCommand::SpeakersJoin { person, into } => {
            speakers_join(p, sheet_id, person, into, env)
        }
        SoundCommand::SpeakersLink {
            media,
            stream,
            speaker,
            person,
        } => speakers_link(p, *media, *stream, *speaker, person.as_deref()),
        SoundCommand::SpeakersAssign(params) => speakers_assign(p, params),
        SoundCommand::SpeakersMatch(params) => speakers_match(p, sheet_id, params, env),
        SoundCommand::SpeakersReset {} => speakers_reset(p),
        SoundCommand::BusAdd {
            format,
            name,
            color,
        } => bus_add(p, *format, name.as_deref(), color.as_deref()),
        SoundCommand::BusSet(params) => bus_set(p, sheet_id, params),
        SoundCommand::BusRemove { bus } => bus_remove(p, sheet_id, *bus),
        SoundCommand::SendAdd(params) => send_add(p, sheet_id, params),
        SoundCommand::SendSet(params) => send_set(p, sheet_id, params),
        SoundCommand::SendRemove { track, bus, only } => {
            send_remove(p, sheet_id, track, *bus, *only)
        }
        SoundCommand::AutomationButton { on, at } => {
            automation_button(p, sheet_id, *on, at.as_ref(), playhead)
        }
        SoundCommand::AutomationAdd {
            track,
            param,
            at,
            value,
        } => automation_add(p, sheet_id, track, *param, at.as_ref(), *value, playhead),
        SoundCommand::AutomationSet(params) => automation_set(p, sheet_id, params, playhead),
        SoundCommand::AutomationRemove(params) => automation_remove(p, sheet_id, params, playhead),
        SoundCommand::AutomationTrim(params) => automation_trim(p, sheet_id, params, playhead),
        SoundCommand::AutomationNudge {
            track,
            param,
            range,
            by,
        } => automation_nudge(p, sheet_id, track, *param, range, *by, playhead),
        SoundCommand::AutomationDraw {
            track,
            param,
            points,
        } => automation_draw(p, sheet_id, track, *param, points),
        SoundCommand::AutomationCut {
            track,
            param,
            at,
            range,
        } => automation_cut(
            p,
            sheet_id,
            track,
            *param,
            at.as_ref(),
            range.as_ref(),
            playhead,
        ),
        SoundCommand::AutomationPaste(params) => automation_paste(p, sheet_id, params, playhead),
        SoundCommand::AutomationRecord { stop, moves } => {
            automation_record(p, sheet_id, stop.as_ref(), moves, env, playhead)
        }
        SoundCommand::AutomationClear { track, mode, at } => {
            automation_clear(p, sheet_id, track, *mode, at.as_ref(), playhead)
        }
        SoundCommand::VcaAssign { strip, vca } => vca_assign(p, sheet_id, strip, *vca),
        SoundCommand::VcaSet(params) => vca_set(p, params),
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
    })
}

pub(super) fn try_query(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let Request::Sound(cmd) = request else {
        return None;
    };
    Some(match cmd {
        SoundCommand::SpeakersList {} => speakers_list(p, sheet_id, env),
        SoundCommand::BusList {} => bus_list(p, sheet_id),
        SoundCommand::VcaList {} => vca_list(p, sheet_id),
        SoundCommand::AutomationList { track } => automation_list(p, sheet_id, track.as_ref()),
        SoundCommand::AutomationCopy {
            track,
            param,
            at,
            range,
        } => automation_copy(
            p,
            sheet_id,
            track,
            *param,
            at.as_ref(),
            range.as_ref(),
            playhead,
        ),
        SoundCommand::DynamicsPresetsSave {
            name,
            track: Some(target),
            dynamics,
            overwrite,
        } => dynamics_presets_save(
            p,
            sheet_id,
            name,
            target,
            dynamics.as_deref(),
            *overwrite,
            dry_run,
        ),
        SoundCommand::DynamicsPresetsList {}
        | SoundCommand::DynamicsPresetsSave { track: None, .. }
        | SoundCommand::DynamicsPresetsDelete { .. } => Err(Error::internal(format!(
            "{} is answered by the session, not the editor",
            request.method()
        ))),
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
    })
}

fn speakers_list(p: &Project, sheet_id: &SheetId, env: &dyn Env) -> Result<Value> {
    let mut people: Vec<(String, Vec<Value>, usize, usize, bool, f64)> = Vec::new();
    let mut counted_sigs: HashSet<(String, MediaId, u32, u32)> = HashSet::new();
    for m in &p.media {
        for a in &m.info.audio {
            let Some(chosen) = transcripts::read(env, m, a.index)? else {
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
                let voice = json!({ "media": m.id, "stream": a.index, "speaker": n });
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
    Ok(json!({
        "people": people
            .into_iter()
            .map(|(person, voices, words, cues, signed, secs)| json!({
                "person": person,
                "name": p.speakers.name(&person),
                "color": p.speakers.colors.get(&person),
                "known_voice": vidcut_project::voices::known_id(&person),
                "signed": signed,
                "speech_secs": (secs * 10.0).round() / 10.0,
                "voices": voices,
                "words": words,
                "cues": cues,
            }))
            .collect::<Vec<_>>(),
    }))
}

fn speakers_set(
    p: &mut Project,
    person: &str,
    name: Option<&str>,
    color: Option<&str>,
) -> Result<Value> {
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
    Ok(json!({
        "person": person,
        "name": p.speakers.name(person),
        "color": p.speakers.colors.get(person),
    }))
}

fn speakers_join(
    p: &mut Project,
    sheet_id: &SheetId,
    person: &str,
    into: &str,
    env: &dyn Env,
) -> Result<Value> {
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
    Ok(json!({ "person": from, "into": to, "cues": cues, "voices": voiced }))
}

fn speakers_link(
    p: &mut Project,
    media: MediaId,
    stream: u32,
    speaker: u32,
    person: Option<&str>,
) -> Result<Value> {
    pool_item(p, media)?;
    let voice = vidcut_project::speakers::voice(media, stream, speaker);
    match person.map(str::trim) {
        Some("") => return Err(Error::usage("person: a name from speakers.list")),
        Some(k) => p.speakers.links.insert(voice.clone(), k.to_string()),
        None => p.speakers.links.remove(&voice),
    };
    Ok(json!({ "voice": voice, "person": p.speakers.links.get(&voice) }))
}

fn speakers_assign(p: &mut Project, params: &SpeakersAssign) -> Result<Value> {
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
    Ok(json!({ "media": media, "stream": stream, "start": start, "end": end, "person": person }))
}

fn speakers_match(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &SpeakersMatch,
    env: &dyn Env,
) -> Result<Value> {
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
        return Err(Error::usage("threshold: a number from 0 to 1"));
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
    let (report, signed) = match_project_voices(p, &mut sp, env, &opts)?;
    p.speakers = sp;
    let cues = relink_cues(p, sheet_id, &report.relinked);
    Ok(json!({
        "known": report.known,
        "matched": report.matched,
        "cues": cues,
        "signed": signed,
        "threshold": threshold,
    }))
}

fn speakers_reset(p: &mut Project) -> Result<Value> {
    let names = p.speakers.names.len();
    let links = p.speakers.links.len();
    let assigned = p.speakers.assigned.len();
    let colors = p.speakers.colors.len();
    p.speakers = Default::default();
    Ok(json!({
        "names": names,
        "links": links,
        "assigned": assigned,
        "colors": colors,
    }))
}

fn bus_list(p: &Project, sheet_id: &SheetId) -> Result<Value> {
    Ok(lookup::buses::list(p, sheet_id))
}

fn bus_add(
    p: &mut Project,
    format: Option<TrackFormat>,
    name: Option<&str>,
    color: Option<&str>,
) -> Result<Value> {
    Ok(json!({ "bus": ops::buses::add(p, format, name, color)? }))
}

fn bus_set(p: &mut Project, sheet_id: &SheetId, params: &BusSet) -> Result<Value> {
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
    ops::buses::set(p, sheet_id, *bus, &props)?;
    Ok(Value::Null)
}

fn bus_remove(p: &mut Project, sheet_id: &SheetId, bus: BusId) -> Result<Value> {
    ops::buses::remove(p, sheet_id, bus)?;
    Ok(Value::Null)
}

fn send_add(p: &mut Project, sheet_id: &SheetId, params: &SendAdd) -> Result<Value> {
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
    Ok(Value::Null)
}

fn send_set(p: &mut Project, sheet_id: &SheetId, params: &SendSet) -> Result<Value> {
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
    Ok(Value::Null)
}

fn send_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrBusRef,
    bus: BusId,
    only: bool,
) -> Result<Value> {
    let strip = resolve_send_strip(p, sheet_id, track)?;
    ops::buses::remove_send(p, sheet_id, strip, bus, only)?;
    Ok(Value::Null)
}

fn automation_list(
    p: &Project,
    sheet_id: &SheetId,
    track: Option<&TrackOrVcaRef>,
) -> Result<Value> {
    let id = track
        .map(|t| resolve_track_or_vca(p, sheet_id, t))
        .transpose()?;
    ops::automation::list(p, sheet_id, id)
}

fn automation_button(
    p: &mut Project,
    sheet_id: &SheetId,
    on: Option<bool>,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<Value> {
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
    Ok(Value::Null)
}

fn automation_add(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: vidcut_project::automation::Param,
    at: Option<&TimeSpec>,
    value: Option<f64>,
    playhead: Option<i64>,
) -> Result<Value> {
    let at = speed_at(p, sheet_id, at, playhead, "automation.add")?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    let point = ops::automation::add(p, sheet_id, id, param, at, value)?;
    Ok(json!({ "frame": point.frame, "value": point.value }))
}

fn automation_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &AutomationSet,
    playhead: Option<i64>,
) -> Result<Value> {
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
    Ok(Value::Null)
}

fn automation_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &AutomationRemove,
    playhead: Option<i64>,
) -> Result<Value> {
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
        return Ok(Value::Null);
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
    Ok(Value::Null)
}

fn automation_trim(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &AutomationTrim,
    playhead: Option<i64>,
) -> Result<Value> {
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
    Ok(Value::Null)
}

fn automation_nudge(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: vidcut_project::automation::Param,
    range: &RangeSpec,
    by: i64,
    playhead: Option<i64>,
) -> Result<Value> {
    let span = ctx(p, sheet_id, playhead).range(range)?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    let (from, to) = ops::automation::nudge(p, sheet_id, id, param, span, by)?;
    Ok(json!({ "from": from, "to": to }))
}

fn automation_draw(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: vidcut_project::automation::Param,
    points: &[vidcut_project::automation::Point],
) -> Result<Value> {
    let id = resolve_shown_automation(p, sheet_id, track)?;
    ops::automation::draw(p, sheet_id, id, param, points)?;
    Ok(Value::Null)
}

fn automation_copy(
    p: &Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: vidcut_project::automation::Param,
    at: Option<&vidcut_commands::OneOrMany<TimeSpec>>,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
) -> Result<Value> {
    let pick = automation_pick(p, sheet_id, playhead, at, range)?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    let copied = ops::automation::copy(p, sheet_id, id, param, &pick)?;
    let mut out = copied.reply("automation");
    out["track"] = json!(id.place(p.tracks(sheet_id)));
    Ok(out)
}

fn automation_cut(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    param: vidcut_project::automation::Param,
    at: Option<&vidcut_commands::OneOrMany<TimeSpec>>,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
) -> Result<Value> {
    let pick = automation_pick(p, sheet_id, playhead, at, range)?;
    let id = resolve_shown_automation(p, sheet_id, track)?;
    let copied = ops::automation::cut(p, sheet_id, id, param, &pick)?;
    let mut out = copied.reply("automation");
    out["track"] = json!(id.place(p.tracks(sheet_id)));
    Ok(out)
}

fn automation_paste(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &AutomationPaste,
    playhead: Option<i64>,
) -> Result<Value> {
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
    Ok(json!({ "from": from, "to": to }))
}

fn automation_record(
    p: &mut Project,
    sheet_id: &SheetId,
    stop: Option<&TimeSpec>,
    moves: &[vidcut_project::automation::Move<TrackOrVcaRef>],
    env: &dyn Env,
    playhead: Option<i64>,
) -> Result<Value> {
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
    ops::recording::record(p, sheet_id, &resolved, stop, env.automation_glide_ms())
}

fn automation_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &TrackOrVcaRef,
    mode: AutomationClear,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<Value> {
    let how = match mode {
        AutomationClear::Reset => ops::automation::Clear::Reset,
        AutomationClear::Hold => {
            ops::automation::Clear::Hold(speed_at(p, sheet_id, at, playhead, "automation.clear")?)
        }
    };
    let id = resolve_clear_automation(p, sheet_id, track)?;
    ops::automation::clear(p, sheet_id, id, how)?;
    Ok(Value::Null)
}

fn vca_list(p: &Project, sheet_id: &SheetId) -> Result<Value> {
    Ok(ops::vcas::list(p, sheet_id))
}

fn vca_assign(
    p: &mut Project,
    sheet_id: &SheetId,
    strip: &StripRef,
    vca: Option<VcaId>,
) -> Result<Value> {
    let strip = resolve_vca_strip(p, sheet_id, strip)?;
    ops::vcas::assign(p, sheet_id, strip, vca)?;
    Ok(Value::Null)
}

fn vca_set(p: &mut Project, params: &VcaSet) -> Result<Value> {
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
    Ok(Value::Null)
}

fn dynamics_presets_save(
    p: &Project,
    sheet_id: &SheetId,
    name: &str,
    target: &TrackOrBusRef,
    dynamics: Option<&TrackDynamicsSet>,
    overwrite: bool,
    dry_run: bool,
) -> Result<Value> {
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
    let (preset, path) = vidcut_settings::dynamics::save_user_preset(
        &vidcut_settings::dynamics::presets_dir(),
        name,
        &current,
        overwrite,
        dry_run,
    )?;
    Ok(json!({ "preset": preset, "path": path }))
}

pub(crate) fn describe(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &SoundCommand,
    request: &Request,
) -> String {
    match cmd {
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
        SoundCommand::BusAdd { format, .. } => format!(
            "Add Bus {}",
            format.map_or_else(|| "?".into(), |f| serde_str(&f))
        ),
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
        _ => fallback(request),
    }
}
