use std::collections::{BTreeMap, HashSet};
use vidcut_project::model::SheetId;

use serde::Serialize;
use serde_json::{Value, json};

use vidcut_base::error::{Error, Result};
use vidcut_project::lookup::transition::Shape;
use vidcut_project::model::{
    Align, AudioTransition, Clip, ClipId, FadeGain, Handle, Keyframe, MAX_ANGLE, MAX_BORDER,
    MotionEase, PictureTransition, Project, Timed, TrackId, TrackKind, Transition, TransitionId,
};
use vidcut_project::transitions::{self, place};

pub(crate) fn split(length: i64, align: Align) -> (i64, i64) {
    match align {
        Align::Center => (length - length / 2, length / 2),
        Align::Start => (0, length),
        Align::End => (length, 0),
    }
}

fn wanted(shape: Shape, outgoing: bool, incoming: bool) -> Option<(i64, i64)> {
    let (length, align) = match shape {
        Shape::Sides(before, after) => {
            let sides = (
                if outgoing { before } else { 0 },
                if incoming { after } else { 0 },
            );
            return (sides.0 + sides.1 > 0).then_some(sides);
        }
        Shape::Length(length, align) => (length, align),
    };
    match (outgoing, incoming, align) {
        (true, false, Align::Start) | (false, true, Align::End) => None,
        (true, false, _) => Some((length, 0)),
        (false, true, _) => Some((0, length)),
        _ => Some(split(length, align)),
    }
}

fn otio(
    sound: bool,
    frames: i64,
    kind: &PictureTransition,
    audio: Option<AudioTransition>,
) -> Value {
    if sound {
        let audio = audio.unwrap_or_else(|| match kind {
            PictureTransition::SmoothCut { .. } => AudioTransition::cross_fade(FadeGain::ZeroDb),
            _ => AudioTransition::cross_fade(FadeGain::Plus3Db),
        });
        return transitions::cross_fade_otio(audio);
    }
    let mut keys = serde_json::Map::new();
    keys.insert("0".into(), json!({"Value": 0.0, "Variant Type": "Double"}));
    keys.insert(
        frames.to_string(),
        json!({"Value": 1.0, "Variant Type": "Double"}),
    );
    let dissolve = json!({
        "OTIO_SCHEMA": "Transition.1",
        "name": "Cross Dissolve",
        "transition_type": "SMPTE_Dissolve",
        "metadata": {"Resolve_OTIO": {
            "Effects": {
                "Display Type": 1,
                "Effect Name": "Cross Dissolve",
                "Enabled": true,
                "Name": "Cross Dissolve",
                "Parameters": [{
                    "Default Parameter Value": 0.0,
                    "Key Frames": keys,
                    "Parameter ID": "transitionCustomCurvesKeyframes",
                    "Parameter Value": 0.0,
                    "Variant Type": "Double",
                    "maxValue": 1.0,
                    "minValue": 0.0
                }],
                "Type": 9
            },
            "Transition Type": "Cross Dissolve"
        }}
    });
    match kind {
        PictureTransition::Dissolve => dissolve,
        PictureTransition::DipToColor { color } => transitions::dip_otio(*color),
        PictureTransition::Wipe { wipe } => transitions::wipe_otio(wipe, frames),
        PictureTransition::SmoothCut {
            mode,
            process,
            course,
        } => transitions::smooth_otio(*mode, *process, course, frames),
        PictureTransition::Push { preset, motion } => {
            transitions::push_otio(*preset, motion, frames)
        }
        PictureTransition::Slide {
            preset,
            out,
            motion,
        } => transitions::slide_otio(*preset, *out, motion, frames),
    }
}

fn checked(kind: &PictureTransition) -> Result<()> {
    let border = match kind {
        PictureTransition::Wipe { wipe } => Some(wipe.border),
        k => k.motion().map(|m| m.border),
    };
    if border.is_some_and(|b| !(0.0..=MAX_BORDER).contains(&b)) {
        return Err(Error::invalid(format!(
            "a border is from 0 to {MAX_BORDER}"
        )));
    }
    if let PictureTransition::Wipe { wipe } = kind
        && wipe.angle.abs() > MAX_ANGLE
    {
        return Err(Error::invalid(format!(
            "an angle is from -{MAX_ANGLE} to {MAX_ANGLE}"
        )));
    }
    if let Some(m) = kind.motion()
        && !(0.0..=1.0).contains(&m.motion_blur)
    {
        return Err(Error::invalid("a motion blur is from 0 to 1"));
    }
    let Some(m) = kind.course() else {
        return Ok(());
    };
    if !(0.0..=1.0).contains(&m.progress) {
        return Err(Error::invalid("a progress is from 0 to 1"));
    }
    if !m.curve.is_empty() && m.ease != MotionEase::Custom {
        return Err(Error::invalid("a curve goes with the custom ease only"));
    }
    if m.curve.windows(2).any(|w| w[0].frame >= w[1].frame) {
        return Err(Error::invalid(
            "the keys of a curve go in order, no two on one frame",
        ));
    }
    let finite = |h: &Handle| h.frames.is_finite() && h.value.is_finite();
    let fits = |k: &Keyframe| {
        (0.0..=1.0).contains(&k.value) && k.in_handle.iter().chain(&k.out_handle).all(finite)
    };
    if !m.curve.iter().all(fits) {
        return Err(Error::invalid(
            "a key of a curve is from 0 to 1, with finite handles",
        ));
    }
    Ok(())
}

fn is_sound(p: &Project, sheet_id: &SheetId, ti: usize) -> bool {
    p.tracks(sheet_id).at(ti).kind == TrackKind::Audio
}

fn edits(p: &Project, sheet_id: &SheetId, ti: usize) -> Vec<i64> {
    let mut points: Vec<i64> = p
        .tracks(sheet_id)
        .at(ti)
        .clips
        .iter()
        .flat_map(|c| [c.start, c.end()])
        .collect();
    points.sort_unstable();
    points.dedup();
    points
}

fn nearest(p: &Project, sheet_id: &SheetId, ti: usize, at: i64) -> Option<i64> {
    edits(p, sheet_id, ti)
        .into_iter()
        .min_by_key(|&e| ((e - at).abs(), e))
}

#[derive(Debug, Default)]
pub(crate) struct Replaced(BTreeMap<usize, HashSet<usize>>);

impl Replaced {
    fn holds(&self, ti: usize, at: usize) -> bool {
        self.0.get(&ti).is_some_and(|gone| gone.contains(&at))
    }

    pub(crate) fn clear(self, p: &mut Project, sheet_id: &SheetId) {
        for (ti, gone) in self.0 {
            let mut at = 0..;
            let mut keep = |_: &Transition| at.next().is_none_or(|at| !gone.contains(&at));
            p.tracks_mut(sheet_id)
                .head_mut(ti)
                .transitions
                .retain(&mut keep);
        }
    }
}

fn sides(p: &Project, sheet_id: &SheetId, ti: usize, e: i64) -> (Option<ClipId>, Option<ClipId>) {
    let clips = p.tracks(sheet_id).at(ti).clips;
    let id = |c: Option<Timed<&Clip>>| c.map(|c| c.id);
    (id(clips.ending(e)), id(clips.starting(e)))
}

fn standing(p: &Project, sheet_id: &SheetId, ti: usize, e: i64, replaced: &Replaced) -> Vec<usize> {
    let t = p.tracks(sheet_id).at(ti);
    let (from, to) = (t.clips.ending(e), t.clips.starting(e));
    let on = from.into_iter().chain(to);
    let mut all: Vec<usize> = on
        .flat_map(|c| t.head.transitions.places(c.id))
        .copied()
        .filter(|&at| !replaced.holds(ti, at))
        .filter(|&at| place(p, t, &t.head.transitions[at]) == Some(e))
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

fn room(
    p: &Project,
    sheet_id: &SheetId,
    ti: usize,
    e: i64,
    (from, to): (Option<ClipId>, Option<ClipId>),
    replaced: &Replaced,
) -> (i64, i64) {
    let clips = p.tracks(sheet_id).at(ti).clips;
    let clip = |id: Option<ClipId>| id.and_then(|id| p.tracks(sheet_id).at(ti).clip(id));
    let (f, g) = (clip(from), clip(to));
    let ended = clips.partition_point(|c| c.end() <= e).checked_sub(1);
    let free_before = e - ended.map_or(0, |i| clips.at(i).end());
    let later = clips.get(clips.partition_point(|c| c.start < e));
    let free_after = later.map_or(i64::MAX / 4, |c| c.start - e);
    let media = |c: Timed<&Clip>, tail: bool| {
        if c.is_generator() {
            i64::MAX / 4
        } else {
            p.clip_room(&c, tail, p.fps()).unwrap_or(0)
        }
    };
    let before = f
        .map_or(free_before, |f| e - f.start)
        .min(g.map_or(i64::MAX / 4, |g| media(g, false)));
    let after = g
        .map_or(free_after, |g| g.end() - e)
        .min(f.map_or(i64::MAX / 4, |f| media(f, true)));
    let (mut before, mut after) = (before, after);
    let near = (e - before.max(0), e + after.max(0));
    for t in transitions::playing_in(p, p.tracks(sheet_id).at(ti), near, |at| {
        !replaced.holds(ti, at)
    }) {
        let (w0, w1) = t.frames;
        if w0 + t.transition.before == e {
        } else if w1 <= e {
            before = before.min(e - w1);
        } else if w0 >= e {
            after = after.min(w0 - e);
        } else {
            (before, after) = (0, 0);
        }
    }
    (before.max(0), after.max(0))
}

pub fn room_at(p: &Project, sheet_id: &SheetId, track: TrackId, at: i64) -> Option<(i64, i64)> {
    let ti = p.tracks(sheet_id).index_of(track)?;
    Some(room(
        p,
        sheet_id,
        ti,
        at,
        sides(p, sheet_id, ti, at),
        &Replaced::default(),
    ))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Made {
    pub id: TransitionId,
    pub track: String,
    pub sound: bool,
    pub cut: i64,
    pub before: i64,
    pub after: i64,
}

type Plan = (Option<ClipId>, Option<ClipId>, i64, i64);

fn plan(
    p: &Project,
    sheet_id: &SheetId,
    ti: usize,
    e: i64,
    shape: Shape,
    replaced: &Replaced,
) -> Option<Plan> {
    let (from, to) = sides(p, sheet_id, ti, e);
    if from.is_none() && to.is_none() {
        return None;
    }
    let (want_before, want_after) = wanted(shape, from.is_some(), to.is_some())?;
    let (room_before, room_after) = room(p, sheet_id, ti, e, (from, to), replaced);
    let (before, after) = (want_before.min(room_before), want_after.min(room_after));
    (before + after > 0).then_some((from, to, before, after))
}

pub fn planned(
    p: &Project,
    sheet_id: &SheetId,
    track: TrackId,
    e: i64,
    shape: Shape,
) -> Option<(i64, i64)> {
    let ti = p.tracks(sheet_id).index_of(track)?;
    let planned = plan(p, sheet_id, ti, e, shape, &Replaced::default());
    planned.map(|(_, _, before, after)| (before, after))
}

#[allow(clippy::too_many_arguments)]
fn put(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    e: i64,
    shape: Shape,
    kind: &PictureTransition,
    audio: Option<AudioTransition>,
    replaced: &mut Replaced,
) -> Option<Made> {
    if p.tracks(sheet_id).at(ti).locked {
        return None;
    }
    let sound = is_sound(p, sheet_id, ti);
    let (from, to, before, after) = plan(p, sheet_id, ti, e, shape, replaced)?;
    let gone = standing(p, sheet_id, ti, e, replaced);
    let track = p.tracks(sheet_id).at(ti);
    let old = gone.first().map(|&at| &track.head.transitions[at]);
    let kind = match old {
        Some(x) => resized(x, kind, before + after),
        None => kind.clone(),
    };
    let audio = match (sound, audio, old) {
        (true, None, Some(x)) => transitions::audio_kind_of(x),
        (_, explicit, _) => explicit,
    };
    let span = (from, to);
    if transitions::place_span(p, p.tracks(sheet_id).at(ti), span, (before, after)) != Some(e) {
        return None;
    }
    if !gone.is_empty() {
        replaced.0.entry(ti).or_default().extend(gone);
    }
    let id = p.alloc_transition_id();
    let t = Transition {
        id,
        from,
        to,
        before,
        after,
        otio: otio(sound, before + after, &kind, audio).into(),
    };
    p.tracks_mut(sheet_id).head_mut(ti).transitions.push(t);
    Some(Made {
        id,
        track: p.tracks(sheet_id).at(ti).place(),
        sound,
        cut: e,
        before,
        after,
    })
}

fn resized(old: &Transition, kind: &PictureTransition, frames: i64) -> PictureTransition {
    let mut kind = kind.clone();
    let was = old.before + old.after;
    if was > 0
        && was != frames
        && transitions::kind_of(old).as_ref() == Some(&kind)
        && let Some(m) = kind.course_mut()
    {
        m.curve = vidcut_project::keyframes::scaled(
            &m.curve,
            |k| (k * frames).div_euclid(was),
            frames as f64 / was as f64,
        );
    }
    kind
}

#[allow(clippy::too_many_arguments)]
pub fn dissolve(
    p: &mut Project,
    sheet_id: &SheetId,
    track: TrackId,
    at: i64,
    shape: Shape,
    picture: bool,
    sound: bool,
    all: bool,
    kind: &PictureTransition,
    audio: Option<AudioTransition>,
) -> Result<Vec<Made>> {
    checked(kind)?;
    let ti = p
        .tracks(sheet_id)
        .index_of(track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    let name = p.tracks(sheet_id).at(ti).place();
    if p.tracks(sheet_id).at(ti).locked {
        return Err(Error::invalid(format!("track {name} is locked")));
    }
    let mut made = Vec::new();
    let mut replaced = Replaced::default();
    let mut at_edit = |p: &mut Project, e: i64| {
        let parts = (picture, sound);
        at_edit(
            p,
            sheet_id,
            (ti, e),
            parts,
            shape,
            (kind, audio),
            &mut replaced,
        )
    };
    if all {
        for e in edits(p, sheet_id, ti) {
            if let (Some(_), Some(_)) = sides(p, sheet_id, ti, e) {
                made.extend(at_edit(p, e));
            }
        }
        replaced.clear(p, sheet_id);
        return Ok(made);
    }
    let e = nearest(p, sheet_id, ti, at)
        .ok_or_else(|| Error::invalid(format!("{name} has no edit to dissolve")))?;
    let made = at_edit(p, e);
    replaced.clear(p, sheet_id);
    if made.is_empty() {
        let (from, to) = sides(p, sheet_id, ti, e);
        return Err(Error::invalid(
            if wanted(shape, from.is_some(), to.is_some()).is_none() {
                "the edit has no clip on that side to dissolve"
            } else {
                "the clips at the edit have no frames past it to dissolve with"
            },
        ));
    }
    Ok(made)
}

pub fn cross_fade_joins(p: &mut Project, sheet_id: &SheetId, joins: &[(usize, i64)]) -> Vec<Made> {
    let mut made = Vec::new();
    let mut replaced = Replaced::default();
    let kind = AudioTransition::cross_fade(FadeGain::ZeroDb);
    for &(ti, e) in joins {
        if !is_sound(p, sheet_id, ti) {
            continue;
        }
        let shape = Shape::Length(2, Align::Center);
        let dissolve = &PictureTransition::Dissolve;
        made.extend(put(
            p,
            sheet_id,
            ti,
            e,
            shape,
            dissolve,
            Some(kind),
            &mut replaced,
        ));
    }
    replaced.clear(p, sheet_id);
    made
}

pub(crate) fn has_transition(
    p: &Project,
    sheet_id: &SheetId,
    ti: usize,
    e: i64,
    replaced: &Replaced,
) -> bool {
    !standing(p, sheet_id, ti, e, replaced).is_empty()
}

pub(crate) fn batch_cross_fade(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    e: i64,
    frames: i64,
    gain: bool,
    replaced: &mut Replaced,
) -> Option<Made> {
    if !is_sound(p, sheet_id, ti) {
        return None;
    }
    let shape = Shape::Length(frames, Align::Center);
    let (_, _, before, after) = plan(p, sheet_id, ti, e, shape, replaced)?;
    if before + after != frames {
        return None;
    }
    let kind = AudioTransition::cross_fade(if gain {
        FadeGain::ZeroDb
    } else {
        FadeGain::Plus3Db
    });
    let dissolve = &PictureTransition::Dissolve;
    put(p, sheet_id, ti, e, shape, dissolve, Some(kind), replaced)
}

#[allow(clippy::too_many_arguments)]
pub fn dissolve_clips(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    shape: Shape,
    picture: bool,
    sound: bool,
    kind: &PictureTransition,
    audio: Option<AudioTransition>,
) -> Result<Vec<Made>> {
    checked(kind)?;
    let clips: HashSet<ClipId> = clips.iter().copied().collect();
    let beside_picture =
        |c: Timed<&Clip>| !c.video && p.tied(sheet_id, c.id).iter().any(|x| clips.contains(x));
    let mut locked = Vec::new();
    let mut points: Vec<(usize, i64)> = Vec::new();
    for (ti, t) in p.tracks(sheet_id).iter().enumerate() {
        for c in &t.clips {
            if clips.contains(&c.id) && !beside_picture(c) {
                if t.locked {
                    locked.push(t.place());
                } else {
                    points.push((ti, c.start));
                    points.push((ti, c.end()));
                }
            }
        }
    }
    if points.is_empty()
        && let Some(id) = locked.first()
    {
        return Err(Error::invalid(format!("track {id} is locked")));
    }
    points.sort_unstable();
    points.dedup();
    let mut made = Vec::new();
    let mut replaced = Replaced::default();
    for &at in &points {
        let parts = (picture, sound);
        made.extend(at_edit(
            p,
            sheet_id,
            at,
            parts,
            shape,
            (kind, audio),
            &mut replaced,
        ));
    }
    replaced.clear(p, sheet_id);
    if made.is_empty() {
        return Err(Error::invalid(
            "the clips have no frames past their edges to dissolve with",
        ));
    }
    Ok(made)
}

fn at_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    (ti, e): (usize, i64),
    (picture, sound): (bool, bool),
    shape: Shape,
    (kind, audio): (&PictureTransition, Option<AudioTransition>),
    replaced: &mut Replaced,
) -> Vec<Made> {
    if is_sound(p, sheet_id, ti) {
        return match sound {
            true => Vec::from_iter(put(p, sheet_id, ti, e, shape, kind, audio, replaced)),
            false => Vec::new(),
        };
    }
    let mut made = Vec::new();
    let (from, to) = sides(p, sheet_id, ti, e);
    if picture {
        made.extend(put(p, sheet_id, ti, e, shape, kind, None, replaced));
    }
    if sound {
        for (ai, e) in sound_edits(p, sheet_id, from, to) {
            made.extend(put(p, sheet_id, ai, e, shape, kind, audio, replaced));
        }
    }
    made
}

fn sound_edits(
    p: &Project,
    sheet_id: &SheetId,
    from: Option<ClipId>,
    to: Option<ClipId>,
) -> Vec<(usize, i64)> {
    let mut on: BTreeMap<usize, [Option<usize>; 2]> = BTreeMap::new();
    for (side, id) in [from, to].into_iter().enumerate() {
        for (ti, ci) in id
            .into_iter()
            .flat_map(|id| p.tied(sheet_id, id))
            .filter_map(|x| p.find_clip(sheet_id, x))
        {
            let first = &mut on.entry(ti).or_default()[side];
            *first = Some(first.map_or(ci, |at| at.min(ci)));
        }
    }
    on.into_iter()
        .filter(|&(ti, _)| is_sound(p, sheet_id, ti) && !p.tracks(sheet_id).at(ti).locked)
        .filter_map(|(ti, at)| {
            let clips = p.tracks(sheet_id).at(ti).clips;
            let e = match at.map(|at| at.map(|at| clips.at(at))) {
                [Some(f), Some(g)] => (f.end() == g.start).then_some(g.start)?,
                [Some(f), None] if clips.starting(f.end()).is_none() => f.end(),
                [None, Some(g)] if clips.ending(g.start).is_none() => g.start,
                _ => return None,
            };
            Some((ti, e))
        })
        .collect()
}

pub fn sound_paired(
    p: &Project,
    sheet_id: &SheetId,
    from: Option<ClipId>,
    to: Option<ClipId>,
) -> bool {
    let edits = sound_edits(p, sheet_id, from, to);
    let has = |(ai, e)| has_transition(p, sheet_id, ai, e, &Replaced::default());
    edits.into_iter().any(has)
}

pub fn set_transition(
    p: &mut Project,
    sheet_id: &SheetId,
    track: TrackId,
    at: i64,
    kind: &PictureTransition,
) -> Result<Made> {
    checked(kind)?;
    let ti = p
        .tracks(sheet_id)
        .index_of(track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    let name = p.tracks(sheet_id).at(ti).place();
    if p.tracks(sheet_id).at(ti).locked {
        return Err(Error::invalid(format!("track {name} is locked")));
    }
    if is_sound(p, sheet_id, ti) {
        return Err(Error::invalid(format!("{name} has no picture transition")));
    }
    let e = nearest(p, sheet_id, ti, at)
        .ok_or_else(|| Error::invalid(format!("{name} has no edit")))?;
    let slot = p
        .tracks(sheet_id)
        .at(ti)
        .transitions
        .iter()
        .position(|t| place(p, p.tracks(sheet_id).at(ti), t) == Some(e));
    let Some(slot) = slot else {
        return Err(Error::invalid("the edit has no picture transition"));
    };
    Ok(p.tracks_mut(sheet_id)
        .head_mut(ti)
        .transitions
        .change(|list| {
            let t = &mut list[slot];
            *t.otio.make_mut() = otio(false, t.before + t.after, kind, None);
            Made {
                id: t.id,
                track: name.clone(),
                sound: false,
                cut: e,
                before: t.before,
                after: t.after,
            }
        }))
}

pub fn set_audio_transition(
    p: &mut Project,
    sheet_id: &SheetId,
    track: TrackId,
    at: i64,
    kind: AudioTransition,
) -> Result<Made> {
    let ti = p
        .tracks(sheet_id)
        .index_of(track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    let name = p.tracks(sheet_id).at(ti).place();
    if p.tracks(sheet_id).at(ti).locked {
        return Err(Error::invalid(format!("track {name} is locked")));
    }
    if !is_sound(p, sheet_id, ti) {
        return Err(Error::invalid(format!("{name} has no audio transition")));
    }
    let e = nearest(p, sheet_id, ti, at)
        .ok_or_else(|| Error::invalid(format!("{name} has no edit")))?;
    let slot = p
        .tracks(sheet_id)
        .at(ti)
        .transitions
        .iter()
        .position(|t| place(p, p.tracks(sheet_id).at(ti), t) == Some(e));
    let Some(slot) = slot else {
        return Err(Error::invalid("the edit has no audio transition"));
    };
    Ok(p.tracks_mut(sheet_id)
        .head_mut(ti)
        .transitions
        .change(|list| {
            let t = &mut list[slot];
            *t.otio.make_mut() = transitions::cross_fade_otio(kind);
            Made {
                id: t.id,
                track: name.clone(),
                sound: true,
                cut: e,
                before: t.before,
                after: t.after,
            }
        }))
}

pub fn to_cut(
    p: &mut Project,
    sheet_id: &SheetId,
    track: TrackId,
    at: i64,
    picture: bool,
    sound: bool,
    all: bool,
) -> Result<Vec<TransitionId>> {
    let ti = p
        .tracks(sheet_id)
        .index_of(track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    let name = p.tracks(sheet_id).at(ti).place();
    if p.tracks(sheet_id).at(ti).locked {
        return Err(Error::invalid(format!("track {name} is locked")));
    }
    let own = if is_sound(p, sheet_id, ti) {
        sound
    } else {
        picture
    };
    let points: Vec<i64> = match all {
        true => edits(p, sheet_id, ti),
        false => {
            vec![
                nearest(p, sheet_id, ti, at)
                    .ok_or_else(|| Error::invalid(format!("{name} has no edit")))?,
            ]
        }
    };
    let mut places: HashSet<(usize, i64)> = HashSet::new();
    for e in points {
        if own {
            places.insert((ti, e));
        }
        if sound && !is_sound(p, sheet_id, ti) {
            let (from, to) = sides(p, sheet_id, ti, e);
            places.extend(sound_edits(p, sheet_id, from, to));
        }
    }
    let mut ids = Vec::new();
    for ti in 0..p.tracks(sheet_id).len() {
        let gone: Vec<bool> = p
            .tracks(sheet_id)
            .at(ti)
            .transitions
            .iter()
            .map(|t| {
                place(p, p.tracks(sheet_id).at(ti), t).is_some_and(|at| places.contains(&(ti, at)))
            })
            .collect();
        ids.extend(
            p.tracks(sheet_id)
                .at(ti)
                .transitions
                .iter()
                .zip(&gone)
                .filter(|(_, g)| **g)
                .map(|(t, _)| t.id),
        );
        let mut gone = gone.into_iter();
        p.tracks_mut(sheet_id)
            .head_mut(ti)
            .transitions
            .retain(|_| !gone.next().unwrap_or(false));
    }
    if ids.is_empty() {
        return Err(Error::invalid("no transition there to take away"));
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use vidcut_project::model;

    #[test]
    fn a_dip_without_a_color_is_black() {
        let dip: vidcut_project::model::PictureTransition =
            serde_json::from_value(json!({"type": "dip_to_color"})).unwrap();
        assert_eq!(
            dip,
            vidcut_project::model::PictureTransition::DipToColor { color: [0, 0, 0] }
        );
    }

    #[test]
    fn a_dissolve_of_odd_length_has_its_middle_frame_before_the_edit() {
        assert_eq!(super::split(7, model::Align::Center), (4, 3));
    }
}
