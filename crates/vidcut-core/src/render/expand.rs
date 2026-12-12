use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::error::Result;
use crate::model::TrackView;
use crate::model::Tracks;
use crate::model::{
    Clip, CompositeMode, Compound, Picture, PictureTransition, Project, Section, Track, TrackKind,
    Transition, Transitions, VcaLevel,
};
use crate::otio::transitions;
use crate::shared::Shared;

use super::audio::{AudioPiece, Curve, Strip};
use super::follow::attach_follows;
use super::pace::{FRAME_SLACK, Pace, paced, paced_keys, shown_between};
use super::plan::{LaneTrack, plan_lanes};
use super::video::{Move, Placed, Ramp, Run, VideoPiece, plays_inside};
use super::video_plan::middle;

#[derive(Debug, Clone)]
pub(super) struct Edge {
    pub(super) frames: (i64, i64),
    pub(super) falling: bool,
    pub(super) smooth: bool,
    pub(super) crossing: Option<Placed>,
    pub(super) modes: (i64, Vec<CompositeMode>),
}

impl Edge {
    pub(super) fn of(
        p: &Project,
        d: &transitions::Playing,
        falling: bool,
        (side, over, inside): (Option<&Clip>, (i64, i64), bool),
    ) -> Self {
        let modes = (over.0..over.1)
            .map(|t| side.map_or(CompositeMode::Normal, |c| mode_at(p, c, t)))
            .collect();
        Self {
            frames: span_of(d, falling),
            falling,
            smooth: matches!(
                transitions::kind_of(d.transition),
                Some(PictureTransition::SmoothCut { .. })
            ),
            crossing: crossing(d, inside),
            modes: (over.0, modes),
        }
    }

    pub(super) fn ramp(&self, now: i64, held: bool) -> Ramp {
        Ramp {
            at: now - self.frames.0,
            of: self.frames.1 - self.frames.0,
            falling: self.falling,
            held,
            moved: self.crossing.as_ref().is_some_and(|c| c.moving.is_some()),
        }
    }

    pub(super) fn crossed(&self, x: i64, ramp: Ramp) -> Option<Placed> {
        let mut c = self.crossing.as_ref()?.after(x - self.frames.0);
        let (from, modes) = &self.modes;
        c.picture.composite_mode = modes
            .get((self.frames.0 + ramp.at - from) as usize)
            .copied()
            .filter(|m| *m != CompositeMode::Normal && !m.is_matte());
        Some(Placed {
            ramp: ramp.moved.then_some(Ramp {
                falling: false,
                ..ramp
            }),
            ..c
        })
    }
}

#[derive(Debug, Clone)]
pub(super) struct Around {
    pub(super) placed: Placed,
    pub(super) held: Option<i64>,
    pub(super) edges: Vec<Edge>,
    pub(super) opened: usize,
}

impl Around {
    pub(super) fn at(&self, x: i64) -> Vec<Placed> {
        let now = self.held.unwrap_or(x);
        let mut own = self.placed.after(x);
        let edge = self
            .edges
            .iter()
            .find(|e| e.frames.0 <= now && now < e.frames.1);
        let Some(edge) = edge else {
            return vec![own];
        };
        let ramp = edge.ramp(now, self.held.is_some());
        own.ramp = Some(ramp);
        let crossed = edge.crossed(x, ramp);
        if crossed.is_some() {
            own.picture.composite_mode = None;
        }
        std::iter::once(own).chain(crossed).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Fading {
    pub(super) frames: (i64, i64),
    pub(super) falling: bool,
    pub(super) curve: Curve,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Nest {
    pub(super) outer: Vec<Around>,
    pub(super) run: Option<Run>,
    pub(super) flat: Option<Box<Clip>>,
    pub(super) opened: usize,
}

pub(super) fn run_of(c: &Clip, run: Option<Run>) -> Run {
    run.unwrap_or(Run {
        at: -c.start,
        of: c.duration,
        held: false,
    })
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Shown {
    pub(super) from: i64,
    pub(super) to: i64,
    pub(super) held: Option<i64>,
}

pub(super) const EVERY_FRAME: Shown = Shown {
    from: i64::MIN,
    to: i64::MAX,
    held: None,
};

#[derive(Debug, Clone)]
pub(super) struct Inner {
    pub(super) nests: Vec<Nest>,
    pub(super) shown: Shown,
    pub(super) fades: Vec<Fading>,
    pub(super) host: Option<usize>,
    pub(super) quiet: bool,
}

pub(super) type Within = Vec<Inner>;
pub(super) type PlannedAudio = (Vec<Vec<AudioPiece>>, Vec<LaneTrack>, Vec<Strip>);

pub const NESTED: usize = 8;

pub(super) type Nesting<'a> = (Option<&'a Nest>, &'a [Placed]);

pub(super) fn graded_nested(p: &Project, c: &Clip) -> bool {
    c.video
        && c.compound
            .as_deref()
            .is_some_and(|id| crate::ops::nested::active_grade(p, id).is_some())
        && p.clip_compound(c)
            .is_some_and(|k| !k.tracks.is_empty() && k.has_picture())
}

pub(super) fn visible(p: &Project, t: TrackView<'_>, c: &Clip) -> bool {
    t.video_enabled
        && c.enabled
        && c.video
        && (!c.is_block() || c.generates() || c.adjustment || graded_nested(p, c))
}

pub(super) fn pictures_at<'a>(p: &'a Project, c: &Clip, t: i64, depth: usize) -> Vec<&'a Clip> {
    if depth == 0 {
        return Vec::new();
    }
    p.clip_compound(c)
        .into_iter()
        .flat_map(|k| {
            p.compound_tracks(k)
                .iter()
                .filter(move |n| crate::ops::compound::plays_track(k, c, *n))
        })
        .filter(|n| n.kind == TrackKind::Video)
        .filter_map(|n| {
            let x = n.clips.get(n.clip_at(t)?)?;
            shown_inside(p, n, x, t, depth).then_some(x)
        })
        .collect()
}

pub(super) fn shown_inside(p: &Project, n: TrackView<'_>, x: &Clip, t: i64, depth: usize) -> bool {
    let holds =
        n.video_enabled && x.enabled && !pictures_at(p, x, x.source_at(t), depth - 1).is_empty();
    visible(p, n, x) || holds
}

pub(super) fn crosses_inside(p: &Project, c: &Clip, t: i64) -> bool {
    p.clip_compound(c)
        .into_iter()
        .flat_map(|k| {
            p.compound_tracks(k)
                .iter()
                .filter(move |n| crate::ops::compound::plays_track(k, c, *n))
        })
        .filter(|n| n.kind == TrackKind::Video && !n.transitions.is_empty())
        .any(|n| {
            transitions::playing(p, n, transitions::mixes)
                .iter()
                .any(|d| {
                    let side =
                        |x: &Option<&Clip>| x.is_some_and(|x| shown_inside(p, n, x, t, NESTED));
                    d.frames.0 <= t && t < d.frames.1 && (side(&d.before) || side(&d.after))
                })
        })
}

pub(super) fn mode_at(p: &Project, c: &Clip, t: i64) -> CompositeMode {
    let own = c
        .picture
        .as_ref()
        .map_or(CompositeMode::Normal, |x| x.mode());
    let inner = c.source_at(t);
    match pictures_at(p, c, inner, NESTED).as_slice() {
        [only] if own == CompositeMode::Normal && !crosses_inside(p, c, inner) => {
            mode_at(p, only, inner)
        }
        _ => own,
    }
}

pub(super) fn widened(c: &Clip, (from, to): (i64, i64)) -> Clip {
    let mut wide = c.clone();
    wide.move_head(-(c.start - from).max(0));
    wide.duration += (to - c.end()).max(0);
    wide
}

pub(super) fn without_mode(c: &Clip) -> Option<Clip> {
    let moded = c.picture.as_ref()?.composite_mode.is_some();
    moded.then(|| {
        let mut bare = c.clone();
        if let Some(p) = &mut bare.picture {
            p.composite_mode = None;
        }
        bare
    })
}

pub(super) fn crossing(d: &transitions::Playing, inside: bool) -> Option<Placed> {
    let moving = Move::of(d);
    let joins = inside
        || moving.is_some()
        || transitions::dip_of(d.transition).is_some()
        || (d.before.is_some() && d.after.is_some());
    joins.then(|| Placed {
        clip: d.transition.id.clone(),
        picture: Picture::default(),
        mapped: None,
        run: None,
        source: 0,
        frame: 0,
        start: 0,
        ready: true,
        ramp: None,
        crossing: true,
        moving,
        clock: Default::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    })
}

pub(super) fn span_of(d: &transitions::Playing, falling: bool) -> (i64, i64) {
    let mid = middle(d.frames);
    match (transitions::dip_of(d.transition).is_some(), falling) {
        (false, _) => d.frames,
        (true, true) => (d.frames.0, mid),
        (true, false) => (mid, d.frames.1),
    }
}

pub(super) fn sides_at<'a>(
    d: &transitions::Playing<'a>,
    now: i64,
) -> Vec<(Option<&'a Clip>, bool)> {
    [(d.before, true), (d.after, false)]
        .into_iter()
        .filter(|(_, falling)| {
            let (from, to) = span_of(d, *falling);
            from <= now && now < to
        })
        .collect()
}

pub(super) fn edges_on(p: &Project, t: TrackView<'_>) -> HashMap<String, Vec<Edge>> {
    let mut edges: HashMap<String, Vec<Edge>> = HashMap::new();
    if !t.clips.iter().any(|c| plays_inside(p, c)) {
        return edges;
    }
    for d in transitions::playing(p, t, joins_compound) {
        for (side, falling) in [(d.before, true), (d.after, false)] {
            let Some(c) = side.filter(|c| plays_inside(p, c)) else {
                continue;
            };
            edges.entry(c.id.clone()).or_default().push(Edge::of(
                p,
                &d,
                falling,
                (d.before.or(d.after), span_of(&d, falling), false),
            ));
        }
    }
    edges
}

pub(super) fn edge_fades(p: &Project) -> HashMap<String, Vec<Fading>> {
    let mut fades: HashMap<String, Vec<Fading>> = HashMap::new();
    for t in p
        .tracks
        .iter()
        .filter(|t| t.clips.iter().any(|c| plays_inside(p, c)))
    {
        for d in transitions::cross_fades(p, t) {
            let Some((out_curve, in_curve)) = transitions::cross_fade_curves(d.transition) else {
                continue;
            };
            for (side, falling) in [(d.before, true), (d.after, false)] {
                let Some(c) = side.filter(|c| plays_inside(p, c)) else {
                    continue;
                };
                let blocks = match c.video {
                    true => p.tied(&c.id),
                    false => vec![c.id.clone()],
                };
                let fading = Fading {
                    frames: d.frames,
                    falling,
                    curve: if falling { out_curve } else { in_curve },
                };
                for block in blocks {
                    let held = fades.entry(block).or_default();
                    if !held.contains(&fading) {
                        held.push(fading);
                    }
                }
            }
        }
    }
    fades
}

pub(super) fn joins_compound(t: &Transition) -> bool {
    transitions::kind_of(t).is_some()
}

pub(super) fn touches_compound(p: &Project, t: TrackView<'_>, x: &Transition) -> bool {
    [&x.from, &x.to]
        .into_iter()
        .flatten()
        .any(|id| t.clips.iter().any(|c| &c.id == id && plays_inside(p, c)))
}

pub(super) fn nest_in<'a>(
    inner: Option<&'a Inner>,
    t: TrackView<'_>,
    c: &Clip,
) -> Option<&'a Nest> {
    inner?.nests.get(t.clips.position_of(c)?)
}

pub(super) fn whole<'a>(nest: Option<&'a Nest>, c: &'a Clip) -> &'a Clip {
    nest.and_then(|n| n.flat.as_deref()).unwrap_or(c)
}

pub(super) fn hollow(p: &Project, c: &Clip, hollows: &HashMap<String, String>) -> Clip {
    let mut hollow = c.clone();
    hollow.compound = c
        .compound
        .as_deref()
        .and_then(|id| hollows.get(id))
        .cloned();
    let mode = mode_at(p, c, c.end() - 1);
    if mode != CompositeMode::Normal {
        hollow.picture.get_or_insert_default().composite_mode = Some(mode);
    }
    hollow
}

pub(super) fn reached(c: &Clip, sides: impl Iterator<Item = ((i64, i64), bool)>) -> (i64, i64) {
    sides.fold(
        (c.start, c.end()),
        |(from, to), ((a, b), falling)| match falling {
            true => (from, b),
            false => (a, to),
        },
    )
}

pub(super) fn split_at_fades(runs: Vec<(i64, i64)>, fades: &[Fading]) -> Vec<(i64, i64)> {
    let marks: Vec<i64> = fades
        .iter()
        .flat_map(|f| [f.frames.0, f.frames.1])
        .collect();
    let mut out = Vec::new();
    for (mut x, y) in runs {
        let mut inside: Vec<i64> = marks.iter().copied().filter(|m| x < *m && *m < y).collect();
        inside.sort_unstable();
        inside.dedup();
        for m in inside {
            out.push((x, m));
            x = m;
        }
        out.push((x, y));
    }
    out
}

pub(super) fn offline(p: &Project) -> Option<Project> {
    let gone: HashSet<&str> = (p.media.iter())
        .filter(|m| m.removed)
        .map(|m| m.id.as_str())
        .collect();
    if gone.is_empty() {
        return None;
    }
    let mut out = p.clone();
    slated(&mut out.tracks, &gone);
    for k in &mut out.compounds {
        slated(&mut k.tracks, &gone);
    }
    Some(out)
}

pub(super) fn grouped(p: &Project) -> Option<Project> {
    let tracks = || {
        (p.tracks.iter())
            .chain(p.compounds.iter().flat_map(|k| k.tracks.iter()))
            .flat_map(|t| t.clips.iter())
    };
    let acts = |c: &Clip| crate::ops::color_groups::graded(p, c).is_some();
    if !tracks().any(acts) {
        return None;
    }
    let mut out = p.clone();
    joined(p, &mut out.tracks);
    for k in out.compounds.iter_mut() {
        joined(p, &mut k.tracks);
    }
    Some(out)
}

pub(super) fn joined(p: &Project, tracks: &mut Tracks) {
    let graded = |c: &Clip| crate::ops::color_groups::graded(p, c);
    tracks.each_clip(
        |c| graded(c).is_some(),
        |c| {
            let Some((pre, grade)) = graded(c) else {
                return;
            };
            c.color_group = None;
            let mut picture = c.picture.take().map(Shared::into_inner).unwrap_or_default();
            picture.pre_clip_grade = pre;
            picture.grade = grade;
            c.picture = Some(picture.into());
        },
    );
}

pub(super) fn slated(tracks: &mut Tracks, gone: &HashSet<&str>) {
    tracks.each_clip(
        |c| gone.contains(c.media.as_str()),
        |c| {
            c.audio = None;
            c.picture = (c.picture.take())
                .map(|p| Picture {
                    composite_mode: p.composite_mode,
                    opacity: p.opacity,
                    opacity_keys: p.opacity_keys.clone(),
                    ..Picture::default()
                })
                .filter(|p| !p.is_usual())
                .map(Into::into);
        },
    );
}

fn push_sound_channels(
    out: &Project,
    y: Clip,
    nest: Nest,
    channels: &[u32],
    passes: &mut Vec<Vec<(Clip, Nest)>>,
) {
    if channels.is_empty() {
        if passes.is_empty() {
            passes.push(Vec::new());
        }
        passes[0].push((y, nest));
        return;
    }
    let Some(m) = out.media(&y.media) else {
        if passes.is_empty() {
            passes.push(Vec::new());
        }
        passes[0].push((y, nest));
        return;
    };
    let mut by_stream: Vec<(u32, Vec<u32>, Vec<u32>)> = Vec::new();
    for (slot, &ch) in channels.iter().enumerate() {
        if let Some((s, sc)) = m.info.of_embedded(ch + 1) {
            if let Some((_, list, slots)) = by_stream.iter_mut().find(|(id, _, _)| *id == s) {
                list.push(sc);
                slots.push(slot as u32);
            } else {
                by_stream.push((s, vec![sc], vec![slot as u32]));
            }
        }
    }
    let multi = by_stream.len() > 1;
    for (pi, (stream, chs, slots)) in by_stream.into_iter().enumerate() {
        if passes.len() <= pi {
            passes.push(Vec::new());
        }
        let mut cp = y.clone();
        if let Some(au) = cp.audio.as_mut() {
            au.stream = stream;
            au.channels = chs;
        }
        let sequential = slots.iter().enumerate().all(|(i, &s)| s == i as u32);
        cp.sound_channels = if multi || !sequential {
            slots
        } else {
            Vec::new()
        };
        passes[pi].push((cp, nest.clone()));
    }
}

pub(super) fn expanded(p: &Project) -> Option<(Project, Within)> {
    let holds = |p: &Project| {
        p.tracks
            .iter()
            .any(|t| t.clips.iter().any(|c| plays_inside(p, c)))
    };
    let has_open_multi = p.open_compound().is_some_and(|k| k.multicam)
        && p.tracks.iter().any(|t| {
            t.kind == TrackKind::Audio
                && t.clips
                    .iter()
                    .any(|c| c.audio.is_some() && !c.sound_channels.is_empty())
        });
    if !holds(p) && !has_open_multi {
        return None;
    }
    let mut out = p.clone();
    let host_fps = out.fps();
    let mut compounds = std::mem::take(&mut out.compounds);
    for k in &mut compounds {
        if let Some(r) = crate::ops::conform::Rates::new(k.fps, host_fps) {
            for ti in 0..k.tracks.len() {
                crate::ops::conform::track(p, k.tracks.track_mut(ti), r);
            }
            k.frames = r.frame(k.frames);
            k.fps = host_fps;
        }
    }
    out.compounds = compounds;
    let mut hollows = HashMap::new();
    let existing: Vec<_> = out
        .compounds
        .iter()
        .filter(|k| !k.tracks.is_empty())
        .map(|k| (k.id.clone(), k.fps, k.drop_frame, k.start_tc, k.frames))
        .collect();
    for (cid, fps, drop_frame, start_tc, frames) in existing {
        let hid = out.alloc_compound_id();
        out.compounds.push(Compound {
            id: hid.clone(),
            name: String::new(),
            bin: String::new(),
            removed: true,
            sequence_id: hid.clone(),
            fps,
            drop_frame,
            start_tc,
            frames,
            tracks: Tracks::default(),
            marks: Default::default(),
            markers: Vec::new(),
            kept_otio: None,
            multicam: false,
            multicam_audio: Default::default(),
        });
        hollows.insert(cid, hid);
    }
    let mut within: Within = out
        .tracks
        .iter()
        .map(|t| Inner {
            nests: vec![Nest::default(); t.clips.len()],
            shown: EVERY_FRAME,
            fades: Vec::new(),
            host: None,
            quiet: false,
        })
        .collect();
    let mut opened = 0;
    for _ in 0..NESTED {
        if !holds(&out) {
            break;
        }
        let (mut tracks, mut placed) = (Vec::new(), Vec::new());
        let mut moved = Vec::with_capacity(out.tracks.len());
        let fades = edge_fades(&out);
        for (t, w) in out.tracks.iter().zip(&within) {
            let at = tracks.len();
            moved.push(at);
            let edges = edges_on(&out, t);
            let (mut host, mut host_within) = (t.without_clips(), Vec::new());
            let mut kept = Vec::new();
            host.transitions.retain(|x| {
                t.kind == TrackKind::Audio || joins_compound(x) || !touches_compound(&out, t, x)
            });
            let mut inner = Vec::new();
            for (c, nest) in t.clips.iter().zip(&w.nests) {
                if !plays_inside(&out, c) {
                    kept.push(c.clone());
                    host_within.push(nest.clone());
                    continue;
                }
                if !c.enabled {
                    continue;
                }
                kept.push(hollow(&out, c, &hollows));
                opened += 1;
                let own = c.picture.as_deref().cloned().unwrap_or_default();
                let edges = edges.get(&c.id).cloned().unwrap_or_default();
                let smooth = edges.iter().any(|e| e.smooth);
                let crossed = !edges.is_empty();
                let fading = fades.get(&c.id).cloned().unwrap_or_default();
                let (from, to) = reached(
                    c,
                    edges
                        .iter()
                        .map(|e| (e.frames, e.falling))
                        .chain(fading.iter().map(|f| (f.frames, f.falling))),
                );
                let mut own_placed = Placed::of(c, own, run_of(c, nest.run));
                attach_follows(&out, c, &mut own_placed, (c.start, c.end()));
                let chain: Vec<Around> = std::iter::once(Around {
                    placed: own_placed,
                    held: w.shown.held,
                    edges,
                    opened,
                })
                .chain(nest.outer.iter().cloned())
                .collect();
                let (head, tail) = ((c.start - from).max(0), (to - c.end()).max(0));
                let wide = widened(c, (c.start - head, c.end() + tail));
                let wide = &wide;
                host_within.push(match smooth {
                    true => Nest {
                        outer: nest.outer.clone(),
                        run: nest.run,
                        flat: Some(Box::new(wide.clone())),
                        opened,
                    },
                    false => Nest {
                        flat: crossed.then(|| Box::new(wide.clone())),
                        ..Nest::default()
                    },
                });
                let k = out.clip_compound(c).expect("plays inside");
                let cut = stretches(wide, t.kind);
                let parts = if cut.is_empty() {
                    std::slice::from_ref(wide)
                } else {
                    cut.as_slice()
                };
                let derived = crate::ops::compound::played_tracks(k, c, t.kind);
                let inner_solo = derived.iter().any(|n| n.solo);
                let host = out.vca_level(t.vca.as_deref());
                let playing = parts
                    .iter()
                    .flat_map(|part| derived.iter().map(move |n| (part, n)));
                for (part, n) in playing {
                    let mut v = n.without_clips();
                    v.id = t.id.clone();
                    v.duck = None;
                    if let Some(d) = v.dynamics.as_mut() {
                        d.sidechain.on = false;
                    }
                    v.muted |= out.held_muted(t)
                        || host.muted
                        || !n.in_mix(n.muted, VcaLevel::default(), inner_solo);
                    v.solo = t.solo || host.solo;
                    v.solo_safe = t.solo_safe;
                    v.video_enabled &= t.video_enabled;
                    v.render_cache &= t.render_cache;
                    if k.multicam && t.kind == TrackKind::Audio {
                        v.format = t.format;
                    }
                    let laid = inner_layout(&out, n, part);
                    let mut passes: Vec<Vec<(Clip, Nest)>> = Vec::new();
                    if k.multicam && t.kind == TrackKind::Audio {
                        for (y, run) in laid.clips {
                            let nest = Nest {
                                outer: chain.clone(),
                                run: Some(run),
                                flat: None,
                                opened: 0,
                            };
                            let chs: Vec<u32> = if !c.sound_channels.is_empty() {
                                c.sound_channels.clone()
                            } else {
                                y.sound_channels.clone()
                            };
                            push_sound_channels(&out, y, nest, &chs, &mut passes);
                        }
                    } else {
                        let clips: Vec<(Clip, Nest)> = laid
                            .clips
                            .into_iter()
                            .map(|(y, run)| {
                                let nest = Nest {
                                    outer: chain.clone(),
                                    run: Some(run),
                                    flat: None,
                                    opened: 0,
                                };
                                (y, nest)
                            })
                            .collect();
                        passes.push(clips);
                    }
                    let held = laid.held.then_some(part.start).or(w.shown.held);
                    let shown = match w.shown.held {
                        Some(_) => Shown { held, ..w.shown },
                        None => Shown {
                            from: w.shown.from.max(from).max(part.start),
                            to: w.shown.to.min(to).min(part.end()),
                            held,
                        },
                    };
                    let fades: Vec<Fading> = w.fades.iter().chain(&fading).copied().collect();
                    let quiet = !n.in_mix(n.muted, VcaLevel::default(), inner_solo);
                    for mut clips in passes {
                        let mut track_pass = v.clone();
                        track_pass.transitions = laid.transitions.clone();
                        clips.sort_by_key(|(y, _)| y.start);
                        let (clips, nests): (Vec<Clip>, _) = clips.into_iter().unzip();
                        track_pass.clips = clips.into();
                        inner.push((
                            track_pass,
                            Inner {
                                nests,
                                shown,
                                fades: fades.clone(),
                                host: Some(at),
                                quiet,
                            },
                        ));
                    }
                }
            }
            host.clips = kept.into();
            tracks.push(host);
            placed.push(Inner {
                nests: host_within,
                shown: w.shown,
                fades: w.fades.clone(),
                host: w.host.map(|h| moved[h]),
                quiet: w.quiet,
            });
            for (v, chains) in inner {
                tracks.push(v);
                placed.push(chains);
            }
        }
        out.tracks = tracks.into();
        within = placed;
    }
    if has_open_multi {
        let mut tracks = Vec::new();
        let mut placed = Vec::new();
        let mut moved = vec![0usize; out.tracks.len()];
        for (ti, t) in out.tracks.iter().enumerate() {
            let w = &within[ti];
            let at = tracks.len();
            moved[ti] = at;
            if w.host.is_some()
                || t.kind != TrackKind::Audio
                || !t
                    .clips
                    .iter()
                    .any(|c| c.audio.is_some() && !c.sound_channels.is_empty())
            {
                tracks.push(t.to_track());
                placed.push(Inner {
                    host: w.host.map(|h| moved[h]),
                    ..w.clone()
                });
                continue;
            }
            let mut passes: Vec<Vec<(Clip, Nest)>> = Vec::new();
            for (ci, y) in t.clips.iter().enumerate() {
                let nest = w.nests.get(ci).cloned().unwrap_or_default();
                let chs = y.sound_channels.clone();
                push_sound_channels(&out, y.clone(), nest, &chs, &mut passes);
            }
            let mut host = t.without_clips();
            let mut iter = passes.into_iter();
            let mut host_nests = Vec::new();
            if let Some(mut first) = iter.next() {
                first.sort_by_key(|(y, _)| y.start);
                let (clips, nests): (Vec<Clip>, _) = first.into_iter().unzip();
                host.clips = clips.into();
                host_nests = nests;
            }
            tracks.push(host);
            placed.push(Inner {
                nests: host_nests,
                host: None,
                ..w.clone()
            });
            for mut extra in iter {
                extra.sort_by_key(|(y, _)| y.start);
                let (clips, nests): (Vec<Clip>, _) = extra.into_iter().unzip();
                let mut tr = t.without_clips();
                tr.clips = clips.into();
                tracks.push(tr);
                placed.push(Inner {
                    nests,
                    shown: w.shown,
                    fades: w.fades.clone(),
                    host: Some(at),
                    quiet: w.quiet,
                });
            }
        }
        out.tracks = tracks.into();
        within = placed;
    }
    Some((out, within))
}

pub(crate) fn stretches(c: &Clip, kind: TrackKind) -> Vec<Clip> {
    if c.constant_speed().is_some() {
        return Vec::new();
    }
    let pace = c.pace();
    let mut spans: Vec<(i64, i64)> = Vec::new();
    let mut way = 0.0;
    for (a, b) in c.runs(c.start, c.end()) {
        let v = pace.rate(a - c.start);
        match spans.last_mut() {
            Some((_, end)) if kind == TrackKind::Audio && v * way >= 0.0 => *end = b,
            _ => {
                spans.push((a, b));
                way = 0.0;
            }
        }
        if v != 0.0 {
            way = v;
        }
    }
    spans
        .into_iter()
        .map(|(a, b)| {
            let mut part = c.clone();
            part.move_head(a - c.start);
            part.duration = b - a;
            part
        })
        .collect()
}

struct Laid {
    clips: Vec<(Clip, Run)>,
    transitions: Transitions,
    held: bool,
}

fn inner_layout(p: &Project, n: TrackView<'_>, c: &Clip) -> Laid {
    let (first, last) = c.shown();
    let reached: Vec<(&Transition, i64)> = n
        .transitions
        .iter()
        .filter_map(|t| Some((t, transitions::place(p, n, t)?)))
        .filter(|(t, cut)| cut - t.before < last && cut + t.after > first)
        .collect();
    let pace = c.pace();
    let rates: Vec<f64> = c
        .runs(c.start, c.end())
        .iter()
        .map(|(a, _)| pace.rate(a - c.start))
        .collect();
    let speed = rates.iter().copied().find(|v| *v != 0.0).unwrap_or(0.0);
    if speed == 0.0 {
        return match reached.first().filter(|_| n.kind == TrackKind::Video) {
            Some(&(t, cut)) => held_on(n, c, t, cut),
            None => Laid {
                clips: n.clips.iter().filter_map(|x| inside(x, c)).collect(),
                transitions: Transitions::default(),
                held: false,
            },
        };
    }
    let (lo, hi) = reached.iter().fold((first, last), |(lo, hi), (t, cut)| {
        (lo.min(cut - t.before), hi.max(cut + t.after))
    });
    let room =
        |frames: i64, part: f64, rate: Option<&f64>| match (frames, rate.copied().unwrap_or(speed))
        {
            (0, _) | (_, 0.0) => 0,
            (n, v) => ((n as f64 + part) / v.abs()).ceil() as i64,
        };
    let (early, late) = (rates.first(), rates.last());
    let (near, far) = match n.kind {
        TrackKind::Video if speed > 0.0 => {
            let past = |k: i64| {
                let u = pace.skip + k;
                let rest = pace.position(u as f64) - pace.frame(u) as f64;
                if rest > FRAME_SLACK { rest } else { 0.0 }
            };
            let step = late.copied().unwrap_or(speed);
            (past(0), (1.0 - past(c.duration - 1) - step).max(0.0))
        }
        _ => (0.0, 0.0),
    };
    let (head, tail) = match speed > 0.0 {
        true => (room(first - lo, near, early), room(hi - last, far, late)),
        false => (room(hi - last, 0.0, early), room(first - lo, 0.0, late)),
    };
    let wide = (head > 0 || tail > 0).then(|| {
        let mut wide = c.clone();
        if n.kind == TrackKind::Video {
            let other = |k: i64| pace.speed_at(k) != pace.speed_at(0);
            at_own_speed(
                &mut wide,
                (1..=head).any(|k| other(-k)),
                (0..tail).any(|k| other(c.duration + k)),
                c.duration + tail,
            );
        }
        wide.move_head(-head);
        wide.duration += tail;
        wide
    });
    let wide = wide.as_ref().unwrap_or(c);
    let shown = |frames: i64| (frames as f64 / speed.abs()).floor() as i64;
    let seen_in = |a: i64, b: i64| {
        (0..wide.duration)
            .filter(|&k| (a..b).contains(&wide.source_at(wide.start + k)))
            .count() as i64
    };
    Laid {
        clips: n.clips.iter().filter_map(|x| inside(x, wide)).collect(),
        transitions: reached
            .into_iter()
            .map(|(t, cut)| {
                let mut t = t.clone();
                (t.before, t.after) = if rates.len() > 1 {
                    (seen_in(cut - t.before, cut), seen_in(cut, cut + t.after))
                } else {
                    (shown(t.before), shown(t.after))
                };
                if speed < 0.0 {
                    std::mem::swap(&mut t.from, &mut t.to);
                    std::mem::swap(&mut t.before, &mut t.after);
                }
                t
            })
            .collect(),
        held: false,
    }
}

fn at_own_speed(c: &mut Clip, back: bool, on: bool, reach: i64) {
    let pace = c.pace();
    let Some(s) = c.speed.as_mut().filter(|_| back || on) else {
        return;
    };
    let own = Section {
        at: s.skip,
        from: pace.position(s.skip as f64),
        speed: pace.rate(0),
        ease: None,
    };
    let earlier = s.sections.iter().filter(|x| !back && x.at < own.at);
    let later = s.sections.iter().filter(|x| !on && x.at > own.at);
    let mut sections: Vec<Section> = earlier.chain([&own]).chain(later).copied().collect();
    if sections.len() == 1 {
        sections.push(Section {
            at: own.at + reach,
            from: own.from + reach as f64 * own.speed,
            ..own
        });
    }
    s.sections = sections.into();
}

fn held_on(n: TrackView<'_>, c: &Clip, t: &Transition, cut: i64) -> Laid {
    let on = c.source_at(c.start);
    let a = c.start - (on - (cut - t.before));
    let m = a + t.before;
    let side = |id: &Option<String>, (s, e): (i64, i64)| {
        let x = n.clip(id.as_ref()?)?;
        let mut at = c.clone();
        (at.start, at.duration) = (s, e - s);
        if let Some(speed) = at.speed.as_mut() {
            speed.sections = crate::model::Speed::constant(0.0).sections;
        }
        seen(x, &at, (on, on + 1))
    };
    let clips = [
        side(&t.from, (a.min(m - 1), m)),
        side(&t.to, (m, (m + t.after).max(m + 1))),
    ];
    Laid {
        clips: clips.into_iter().flatten().collect(),
        transitions: vec![t.clone()].into(),
        held: true,
    }
}

pub(super) fn nested_flat_pieces(
    p: &Project,
    whole: &Clip,
    frames: (i64, i64),
) -> Result<(Arc<[VideoPiece]>, crate::model::Grade, i64, Pace)> {
    let cid = whole.compound.as_deref().expect("nested timeline clip");
    let (mut grade, inner_fps) =
        crate::ops::nested::active_grade(p, cid).expect("active timeline grade");
    let mut clip = widened(whole, frames);
    clip.audio = None;
    clip.picture = None;
    let mut track = Track::new(crate::ops::MAIN, TrackKind::Video);
    track.clips = vec![clip.clone()].into();
    let mut alone = p.clone();
    alone.tracks = vec![track].into();
    if let Some(t) = alone.timelines.iter_mut().find(|t| t.id == cid) {
        t.grade = None;
    }
    let pieces = super::plan::video_span(&alone, frames.0, frames.1)?;
    if let Some(r) = crate::ops::conform::Rates::new(inner_fps, p.fps()) {
        grade.map_key_frames(|f| r.frame(f));
        grade.visit_nodes_mut(&mut |d| {
            for w in &mut d.windows {
                if let Some(f) = w.follow.as_mut() {
                    f.reference = f.reference.map(|t| r.frame(t));
                }
            }
        });
    }
    let grade_from = clip.source_at(frames.0);
    let grade_pace = clip.pace().after(frames.0 - clip.start);
    let (mut lo, mut hi) = (i64::MAX, i64::MIN);
    for (a, b) in clip.runs(frames.0, frames.1) {
        for s in [clip.source_at(a), clip.source_at(b - 1)] {
            (lo, hi) = (lo.min(s), hi.max(s));
        }
    }
    if lo <= hi {
        let mut inner_p = p.clone();
        let (mut inner_tracks, tracks_fps) = p
            .clip_compound(&clip)
            .map(|k| (p.compound_tracks(k).clone(), k.fps))
            .unwrap_or_else(|| (Tracks::default(), p.fps()));
        if let Some(r) = crate::ops::conform::Rates::new(tracks_fps, p.fps()) {
            for ti in 0..inner_tracks.len() {
                crate::ops::conform::track(p, inner_tracks.track_mut(ti), r);
            }
        }
        inner_p.tracks = inner_tracks;
        let flat = crate::ops::layers::flattened(&inner_p);
        let target = flat.as_ref().unwrap_or(&inner_p);
        super::follow::resolve_grade_follows(target, &mut grade, (lo, hi + 1), lo, None);
    }
    Ok((pieces.into(), grade, grade_from, grade_pace))
}

pub(super) fn flat_pieces(
    p: &Project,
    t: TrackView<'_>,
    whole: &Clip,
    frames: (i64, i64),
) -> Result<Arc<[VideoPiece]>> {
    let mut clip = whole.clone();
    clip.audio = None;
    let mut track = t.bare();
    track.clips = vec![clip].into();
    track.transitions.clear();
    let mut alone = p.clone();
    alone.tracks = vec![track].into();
    let (plan, _) = plan_lanes(&alone, frames.0, frames.1, false)?;
    Ok(plan.video.into())
}

pub(super) fn outer_at(nest: Option<&Nest>, x: i64) -> Vec<Placed> {
    nest.iter()
        .flat_map(|n| &n.outer)
        .flat_map(|a| a.at(x))
        .collect()
}

pub(super) fn placed_of(
    c: &Clip,
    nest: Option<&Nest>,
    fills: bool,
    crossed: &[Placed],
    x: i64,
) -> Vec<Placed> {
    let outer = outer_at(nest, x);
    let own = c.picture.clone().filter(|x| !x.is_usual());
    if own.is_none() && outer.is_empty() && fills && crossed.is_empty() {
        return Vec::new();
    }
    let run = run_of(c, nest.and_then(|n| n.run)).after(x);
    let own = Placed::at(c, own.map(Shared::into_inner).unwrap_or_default(), run, x);
    std::iter::once(own)
        .chain(crossed.iter().cloned())
        .chain(outer)
        .collect()
}

pub(crate) fn inside(x: &Clip, c: &Clip) -> Option<(Clip, Run)> {
    seen(x, c, (x.start, x.end()))
}

pub(super) fn seen(x: &Clip, c: &Clip, (lo, hi): (i64, i64)) -> Option<(Clip, Run)> {
    if c.speed.is_some() {
        let speed = c.pace().rate(0);
        let (k0, k1) = shown_between(c, lo, hi)?;
        let mut y = x.clone();
        let walked = c.source_at(c.start + k0) - x.start;
        y.walk(walked);
        let first_key = y.content_at(y.start);
        (y.start, y.duration) = (c.start + k0, k1 - k0);
        let own = y.speed.take();
        y.speed = paced(c, own.as_ref(), k0);
        paced_keys(&mut y, c, k0, first_key);
        let run = if speed == 0.0 {
            Run {
                at: walked,
                of: x.duration,
                held: true,
            }
        } else {
            let of = (x.duration as f64 / speed).round() as i64;
            Run {
                at: (walked as f64 / speed).round() as i64 - y.start,
                of: if of == 0 { speed.signum() as i64 } else { of },
                held: false,
            }
        };
        return Some((y, run));
    }
    let (first, last) = (c.source_in, c.source_in + c.duration);
    let (s, e) = (lo.max(first), hi.min(last));
    if e <= s {
        return None;
    }
    let mut y = x.clone();
    y.walk(s - x.start);
    y.start = c.start + s - first;
    y.duration = e - s;
    let run = Run {
        at: s - x.start - y.start,
        of: x.duration,
        held: false,
    };
    Some((y, run))
}
