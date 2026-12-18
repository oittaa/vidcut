use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use vidcut_project::model::MediaId;
use vidcut_project::model::SheetId;
use vidcut_project::model::TimelineId;

use vidcut_base::error::Result;
use vidcut_project::conform::{self, Rates};
use vidcut_project::model::TrackView;
use vidcut_project::model::Tracks;
use vidcut_project::model::{
    Clip, ClipId, CompositeMode, Compound, PathFollow, Picture, PictureTransition, Project,
    Section, Sheet, Timed, Track, TrackKind, Transition, Transitions,
};
use vidcut_project::nesting::{CopyIds, NESTED, Run, inside_at, seen_at, stretches};
use vidcut_project::shared::Shared;
use vidcut_project::time::Rational;
use vidcut_project::transitions;

use super::follow::attach_follows;
use super::video::{Move, Placed, Ramp, VideoPiece, plays_inside};
use super::video_plan::{middle, planned_video};
use vidcut_project::pace::{ClipPlay, Pace, at_rate};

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
        (side, over, inside): (Option<Timed<&Clip>>, (i64, i64), bool),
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

#[derive(Debug, Clone, Default)]
pub(super) struct Nest {
    pub(super) outer: Vec<Around>,
    pub(super) run: Option<Run>,
    pub(super) flat: Option<Box<Timed>>,
    pub(super) opened: usize,
    pub(super) height: Option<u32>,
    pub(super) from: Option<ClipId>,
}

pub(super) fn source_id(c: Timed<&Clip>, nest: Option<&Nest>) -> ClipId {
    nest.and_then(|n| n.from).unwrap_or(c.id)
}

pub(super) fn run_of(c: Timed<&Clip>, run: Option<Run>) -> Run {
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
}

pub(super) type Within = Vec<Inner>;

pub(super) type Nesting<'a> = (Option<&'a Nest>, &'a [Placed]);

pub(super) fn graded_nested(p: &Project, c: &Clip) -> bool {
    c.video
        && c.compound()
            .is_some_and(|id| vidcut_project::nesting::active_grade(p, id).is_some())
        && p.clip_played(c)
            .is_some_and(|k| !k.sheet().tracks.is_empty() && k.has_picture())
}

pub(super) fn visible(p: &Project, t: TrackView<'_>, c: &Clip) -> bool {
    t.video_enabled
        && c.enabled
        && c.video
        && (!c.is_block() || c.generates() || c.is_adjustment() || graded_nested(p, c))
}

fn pictures_at_on<'a>(
    p: &'a Project,
    outer_fps: Rational,
    c: &Clip,
    t: i64,
    depth: usize,
) -> Vec<Timed<&'a Clip>> {
    if depth == 0 {
        return Vec::new();
    }
    let _ = outer_fps;
    p.clip_played(c)
        .into_iter()
        .flat_map(|k| {
            k.contents()
                .tracks
                .iter()
                .filter(move |n| vidcut_project::nesting::plays_track(k, c, *n))
                .map(move |n| (k.sheet().fps, n))
        })
        .filter(|(_, n)| n.kind == TrackKind::Video)
        .filter_map(|(inner_fps, n)| {
            let x = n.clips.get(n.clip_at(t)?)?;
            shown_inside_on(p, inner_fps, n, x, t, depth).then_some(x)
        })
        .collect()
}

fn shown_inside_on(
    p: &Project,
    fps: Rational,
    n: TrackView<'_>,
    x: Timed<&Clip>,
    t: i64,
    depth: usize,
) -> bool {
    let holds = n.video_enabled && x.enabled && {
        if let Some(k) = p.clip_played(&x) {
            let play = ClipPlay::new(x.source_in, x.phase, x.pace(), k.sheet().fps.over(fps));
            let inner = play.media_frame(t - x.start, k.frames(p).max(1));
            !pictures_at_on(p, k.sheet().fps, &x, inner, depth - 1).is_empty()
        } else {
            false
        }
    };
    visible(p, n, &x) || holds
}

pub(super) fn crosses_inside(p: &Project, c: &Clip, t: i64) -> bool {
    p.clip_played(c)
        .into_iter()
        .flat_map(|k| {
            k.contents()
                .tracks
                .iter()
                .filter(move |n| vidcut_project::nesting::plays_track(k, c, *n))
                .map(move |n| (k.sheet().fps, n))
        })
        .filter(|(_, n)| n.kind == TrackKind::Video && !n.transitions.is_empty())
        .any(|(inner_fps, n)| {
            transitions::playing_on_fps(p, n, inner_fps, transitions::mixes)
                .iter()
                .any(|d| {
                    let side = |x: &Option<Timed<&Clip>>| {
                        x.is_some_and(|x| shown_inside_on(p, inner_fps, n, x, t, NESTED))
                    };
                    d.frames.0 <= t && t < d.frames.1 && (side(&d.before) || side(&d.after))
                })
        })
}

pub(super) fn mode_at(p: &Project, c: Timed<&Clip>, t: i64) -> CompositeMode {
    mode_at_on(p, p.fps(), c, t)
}

fn mode_at_on(p: &Project, fps: Rational, c: Timed<&Clip>, t: i64) -> CompositeMode {
    let own = c
        .picture
        .as_ref()
        .map_or(CompositeMode::Normal, |x| x.mode());
    let Some(k) = p.clip_played(&c) else {
        return own;
    };
    let inner_fps = k.sheet().fps;
    let play = ClipPlay::new(c.source_in, c.phase, c.pace(), inner_fps.over(fps));
    let inner = play.media_frame(t - c.start, k.frames(p).max(1));
    match pictures_at_on(p, fps, &c, inner, NESTED).as_slice() {
        [only] if own == CompositeMode::Normal && !crosses_inside(p, &c, inner) => {
            mode_at_on(p, inner_fps, *only, inner)
        }
        _ => own,
    }
}

pub(super) fn widened(c: Timed<&Clip>, (from, to): (i64, i64)) -> Timed {
    let mut wide = c.cloned();
    wide.move_head(-(c.start - from).max(0));
    wide.duration += (to - c.end()).max(0);
    wide
}

pub(super) fn without_mode(c: Timed<&Clip>) -> Option<Timed> {
    let moded = c.picture.as_ref()?.composite_mode.is_some();
    moded.then(|| {
        let mut bare = c.cloned();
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
        transition: Some(d.transition.id),
        ready: true,
        crossing: true,
        moving,
        ..Placed::default()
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
) -> Vec<(Option<Timed<&'a Clip>>, bool)> {
    [(d.before, true), (d.after, false)]
        .into_iter()
        .filter(|(_, falling)| {
            let (from, to) = span_of(d, *falling);
            from <= now && now < to
        })
        .collect()
}

pub(super) fn edges_on(p: &Project, t: TrackView<'_>) -> HashMap<ClipId, Vec<Edge>> {
    let mut edges: HashMap<ClipId, Vec<Edge>> = HashMap::new();
    if !t.clips.iter().any(|c| plays_inside(p, &c)) {
        return edges;
    }
    for d in transitions::playing(p, t, joins_compound) {
        for (side, falling) in [(d.before, true), (d.after, false)] {
            let Some(c) = side.filter(|c| plays_inside(p, c)) else {
                continue;
            };
            edges.entry(c.id).or_default().push(Edge::of(
                p,
                &d,
                falling,
                (d.before.or(d.after), span_of(&d, falling), false),
            ));
        }
    }
    edges
}

pub(super) fn joins_compound(t: &Transition) -> bool {
    transitions::kind_of(t).is_some()
}

pub(super) fn touches_compound(p: &Project, t: TrackView<'_>, x: &Transition) -> bool {
    [x.from, x.to]
        .into_iter()
        .flatten()
        .any(|id| t.clip(id).is_some_and(|c| plays_inside(p, &c)))
}

pub(super) fn nest_in<'a>(
    inner: Option<&'a Inner>,
    t: TrackView<'_>,
    c: Timed<&Clip>,
) -> Option<&'a Nest> {
    inner?.nests.get(t.clips.position_of(c)?)
}

pub(super) fn whole<'a>(nest: Option<&'a Nest>, c: Timed<&'a Clip>) -> Timed<&'a Clip> {
    (nest.and_then(|n| n.flat.as_deref()))
        .map(Timed::view)
        .unwrap_or(c)
}

pub(super) fn hollow(
    p: &Project,
    c: Timed<&Clip>,
    hollows: &HashMap<TimelineId, TimelineId>,
) -> Timed {
    let mut hollow = c.cloned();
    if let Some(id) = hollow.compound_mut()
        && let Some(&h) = hollows.get(id)
    {
        *id = h;
    }
    let mode = mode_at(p, c, c.end() - 1);
    if mode != CompositeMode::Normal {
        hollow.picture.get_or_insert_default().composite_mode = Some(mode);
    }
    hollow
}

pub(super) fn reached(
    c: Timed<&Clip>,
    sides: impl Iterator<Item = ((i64, i64), bool)>,
) -> (i64, i64) {
    sides.fold(
        (c.start, c.end()),
        |(from, to), ((a, b), falling)| match falling {
            true => (from, b),
            false => (a, to),
        },
    )
}

pub(super) fn offline(p: &Project, sheet_id: &SheetId) -> Option<Project> {
    let gone: HashSet<MediaId> = (p.media.iter())
        .filter(|m| m.removed)
        .map(|m| m.id)
        .collect();
    if gone.is_empty() {
        return None;
    }
    let mut out = p.clone();
    let open = sheet_id.compound();
    slated(out.tracks_mut(sheet_id), &gone);
    for k in out.compounds.iter_mut().filter(|k| Some(k.id) != open) {
        slated(&mut k.sheet.tracks, &gone);
    }
    Some(out)
}

pub(super) fn grouped(p: &Project, sheet_id: &SheetId) -> Option<Project> {
    let mut tracks = (p.tracks(sheet_id).iter())
        .chain(p.compounds.iter().flat_map(|k| k.sheet.tracks.iter()))
        .flat_map(|t| t.clips.iter());
    if !tracks.any(|c| vidcut_project::grade::acting(p, &c).is_some()) {
        return None;
    }
    let mut out = p.clone();
    let open = sheet_id.compound();
    joined(p, out.tracks_mut(sheet_id), p.fps());
    for k in out.compounds.iter_mut().filter(|k| Some(k.id) != open) {
        joined(p, &mut k.sheet.tracks, k.sheet.fps);
    }
    Some(out)
}

pub(super) fn joined(p: &Project, tracks: &mut Tracks, fps: Rational) {
    tracks.each_clip(
        |c| vidcut_project::grade::acting(p, &c).is_some(),
        |c| {
            let Some((pre, grade)) = vidcut_project::grade::graded(p, c, fps) else {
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

pub(super) fn slated(tracks: &mut Tracks, gone: &HashSet<MediaId>) {
    tracks.each_clip(
        |c| c.media().is_some_and(|m| gone.contains(&m)),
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

pub(super) fn expanded(p: &Project, sheet_id: &SheetId) -> Option<(Project, Within)> {
    let holds = |p: &Project| {
        p.tracks(sheet_id)
            .iter()
            .any(|t| t.clips.iter().any(|c| plays_inside(p, &c)))
    };
    if !holds(p) {
        return None;
    }
    let mut out = p.clone();
    let host_fps = out.fps();
    let mut compounds = std::mem::take(&mut out.compounds);
    let open = sheet_id.compound();
    for k in compounds.iter_mut().filter(|k| Some(k.id) != open) {
        (k.sheet.tracks).each_clip(|c| c.versions.is_some(), |c| c.versions = None);
    }
    out.compounds = compounds;
    let mut hollows = HashMap::new();
    let existing: Vec<_> = out
        .compounds
        .iter()
        .filter(|k| !k.sheet.tracks.is_empty())
        .map(|k| {
            (
                k.id,
                k.sheet.fps,
                k.sheet.drop_frame,
                k.sheet.start_tc,
                k.frames,
            )
        })
        .collect();
    for (cid, fps, drop_frame, start_tc, frames) in existing {
        let hid = out.alloc_compound_id();
        out.compounds.push(Compound {
            id: hid,
            name: String::new(),
            bin: String::new(),
            removed: true,
            sequence_id: hid.to_string(),
            frames,
            sheet: Sheet::new(fps, drop_frame, start_tc, Tracks::default()),
            kept_otio: None,
            kept: None,
            multicam: false,
            multicam_audio: Default::default(),
        });
        hollows.insert(cid, hid);
    }
    let mut within: Within = out
        .tracks(sheet_id)
        .iter()
        .map(|t| Inner {
            nests: vec![Nest::default(); t.clips.len()],
            shown: EVERY_FRAME,
        })
        .collect();
    let mut opened = 0;
    let mut copied = CopyIds::default();
    for _ in 0..NESTED {
        if !holds(&out) {
            break;
        }
        let (mut tracks, mut placed) = (Vec::new(), Vec::new());
        for (t, w) in out.tracks(sheet_id).iter().zip(&within) {
            let edges = edges_on(&out, t);
            let (mut host, mut host_within) = (t.without_clips(), Vec::new());
            let mut kept = Vec::new();
            (host.transitions).retain(|x| joins_compound(x) || !touches_compound(&out, t, x));
            let mut inner = Vec::new();
            for (c, nest) in t.clips.iter().zip(&w.nests) {
                if !plays_inside(&out, &c) {
                    kept.push(c.cloned());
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
                let (from, to) = reached(c, edges.iter().map(|e| (e.frames, e.falling)));
                let mut own_placed = Placed::of(c, own, run_of(c, nest.run));
                own_placed.clip = Some(source_id(c, Some(nest)));
                attach_follows(&out, sheet_id, c, &mut own_placed, (c.start, c.end()));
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
                        height: nest.height,
                        from: nest.from,
                    },
                    false => Nest {
                        flat: crossed.then(|| Box::new(wide.clone())),
                        height: nest.height,
                        from: nest.from,
                        ..Nest::default()
                    },
                });
                let k = out.clip_played(&c).expect("plays inside");
                let inner_fps = k.sheet().fps;
                let inner_frames = k.frames(&out);
                let height = vidcut_project::nesting::height(&out, k.id()).or(nest.height);
                let cut = stretches(wide.view(), TrackKind::Video);
                let parts: Vec<Timed<&Clip>> = match cut.is_empty() {
                    true => vec![wide.view()],
                    false => cut.iter().map(Timed::view).collect(),
                };
                let derived = vidcut_project::nesting::played_tracks(k, &c, TrackKind::Video);
                let playing = parts
                    .iter()
                    .copied()
                    .enumerate()
                    .flat_map(|part| derived.iter().map(move |n| (part, n)));
                let mut pending = Vec::new();
                for ((at, part), n) in playing {
                    let mut v = n.without_clips();
                    v.id = t.id;
                    v.video_enabled &= t.video_enabled;
                    v.render_cache &= t.render_cache;
                    let layout = inner_layout(&out, (host_fps, inner_fps, inner_frames), n, part);
                    pending.push((v, layout, at, part.start, part.end()));
                }
                let mut copies = Vec::new();
                for (mut v, layout, at, part_start, part_end) in pending {
                    let mut clips = layout.clips;
                    clips.sort_by_key(|(y, _)| y.start);
                    let (clips, nests) = (clips.into_iter())
                        .map(|(y, run)| {
                            let nest = Nest {
                                outer: chain.clone(),
                                run: Some(run),
                                flat: None,
                                opened: 0,
                                height,
                                from: Some(y.id),
                            };
                            (y, nest)
                        })
                        .unzip::<Timed, Nest, Vec<_>, Vec<_>>();
                    let held = layout.held.then_some(part_start).or(w.shown.held);
                    let shown = match w.shown.held {
                        Some(_) => Shown { held, ..w.shown },
                        None => Shown {
                            from: w.shown.from.max(from).max(part_start),
                            to: w.shown.to.min(to).min(part_end),
                            held,
                        },
                    };
                    v.transitions = layout.transitions;
                    v.clips = clips.into();
                    copies.push((at, v, Inner { nests, shown }));
                }
                inner.extend(own_ids(copies, &mut copied));
            }
            host.clips = kept.into();
            tracks.push(host);
            placed.push(Inner {
                nests: host_within,
                shown: w.shown,
            });
            for (v, chains) in inner {
                tracks.push(v);
                placed.push(chains);
            }
        }
        *out.tracks_mut(sheet_id) = tracks.into();
        within = placed;
    }
    Some((out, within))
}

struct Layout {
    clips: Vec<(Timed, Run)>,
    transitions: Transitions,
    held: bool,
}

fn own_ids(copies: Vec<(usize, Track, Inner)>, copied: &mut CopyIds) -> Vec<(Track, Inner)> {
    let mut all = Vec::with_capacity(copies.len());
    for (part, mut track, mut inner) in copies {
        let extra = split_duplicate_track_clips(&mut track, &mut inner);
        all.push((part, track, inner));
        all.extend(extra.map(|(track, inner)| (part, track, inner)));
    }
    let mut parts: HashMap<usize, HashMap<ClipId, ClipId>> = HashMap::new();
    let mut first = HashMap::new();
    for (part, track, _) in &mut all {
        let own = parts.entry(*part).or_default();
        for c in track.clips.iter_mut() {
            let id = copied.fresh();
            own.entry(c.id).or_insert(id);
            first.entry(c.id).or_insert(id);
            c.id = id;
        }
    }
    for (part, track, _) in &mut all {
        let own = &parts[part];
        let to = |id: ClipId| own.get(&id).or_else(|| first.get(&id)).copied();
        track.transitions.change(|list| {
            for x in list {
                x.from = x.from.map(|id| own.get(&id).copied().unwrap_or(id));
                x.to = x.to.map(|id| own.get(&id).copied().unwrap_or(id));
            }
        });
        let mut remap = |slot: &mut Option<PathFollow>| {
            if let Some(f) = slot.as_mut()
                && let Some(id) = to(f.clip)
            {
                f.clip = id;
            }
        };
        for c in track.clips.iter_mut().filter(|c| !c.followed().is_empty()) {
            c.each_follow_mut(&mut remap);
        }
    }
    all.into_iter()
        .map(|(_, track, inner)| (track, inner))
        .collect()
}

fn split_duplicate_track_clips(track: &mut Track, inner: &mut Inner) -> Option<(Track, Inner)> {
    let mut seen = HashSet::new();
    if track.clips.iter().all(|c| seen.insert(c.id)) {
        return None;
    }
    let mut keep = HashMap::<ClipId, usize>::new();
    for (i, c) in track.clips.iter().enumerate() {
        let held = inner.nests[i].run.is_some_and(|r| r.held);
        keep.entry(c.id)
            .and_modify(|prev| {
                if inner.nests[*prev].run.is_some_and(|r| r.held) && !held {
                    *prev = i;
                }
            })
            .or_insert(i);
    }
    let (mut kept_clips, mut kept_nests) = (Vec::new(), Vec::new());
    let (mut extra_clips, mut extra_nests) = (Vec::new(), Vec::new());
    let clips = track.clips.to_vec();
    let nests = std::mem::take(&mut inner.nests);
    for (i, (c, nest)) in clips.into_iter().zip(nests).enumerate() {
        if keep.get(&c.id).copied() == Some(i) {
            kept_clips.push(c);
            kept_nests.push(nest);
        } else {
            extra_clips.push(c);
            extra_nests.push(nest);
        }
    }
    let mut sibling = track.clone();
    sibling.clips = extra_clips.into();
    sibling.layers = Default::default();
    sibling.transitions = Transitions::default();
    track.clips = kept_clips.into();
    inner.nests = kept_nests;
    let sibling_inner = Inner {
        nests: extra_nests,
        shown: inner.shown,
    };
    Some((sibling, sibling_inner))
}

fn inner_layout(
    p: &Project,
    (host_fps, inner_fps, inner_frames): (Rational, Rational, i64),
    n: TrackView<'_>,
    c: Timed<&Clip>,
) -> Layout {
    let to_inner = inner_fps.over(host_fps);
    let to_host = host_fps.over(inner_fps);
    let play = ClipPlay::new(c.source_in, c.phase, c.pace(), to_inner);
    let (first, last) = play.shown_range(c.duration, (inner_frames > 0).then_some(inner_frames));
    let reached: Vec<(&Transition, i64)> = n
        .transitions
        .iter()
        .filter_map(|t| Some((t, transitions::place_on_fps(p, inner_fps, n, t)?)))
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
        return match reached.first() {
            Some(&(t, cut)) => held_on(n, c, t, cut, (host_fps, inner_fps, inner_frames)),
            None => Layout {
                clips: n
                    .clips
                    .iter()
                    .flat_map(|x| inside_at(x, c, host_fps, inner_fps, inner_frames))
                    .collect(),
                transitions: Transitions::default(),
                held: false,
            },
        };
    }
    let (lo, hi) = reached.iter().fold((first, last), |(lo, hi), (t, cut)| {
        (lo.min(cut - t.before), hi.max(cut + t.after))
    });
    let room = |frames: i64, part: f64, rate: Option<&f64>| {
        let v = at_rate(rate.copied().unwrap_or(speed).abs(), to_inner);
        if frames == 0 || v == 0.0 {
            0
        } else {
            ((frames as f64 + part) / v).ceil() as i64
        }
    };
    let (early, late) = (rates.first(), rates.last());
    let (near, far) = if speed > 0.0 {
        let a = (play.exact_media_pos(0.0) - first as f64).max(0.0);
        let b = (last as f64 - play.exact_media_pos(c.duration as f64)).max(0.0);
        (a, b)
    } else {
        let a = (last as f64 - play.exact_media_pos(0.0)).max(0.0);
        let b = (play.exact_media_pos(c.duration as f64) - first as f64).max(0.0);
        (a, b)
    };
    let (head, tail) = match speed > 0.0 {
        true => (room(first - lo, near, early), room(hi - last, far, late)),
        false => (room(hi - last, near, early), room(first - lo, far, late)),
    };
    let wide = (head > 0 || tail > 0).then(|| {
        let mut wide = c.cloned();
        let other = |k: i64| pace.speed_at(k) != pace.speed_at(0);
        at_own_speed(
            &mut wide,
            (1..=head).any(|k| other(-k)),
            (0..tail).any(|k| other(c.duration + k)),
            c.duration + tail,
        );
        wide.move_head(-head);
        wide.duration += tail;
        wide
    });
    let wide = wide.as_ref().map_or(c, Timed::view);
    let play_wide = ClipPlay::new(wide.source_in, wide.phase, wide.pace(), to_inner);
    let shown = |frames: i64| (at_rate(frames as f64, to_host) / speed.abs()).floor() as i64;
    let seen_in = |a: i64, b: i64| {
        (0..wide.duration)
            .filter(|&k| (a..b).contains(&play_wide.raw_media_frame(k)))
            .count() as i64
    };
    Layout {
        clips: n
            .clips
            .iter()
            .flat_map(|x| inside_at(x, wide, host_fps, inner_fps, inner_frames))
            .collect(),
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

fn held_on(
    n: TrackView<'_>,
    c: Timed<&Clip>,
    t: &Transition,
    cut: i64,
    (host_fps, inner_fps, inner_frames): (Rational, Rational, i64),
) -> Layout {
    let play = ClipPlay::new(c.source_in, c.phase, c.pace(), inner_fps.over(host_fps));
    let on = play.media_frame(0, inner_frames.max(1));
    let to_host = host_fps.over(inner_fps);
    let mut before = at_rate(t.before as f64, to_host).round() as i64;
    let mut after = at_rate(t.after as f64, to_host).round() as i64;
    if before + after < 1 {
        if t.after > 0 || t.before == 0 {
            after = 1;
        } else {
            before = 1;
        }
    }
    let into = (at_rate((on - (cut - t.before)) as f64, to_host).round() as i64)
        .clamp(0, before + after - 1);
    let a = c.start - into;
    let m = a + before;
    let side = |id: Option<ClipId>, (s, e): (i64, i64)| -> Vec<(Timed, Run)> {
        let Some(x) = id.and_then(|id| n.clip(id)) else {
            return Vec::new();
        };
        let mut at = c.cloned();
        (at.start, at.duration) = (s, e - s);
        if let Some(speed) = at.speed.as_mut() {
            speed.sections = vidcut_project::model::Speed::constant(0.0).sections;
        }
        seen_at(
            x,
            at.view(),
            (on, on + 1),
            host_fps,
            inner_fps,
            inner_frames,
        )
    };
    let clips: Vec<_> = [
        side(t.from, (a.min(m - 1), m)),
        side(t.to, (m, (m + after).max(m + 1))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut tr = t.clone();
    (tr.before, tr.after) = (before, after);
    Layout {
        clips,
        transitions: vec![tr].into(),
        held: true,
    }
}

pub(super) struct NestedFlat {
    pub(super) pieces: Arc<[VideoPiece]>,
    pub(super) grade: vidcut_project::model::Grade,
    pub(super) grade_from: i64,
    pub(super) grade_phase: f64,
    pub(super) grade_pace: Pace,
}

pub(super) fn nested_flat_pieces(
    p: &Project,
    sheet_id: &SheetId,
    whole: Timed<&Clip>,
    frames: (i64, i64),
) -> Result<NestedFlat> {
    let cid = whole.compound().expect("nested timeline clip");
    let (mut grade, inner_fps) =
        vidcut_project::nesting::active_grade(p, cid).expect("active timeline grade");
    let mut clip = widened(whole, frames);
    clip.audio = None;
    clip.picture = None;
    let mut alone = p.clone();
    let mut tracks = vidcut_project::model::Tracks::default();
    let mut track = Track::new(alone.next_id.alloc_track(), TrackKind::Video);
    track.clips = vec![clip.clone()].into();
    tracks.push(track);
    *alone.tracks_mut(sheet_id) = tracks;
    if let Some(t) = alone.timelines.iter_mut().find(|t| t.id == cid) {
        t.grade = None;
    }
    let pieces = super::plan::video_span(&alone, sheet_id, frames.0, frames.1)?;
    if let Some(r) = Rates::new(inner_fps, p.fps()) {
        grade.renumber(&r);
    }
    let (grade_from, grade_phase) =
        vidcut_project::pace::split_source_pos(clip.sound_at(frames.0 as f64));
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
            .clip_played(&clip)
            .map(|k| (k.contents().tracks.clone(), k.sheet().fps))
            .unwrap_or_else(|| (Tracks::default(), p.fps()));
        inner_tracks.each_clip(|c| c.versions.is_some(), |c| c.versions = None);
        if let Some(r) = Rates::new(tracks_fps, p.fps()) {
            conform::content(p, &mut inner_tracks, r);
        }
        *inner_p.tracks_mut(sheet_id) = inner_tracks;
        let flat = vidcut_project::layers::flattened(&inner_p, sheet_id);
        let target = flat.as_ref().unwrap_or(&inner_p);
        super::follow::resolve_grade_follows(target, sheet_id, &mut grade, (lo, hi + 1), lo, None);
    }
    Ok(NestedFlat {
        pieces: pieces.into(),
        grade,
        grade_from,
        grade_phase,
        grade_pace,
    })
}

pub(super) fn flat_pieces(
    p: &Project,
    sheet_id: &SheetId,
    t: TrackView<'_>,
    whole: Timed<&Clip>,
    frames: (i64, i64),
    height: u32,
) -> Result<Arc<[VideoPiece]>> {
    let mut clip = whole.cloned();
    clip.audio = None;
    let mut track = t.bare();
    track.clips = vec![clip].into();
    track.transitions.clear();
    let mut alone = p.clone();
    *alone.tracks_mut(sheet_id) = vec![track].into();
    let pieces = match expanded(&alone, sheet_id) {
        Some((p, within)) => planned_video(&p, sheet_id, Some(&within), height, frames)?,
        None => planned_video(&alone, sheet_id, None, height, frames)?,
    };
    Ok(pieces.into())
}

pub(super) fn outer_at(nest: Option<&Nest>, x: i64) -> Vec<Placed> {
    nest.iter()
        .flat_map(|n| &n.outer)
        .flat_map(|a| a.at(x))
        .collect()
}

pub(super) fn placed_of(
    c: Timed<&Clip>,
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
    let mut own = Placed::at(c, own.map(Shared::into_inner).unwrap_or_default(), run, x);
    own.clip = Some(source_id(c, nest));
    std::iter::once(own)
        .chain(crossed.iter().cloned())
        .chain(outer)
        .collect()
}
