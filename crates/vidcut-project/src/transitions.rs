use std::collections::BTreeSet;

use crate::edited::EditedClips;
use crate::fades::Curve;
use crate::model::{
    AudioTransition, Clip, ClipId, Course, EdgeWipe, Handle, Keyframe, MotionEase,
    PictureTransition, Project, SheetId, Timed, TrackKind, TrackView, Transition, TransitionKind,
};
use crate::time::Rational;

pub fn name(t: &Transition) -> String {
    if t.name.is_empty() {
        "transition".to_string()
    } else {
        t.name.clone()
    }
}

pub fn dissolves(t: &Transition) -> bool {
    matches!(t.kind, TransitionKind::Picture(PictureTransition::Dissolve))
}

pub fn wipe_of(t: &Transition) -> Option<EdgeWipe> {
    match &t.kind {
        TransitionKind::Picture(PictureTransition::Wipe { wipe }) => Some(wipe.clone()),
        _ => None,
    }
}

pub fn dip_of(t: &Transition) -> Option<[u8; 3]> {
    match &t.kind {
        TransitionKind::Picture(PictureTransition::DipToColor { color }) => Some(*color),
        _ => None,
    }
}

pub fn kind_of(t: &Transition) -> Option<PictureTransition> {
    match &t.kind {
        TransitionKind::Picture(kind) => Some(kind.clone()),
        _ => None,
    }
}

pub fn mixes(t: &Transition) -> bool {
    matches!(t.kind, TransitionKind::Picture(_))
}

const HANDLE: f64 = 0.3;

pub fn eased(ease: MotionEase, frames: i64) -> Vec<Keyframe> {
    let reach = HANDLE * frames as f64;
    let flat = |frames: f64| Some(Handle { frames, value: 0.0 });
    let (slow_in, slow_out) = match ease {
        MotionEase::In => (true, false),
        MotionEase::Out => (false, true),
        MotionEase::InOut => (true, true),
        _ => (false, false),
    };
    vec![
        Keyframe {
            out_handle: if slow_in { flat(reach) } else { None },
            ..Keyframe::default()
        },
        Keyframe {
            frame: frames,
            value: 1.0,
            in_handle: if slow_out { flat(-reach) } else { None },
            ..Keyframe::default()
        },
    ]
}

pub fn curve_of(m: &Course, frames: i64) -> Vec<Keyframe> {
    match m.ease {
        MotionEase::Custom => m.curve.clone(),
        e => eased(e, frames),
    }
}

pub fn progress_at(m: &Course, frames: i64, frame: i64) -> f64 {
    crate::keyframes::value_at(&curve_of(m, frames), frame as f64).unwrap_or(m.progress)
}

fn customized(m: &mut Course, frames: i64) {
    if m.ease != MotionEase::Custom {
        m.curve = eased(m.ease, frames);
        m.ease = MotionEase::Custom;
    }
}

pub fn put_value(keys: &mut Vec<Keyframe>, fixed: &mut f64, frame: i64, value: f64) {
    if keys.is_empty() {
        *fixed = value;
    } else {
        let i = crate::keyframes::split(keys, frame);
        keys[i].value = value;
    }
}

pub fn toggle_value(keys: &mut Vec<Keyframe>, fixed: f64, frame: i64) {
    if let Some(i) = keys.iter().position(|k| k.frame == frame) {
        keys.remove(i);
    } else if keys.is_empty() {
        keys.push(Keyframe {
            frame,
            value: fixed,
            ..Keyframe::default()
        });
    } else {
        crate::keyframes::split(keys, frame);
    }
}

pub fn put_progress(m: &mut Course, frames: i64, frame: i64, value: f64) {
    customized(m, frames);
    put_value(&mut m.curve, &mut m.progress, frame, value);
}

pub fn toggle_key(m: &mut Course, frames: i64, frame: i64) {
    customized(m, frames);
    toggle_value(&mut m.curve, m.progress, frame);
}

pub fn angle_at(wipe: &EdgeWipe, frame: i64) -> i32 {
    crate::keyframes::value_at(&wipe.angle_keys, frame as f64)
        .map_or(wipe.angle, |v| v.round() as i32)
}

pub fn put_angle(wipe: &mut EdgeWipe, frame: i64, angle: i32) {
    let mut fixed = f64::from(wipe.angle);
    put_value(&mut wipe.angle_keys, &mut fixed, frame, f64::from(angle));
    wipe.angle = fixed as i32;
}

pub fn toggle_angle(wipe: &mut EdgeWipe, frame: i64) {
    toggle_value(&mut wipe.angle_keys, f64::from(wipe.angle), frame);
    for k in &mut wipe.angle_keys {
        k.value = k.value.round();
    }
}

pub fn angle_played(keys: &[Keyframe], fixed: i32, frame: f64) -> i32 {
    crate::keyframes::value_at(keys, frame).map_or(fixed, |v| (v + 0.5) as i32)
}

pub fn reset_curve(m: &mut Course, frames: i64) {
    if m.ease == MotionEase::Custom {
        m.curve = eased(MotionEase::None, frames);
    }
    m.progress = 0.0;
}

pub fn set_ease(m: &mut Course, frames: i64, ease: MotionEase) {
    m.curve = match ease {
        MotionEase::Custom => curve_of(m, frames),
        _ => Vec::new(),
    };
    m.ease = ease;
}

pub fn scale_keys(kind: &mut TransitionKind, frame: impl Fn(i64) -> i64, ratio: f64) {
    let TransitionKind::Picture(pic) = kind else {
        return;
    };
    let scaled = |keys: &mut Vec<Keyframe>| {
        *keys = crate::keyframes::scaled(keys, &frame, ratio);
    };
    if let PictureTransition::Wipe { wipe } = pic {
        scaled(&mut wipe.angle_keys);
        scaled(&mut wipe.border_keys);
    }
    if let Some(course) = pic.course_mut() {
        scaled(&mut course.curve);
    }
}

pub fn course_played(t: &Transition, frames: i64) -> Option<(PictureTransition, Vec<Keyframe>)> {
    let TransitionKind::Picture(ref kind) = t.kind else {
        return None;
    };
    let course = kind.course()?;
    let keys = match course.ease {
        MotionEase::Custom if course.curve.is_empty() => vec![Keyframe {
            value: course.progress,
            ..Keyframe::default()
        }],
        MotionEase::Custom => course.curve.clone(),
        e => eased(e, frames),
    };
    Some((kind.clone(), keys))
}

pub fn cross_fade(t: &Transition) -> Option<Curve> {
    match t.kind {
        TransitionKind::Audio(kind) => Some(kind.curve().render_curve()),
        _ => None,
    }
}

pub fn audio_kind_of(t: &Transition) -> Option<AudioTransition> {
    match t.kind {
        TransitionKind::Audio(kind) => Some(kind),
        _ => None,
    }
}

pub fn cross_fade_curves(t: &Transition) -> Option<(Curve, Curve)> {
    let kind = audio_kind_of(t)?;
    Some((
        kind.out_curve().render_curve(),
        kind.in_curve().render_curve(),
    ))
}

#[derive(Debug, Clone, Copy)]
pub struct Playing<'a> {
    pub transition: &'a Transition,
    pub frames: (i64, i64),
    pub before: Option<Timed<&'a Clip>>,
    pub after: Option<Timed<&'a Clip>>,
}

pub fn playing<'a>(
    p: &'a Project,
    track: TrackView<'a>,
    plays: impl Fn(&Transition) -> bool,
) -> Vec<Playing<'a>> {
    playing_on_fps(p, track, p.fps(), plays)
}

pub fn playing_on_fps<'a>(
    p: &'a Project,
    track: TrackView<'a>,
    fps: Rational,
    plays: impl Fn(&Transition) -> bool,
) -> Vec<Playing<'a>> {
    let all = track.head.transitions.iter().filter(|t| plays(t));
    first_come(&fitting_on_fps(p, fps, track, all))
}

type Side<'f, 'a> = Option<&'f Playing<'a>>;

pub fn beside<'f, 'a>(playing: &'f [Playing<'a>], c: Timed<&Clip>) -> (Side<'f, 'a>, Side<'f, 'a>) {
    let touching = |cut: i64| {
        let from = playing.partition_point(|x| x.frames.1 < cut);
        playing[from..]
            .iter()
            .take_while(move |x| x.frames.0 <= cut)
    };
    let is = |x: Option<Timed<&Clip>>| x.is_some_and(|x| std::ptr::eq(x.clip, c.clip));
    (
        touching(c.start).find(|x| is(x.after)),
        touching(c.end()).find(|x| is(x.before)),
    )
}

pub fn playing_in<'a>(
    p: &'a Project,
    track: TrackView<'a>,
    (a, b): (i64, i64),
    plays: impl Fn(usize) -> bool,
) -> Vec<Playing<'a>> {
    let list = &track.head.transitions;
    if list.is_empty() {
        return Vec::new();
    }
    let reach = list.reach();
    let mut wider = reach.max(1);
    loop {
        let from = a.saturating_sub(wider);
        let near = track.clips.within(
            from.saturating_sub(1),
            b.saturating_add(reach).saturating_add(1),
        );
        let on: BTreeSet<usize> = (near.iter())
            .flat_map(|c| list.places(c.id))
            .copied()
            .filter(|&at| plays(at))
            .collect();
        let found = fitting(p, track, on.into_iter().map(|at| &list[at]));
        let mut end = i64::MIN;
        let apart = found.iter().position(|x| {
            let clear = end <= x.frames.0 && (from <= 0 || x.frames.0 - reach >= from);
            end = end.max(x.frames.1);
            clear
        });
        let seen = apart.unwrap_or(found.len());
        if from <= 0 || found[..seen].iter().all(|x| x.frames.1 <= a) {
            let mut out = first_come(&found[seen..]);
            out.retain(|x| x.frames.1 > a && x.frames.0 < b);
            return out;
        }
        wider = wider.saturating_mul(2);
    }
}

fn fitting<'a>(
    p: &'a Project,
    track: TrackView<'a>,
    list: impl Iterator<Item = &'a Transition>,
) -> Vec<Playing<'a>> {
    fitting_on_fps(p, p.fps(), track, list)
}

fn fitting_on_fps<'a>(
    p: &'a Project,
    fps: Rational,
    track: TrackView<'a>,
    list: impl Iterator<Item = &'a Transition>,
) -> Vec<Playing<'a>> {
    let find = |id: Option<ClipId>| track.clip(id?);
    let mut found: Vec<Playing<'a>> = Vec::new();
    for t in list {
        let Some(cut) = place_on_fps(p, fps, track, t) else {
            continue;
        };
        let (a, b) = (cut - t.before, cut + t.after);
        let (before, after) = (find(t.from), find(t.to));
        let covers = |c: Option<Timed<&Clip>>, x: i64, y: i64| {
            c.is_none_or(|c| c.start <= x && c.end() >= y)
        };
        let others_clear = track.clips.within(a, b).iter().all(|c| {
            let side = |o: Option<Timed<&Clip>>| o.is_some_and(|o| std::ptr::eq(o.clip, c.clip));
            side(before) || side(after)
        });
        if b > a && covers(before, a, cut) && covers(after, cut, b) && others_clear {
            found.push(Playing {
                transition: t,
                frames: (a, b),
                before,
                after,
            });
        }
    }
    found.sort_by_key(|x| x.frames.0);
    found
}

fn first_come<'a>(found: &[Playing<'a>]) -> Vec<Playing<'a>> {
    let mut out: Vec<Playing<'a>> = Vec::new();
    for x in found {
        if out.last().is_none_or(|l| l.frames.1 <= x.frames.0) {
            out.push(*x);
        }
    }
    out
}

pub fn placed_in<'a>(
    p: &Project,
    track: TrackView<'a>,
    (a, b): (i64, i64),
) -> Vec<(i64, &'a Transition)> {
    let list = &track.head.transitions;
    if list.is_empty() {
        return Vec::new();
    }
    let reach = list.reach();
    let from = a.saturating_sub(reach).saturating_sub(1);
    let near = (track.clips).within(from, b.saturating_add(reach).saturating_add(1));
    let placed = |x: &'a Transition| {
        let at = place(p, track, x)?;
        (at + x.after >= a && at - x.before <= b).then_some((at, x))
    };
    if near.len() >= list.len() {
        return list.iter().filter_map(placed).collect();
    }
    let on: BTreeSet<usize> = (near.iter())
        .flat_map(|c| list.places(c.id))
        .copied()
        .collect();
    on.into_iter().filter_map(|k| placed(&list[k])).collect()
}

pub fn cross_fades_at<'a>(p: &'a Project, track: TrackView<'a>, at: i64) -> Vec<Playing<'a>> {
    if track.kind != TrackKind::Audio {
        return Vec::new();
    }
    let list = &track.head.transitions;
    playing_in(p, track, (at, at + 1), |k| cross_fade(&list[k]).is_some())
}

pub fn cross_fades<'a>(p: &'a Project, track: TrackView<'a>) -> Vec<Playing<'a>> {
    if track.kind != TrackKind::Audio || track.transitions.is_empty() {
        return Vec::new();
    }
    playing(p, track, |t| cross_fade(t).is_some())
}

pub fn heard_at(fades: &[Playing], c: Timed<&Clip>, at: i64) -> Option<f64> {
    c.audio.as_ref()?;
    let (a, b) = (c.start, c.end());
    let side = |into: bool| {
        fades.iter().find(|f| {
            let s = if into { f.after } else { f.before };
            s.is_some_and(|x| std::ptr::eq(x.clip, c.clip))
        })
    };
    let (into, out_of) = (side(true), side(false));
    let (start, end) = (
        into.map_or(a, |f| f.frames.0),
        out_of.map_or(b, |f| f.frames.1),
    );
    if at < start || at >= end {
        return None;
    }
    let share = |f: &Playing, falling: bool| {
        let x = (at - f.frames.0) as f64 / (f.frames.1 - f.frames.0) as f64;
        let (out_curve, in_curve) = cross_fade_curves(f.transition).expect("plays");
        let curve = if falling { out_curve } else { in_curve };
        curve.gain(if falling { 1.0 - x } else { x })
    };
    Some(match (into, out_of) {
        (Some(f), _) if at < f.frames.1 => share(f, false),
        (_, Some(f)) if at >= f.frames.0 => share(f, true),
        _ => 1.0,
    })
}

pub fn place(p: &Project, track: TrackView<'_>, t: &Transition) -> Option<i64> {
    place_at(p, p.fps(), track, t)
}

pub fn place_on_fps(
    p: &Project,
    fps: Rational,
    track: TrackView<'_>,
    t: &Transition,
) -> Option<i64> {
    place_at(p, fps, track, t)
}

fn place_at(p: &Project, fps: Rational, track: TrackView<'_>, t: &Transition) -> Option<i64> {
    span_at(p, fps, track, (t.from, t.to), (t.before, t.after))
}

pub fn place_span(
    p: &Project,
    track: TrackView<'_>,
    span: (Option<ClipId>, Option<ClipId>),
    sides: (i64, i64),
) -> Option<i64> {
    span_at(p, p.fps(), track, span, sides)
}

fn span_at(
    p: &Project,
    fps: Rational,
    track: TrackView<'_>,
    (from, to): (Option<ClipId>, Option<ClipId>),
    (before, after): (i64, i64),
) -> Option<i64> {
    let clip = |id: Option<ClipId>| match id {
        None => Some(None),
        Some(id) => track.clip(id).map(Some),
    };
    let (from, to) = (clip(from)?, clip(to)?);
    let cut = match (from, to) {
        (Some(f), Some(g)) => (g.start == f.end()).then_some(f.end())?,
        (Some(f), None) => f.end(),
        (None, Some(g)) => g.start,
        (None, None) => return None,
    };
    if (from.is_none() && track.clips.ending(cut).is_some())
        || (to.is_none() && track.clips.starting(cut).is_some())
    {
        return None;
    }
    if let Some(g) = to.filter(|g| !g.is_generator())
        && before > 0
        && !shows_media(p, fps, g, cut - before, cut)
    {
        return None;
    }
    if let Some(f) = from.filter(|f| !f.is_generator())
        && after > 0
        && !shows_media(p, fps, f, cut, cut + after)
    {
        return None;
    }
    Some(cut)
}

fn shows_media(p: &Project, fps: Rational, c: Timed<&Clip>, a: i64, b: i64) -> bool {
    if a >= b {
        return true;
    }
    let h = c.heard();
    let Some((_, limit)) = p.source_limit_at(&h, fps) else {
        return false;
    };
    if p.clip_media(&h).is_some_and(crate::model::Media::is_still) {
        return (b - a) as f64 <= limit;
    }
    let play = p.clip_play_at(&h, fps);
    if play.pace.map.len() == 1 {
        return [a, b - 1]
            .into_iter()
            .all(|t| play.frame_overlaps(t - h.start, limit));
    }
    (a..b).all(|t| play.frame_overlaps(t - h.start, limit))
}

pub(crate) fn shorten(p: &mut Project, sheet_id: &SheetId) {
    let fps = p.rate(sheet_id);
    for ti in 0..p.tracks(sheet_id).len() {
        let track = p.tracks(sheet_id).at(ti);
        let fits = |t: &Transition, sides| span_at(p, fps, track, (t.from, t.to), sides).is_some();
        let sides: Vec<Option<(i64, i64)>> = (track.transitions.iter())
            .map(|t| {
                if fits(t, (t.before, t.after)) {
                    return None;
                }
                let mut before = t.before;
                while before > 0 && !fits(t, (before, 0)) {
                    before -= 1;
                }
                let mut after = t.after;
                while after > 0 && !fits(t, (0, after)) {
                    after -= 1;
                }
                Some((before, after))
            })
            .collect();
        if sides.iter().any(Option::is_some) {
            let transitions = &mut p.tracks_mut(sheet_id).head_mut(ti).transitions;
            transitions.change(|list| {
                for (t, s) in list.iter_mut().zip(&sides) {
                    if let Some((before, after)) = *s {
                        (t.before, t.after) = (before, after);
                    }
                }
            });
            transitions.retain(|t| t.before > 0 || t.after > 0);
        }
    }
}

pub fn prune_touched(p: &mut Project, sheet_id: &SheetId, edited: &mut EditedClips<'_>) -> usize {
    let before = edited.before;
    let edited = edited.now(p).on(sheet_id.of());
    if edited.len() > p.tracks(sheet_id).iter().map(|t| t.transitions.len()).sum() {
        return prune(p, sheet_id);
    }
    let mut touched = vec![BTreeSet::new(); p.tracks(sheet_id).len()];
    for (t, touched) in p.tracks(sheet_id).iter().zip(&mut touched) {
        match before.tracks(sheet_id).by_id(t.id) {
            Some(was) => touched.extend(t.transitions.unlike(&was.head.transitions)),
            None => touched.extend(0..t.transitions.len()),
        }
    }
    for e in edited {
        let was = e.was.map(|s| (s, before.tracks(sheet_id).on_spot(s)));
        let now = e.now.map(|s| (s, p.tracks(sheet_id).on_spot(s)));
        for (spot, clip) in [was, now].into_iter().flatten() {
            let Some(ti) = p.tracks(sheet_id).iter().position(|t| t.id == spot.track) else {
                continue;
            };
            let t = p.tracks(sheet_id).at(ti);
            let near = [
                Some(clip),
                t.clips.ending(clip.start),
                t.clips.starting(clip.end()),
            ];
            let on = near.into_iter().flatten();
            touched[ti].extend(on.flat_map(|c| t.head.transitions.places(c.id)));
        }
    }
    let (mut dropped, fps) = (0, p.rate(sheet_id));
    for (ti, touched) in touched.into_iter().enumerate() {
        let t = p.tracks(sheet_id).at(ti);
        let gone = |&k: &usize| place_at(p, fps, t, &t.head.transitions[k]).is_none();
        let gone: BTreeSet<usize> = touched.into_iter().filter(gone).collect();
        if !gone.is_empty() {
            dropped += gone.len();
            let mut at = 0..;
            let keep = |_: &Transition| !gone.contains(&at.next().expect("a place"));
            p.tracks_mut(sheet_id).head_mut(ti).transitions.retain(keep);
        }
    }
    dropped
}

pub fn prune(p: &mut Project, sheet_id: &SheetId) -> usize {
    let (mut dropped, fps) = (0, p.rate(sheet_id));
    for ti in 0..p.tracks(sheet_id).len() {
        let track = p.tracks(sheet_id).at(ti);
        let fits: Vec<bool> = (track.transitions.iter())
            .map(|t| place_at(p, fps, track, t).is_some())
            .collect();
        if fits.iter().all(|&fits| fits) {
            continue;
        }
        let mut keep = fits.into_iter();
        let before = p.tracks(sheet_id).at(ti).transitions.len();
        p.tracks_mut(sheet_id)
            .head_mut(ti)
            .transitions
            .retain(|_| keep.next().unwrap_or(false));
        dropped += before - p.tracks(sheet_id).at(ti).transitions.len();
    }
    dropped
}

pub fn dropped(n: usize) -> String {
    format!("{n} transition(s) no longer fit their edit points and were dropped")
}
