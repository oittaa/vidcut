use vidcut_project::error::Result;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    Clip, ClipRetime, ClipScaling, Media, Picture, Project, Retime, SmoothMode, Timed, TrackKind,
    TrackView, upscale_of,
};
use vidcut_project::nesting::Run;
use vidcut_project::transitions;

use super::expand::{
    EVERY_FRAME, Edge, Inner, Laid, Nest, Nesting, Shown, Within, flat_pieces, graded_nested,
    mode_at, nest_in, nested_flat_pieces, outer_at, placed_of, sides_at, visible, whole, widened,
    without_mode,
};
use super::follow::{Mates, attach_beside};
use super::video::{
    Generated, Over, Placed, Ramp, ShownTitle, Smooth, VideoPiece, clip_file, image_of, mattes_of,
    origin_of, push_video, raw_for,
};
use vidcut_project::pace::{Pace, per_frame, retime_of, split_source_pos};

enum Layer {
    Picture(VideoPiece, Option<Ramp>),
    Smoothed(VideoPiece, Ramp, Smooth),
}

impl Layer {
    fn inside(&self, outer: &[Placed]) -> bool {
        match self {
            Layer::Picture(piece, _) => {
                let placed = piece.placed();
                placed.len() > outer.len() && placed.ends_with(outer)
            }
            Layer::Smoothed(..) => false,
        }
    }
}

fn hide_inside(outer: &[Placed], stack: &mut Vec<Layer>) {
    match outer.iter().position(|p| !p.keeps_cover()) {
        Some(n) => stack.retain(|l| !l.inside(&outer[n..])),
        None => stack.clear(),
    }
}

#[derive(Default)]
struct Drawn {
    flat: Vec<usize>,
    hides: Option<Vec<Placed>>,
    layers: Vec<Layer>,
}

fn around(piece: &VideoPiece) -> Vec<Placed> {
    piece.placed().get(1..).unwrap_or_default().to_vec()
}

fn uncovered(drawn: Vec<(&VideoLane, Drawn)>) -> Vec<Layer> {
    let flat: Vec<usize> = drawn.iter().flat_map(|(_, d)| d.flat.clone()).collect();
    let mut stack = Vec::new();
    for (lane, d) in drawn {
        if lane.drawn_flat(&flat) {
            continue;
        }
        if let Some(outer) = d.hides {
            hide_inside(&outer, &mut stack);
        }
        stack.extend(d.layers);
    }
    stack
}

pub(super) fn middle((start, end): (i64, i64)) -> i64 {
    start + (end - start) / 2
}

pub(super) struct VideoLane<'a> {
    pub(super) track: TrackView<'a>,
    pub(super) inner: Option<&'a Inner>,
    pub(super) played: Vec<transitions::Playing<'a>>,
}

impl VideoLane<'_> {
    pub(super) fn window(&self) -> Shown {
        self.inner.map_or(EVERY_FRAME, |i| i.shown)
    }

    pub(super) fn drawn_flat(&self, flat: &[usize]) -> bool {
        let nests = self.inner.filter(|_| !flat.is_empty()).map(|i| &i.nests);
        (nests.into_iter().flatten())
            .flat_map(|n| &n.outer)
            .any(|a| flat.contains(&a.opened))
    }
}

pub(super) fn planned_video(
    p: &Project,
    sheet_id: &SheetId,
    within: Option<&Within>,
    height: u32,
    (a, b): (i64, i64),
) -> Result<Vec<VideoPiece>> {
    let lanes = lanes_of(p, sheet_id, within);
    pieces_between(
        sheet_id,
        (p, within),
        &lanes,
        height,
        &cuts_of(p, &lanes, (a, b)),
    )
}

pub(super) fn lanes_of<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    within: Option<&'a Within>,
) -> Vec<VideoLane<'a>> {
    (p.tracks(sheet_id).iter().enumerate())
        .filter(|(_, t)| t.kind == TrackKind::Video)
        .map(|(i, t)| VideoLane {
            track: t,
            inner: within.and_then(|w| w.get(i)),
            played: transitions::playing(p, t, transitions::mixes),
        })
        .collect()
}

pub(super) fn pieces_between(
    sheet_id: &SheetId,
    (p, within): (&Project, Option<&Within>),
    lanes: &[VideoLane],
    height: u32,
    cuts: &[i64],
) -> Result<Vec<VideoPiece>> {
    let plan = VideoPlan { p, within, height };
    let mut video = Vec::new();
    for w in cuts.windows(2) {
        let (x, y) = (w[0], w[1]);
        let mut drawn = Vec::new();
        for lane in lanes {
            let window = lane.window();
            if x < window.from || x >= window.to {
                continue;
            }
            let span = Span {
                plan: &plan,
                lane,
                x,
                y,
                now: window.held.unwrap_or(x),
                held: window.held.is_some(),
            };
            drawn.push((lane, span.pictures(sheet_id)?));
        }
        push_video(&mut video, piece_of(uncovered(drawn), y - x));
    }
    Ok(video)
}

pub(super) fn cuts_of(p: &Project, lanes: &[VideoLane], (a, b): (i64, i64)) -> Vec<i64> {
    let mut cuts = vec![a, b];
    for lane in lanes {
        let (t, inner) = (lane.track, lane.inner);
        let shown = lane.window();
        let (from, to) = (a.max(shown.from), b.min(shown.to));
        if to <= from {
            continue;
        }
        cuts.extend([from, to]);
        for c in t
            .clips
            .iter()
            .filter(|c| c.end() > from && c.start < to && visible(p, t, c))
        {
            cuts.push(c.start.max(from));
            cuts.push(c.end().min(to));
            for (s, _) in c.runs(c.start.max(from), c.end().min(to)) {
                cuts.push(s);
            }
        }
        for d in &lane.played {
            cuts.extend([d.frames.0, d.frames.1].map(|f| f.clamp(from, to)));
            if transitions::dip_of(d.transition).is_some() {
                cuts.push(middle(d.frames).clamp(from, to));
            }
            if let Some(c) = d.before.or(d.after).map(|c| whole(nest_in(inner, t, c), c)) {
                cuts.extend(
                    ((from + 1).max(d.frames.0 + 1)..to.min(d.frames.1)).filter(|&f| {
                        p.clip_played(&c).is_some() && mode_at(p, c, f) != mode_at(p, c, f - 1)
                    }),
                );
            }
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts
}

pub(super) fn covers(piece: &VideoPiece) -> bool {
    piece.placed().is_empty()
        && !matches!(
            piece,
            VideoPiece::Flat { .. } | VideoPiece::Adjustment { .. }
        )
}

fn piece_of(stack: Vec<Layer>, frames: i64) -> VideoPiece {
    let mut piece = VideoPiece::black(frames);
    for layer in stack {
        piece = match layer {
            Layer::Picture(shown, None) if covers(&shown) => shown,
            Layer::Picture(shown, ramp) => piece.with_over(Over {
                piece: shown,
                ramp,
                smooth: None,
            }),
            Layer::Smoothed(shown, ramp, smooth) => piece.with_over(Over {
                piece: shown,
                ramp: Some(ramp),
                smooth: Some(smooth),
            }),
        };
    }
    piece
}

struct VideoPlan<'a> {
    p: &'a Project,
    within: Option<&'a Within>,
    height: u32,
}

impl VideoPlan<'_> {
    fn height(&self, nest: Option<&Nest>) -> u32 {
        nest.and_then(|n| n.height).unwrap_or(self.height)
    }

    fn fills(&self, c: &Clip) -> bool {
        let s = &self.p.flat_settings();
        let media = self.p.clip_media(c);
        c.picture.as_deref().is_none_or(Picture::is_usual)
            && media.is_none_or(|m| self.mapped(c, m).is_none())
            && (c.draws()
                || media.is_some_and(|m| vidcut_project::place::fills(m, (s.width, s.height))))
    }

    fn mapped(&self, c: &Clip, m: &Media) -> Option<[f64; 2]> {
        let v = m.info.video.as_ref()?;
        let own = c
            .picture
            .as_ref()
            .map_or(ClipScaling::Project, |x| x.scaling);
        let frame = (self.p.width(), self.p.height());
        vidcut_project::place::map_of(v, own.or(self.p.scaling()), frame)
    }

    fn finish_placed(
        &self,
        sheet_id: &SheetId,
        (c, laid): (Timed<&Clip>, Laid),
        placed: &mut [Placed],
        span: (i64, i64),
    ) {
        if let Some(own) = placed.first_mut().filter(|o| o.clip == Some(c.id)) {
            let within = self.within.map(|within| (within, laid));
            attach_beside(sheet_id, Mates { p: self.p, within }, c, own, span);
        }
    }

    fn picture(
        &self,
        sheet_id: &SheetId,
        (c, laid): (Timed<&Clip>, Laid),
        (nest, crossed): Nesting,
        x: i64,
        y: i64,
    ) -> Result<VideoPiece> {
        if graded_nested(self.p, &c) {
            let nested = nested_flat_pieces(self.p, sheet_id, c, (x, y))?;
            let mut placed = placed_of(c, nest, true, crossed, x);
            if let Some(own) = placed.first_mut().filter(|o| o.clip == Some(c.id)) {
                let g = c.picture.as_ref().and_then(|p| p.grade.as_ref());
                own.mattes = mattes_of(self.p, g);
            }
            self.finish_placed(sheet_id, (c, laid), &mut placed, (x, y));
            return Ok(VideoPiece::Flat {
                frames: y - x,
                pieces: nested.pieces,
                skip: 0,
                placed,
                excluded: false,
                timeline_grade: Some(Box::new(nested.grade)),
                grade_from: nested.grade_from,
                grade_phase: nested.grade_phase,
                grade_pace: nested.grade_pace,
            });
        }
        if c.is_adjustment() {
            let mut placed = placed_of(c, nest, false, crossed, x);
            self.finish_placed(sheet_id, (c, laid), &mut placed, (x, y));
            return Ok(VideoPiece::Adjustment {
                frames: y - x,
                placed,
                excluded: false,
            });
        }
        let s = &self.p.flat_settings();
        let fills = self.fills(&c);
        if let Some(title) = c.title() {
            let keyed = title.is_keyed() || title.moves();
            let run = nest.and_then(|n| n.run).filter(|r| r.held).unwrap_or(Run {
                at: x - c.start,
                of: c.duration,
                held: false,
            });
            let still = Run {
                at: 0,
                of: 0,
                held: false,
            };
            let shown = ShownTitle {
                title: title.clone(),
                height: self.height(nest),
                run: if keyed { run } else { still },
                source_in: if keyed { c.source_in } else { 0 },
            };
            let mut placed = placed_of(c, nest, fills, crossed, x);
            self.finish_placed(sheet_id, (c, laid), &mut placed, (x, y));
            return Ok(VideoPiece::Generated {
                frames: y - x,
                picture: Generated::Title(Box::new(shown)),
                placed,
                excluded: false,
            });
        }
        let drawn = c.generator();
        if let Some(picture) = drawn.and_then(|g| Generated::of(g, c.content_at(x))) {
            let mut placed = placed_of(c, nest, fills, crossed, x);
            self.finish_placed(sheet_id, (c, laid), &mut placed, (x, y));
            return Ok(VideoPiece::Generated {
                frames: y - x,
                picture,
                placed,
                excluded: false,
            });
        }
        let m = clip_file(self.p, &c)?;
        if m.removed {
            return Ok(VideoPiece::Generated {
                frames: y - x,
                picture: Generated::Offline,
                placed: placed_of(c, nest, true, crossed, x),
                excluded: false,
            });
        }
        let (path, origin) = origin_of(m);
        let mut placed = placed_of(c, nest, fills, crossed, x);
        if let Some(own) = placed.first_mut().filter(|o| o.clip == Some(c.id)) {
            own.mapped = self.mapped(&c, m);
            let grade = c.picture.as_ref().and_then(|p| p.grade.as_ref());
            own.mattes = mattes_of(self.p, grade);
        }
        self.finish_placed(sheet_id, (c, laid), &mut placed, (x, y));
        let per = per_frame(m, self.p.settings.fps, s.fps);
        let off = c.play().at_offset(x - c.start, per);
        let (source_frame, phase) = split_source_pos(off.start);
        let media_frames = (!m.is_still()).then(|| self.p.clip_frames(m).max(1));
        Ok(VideoPiece::Source {
            media: Some(m.id),
            path,
            origin,
            source_frame,
            phase,
            per_frame: per,
            media_frames,
            frames: y - x,
            image: image_of(m),
            pace: off.pace,
            color_space: m.color_space,
            alpha_mode: m.alpha_mode,
            upscale: upscale_of(m.upscale, s),
            retime: retime_of(c, x, m, s),
            placed,
            cache: c.render_cache,
            excluded: false,
            made: None,
            input_lut: m.input_lut.clone().or_else(|| s.input_lut.clone()),
            camera_raw: raw_for(&s.camera_raw, c.camera_raw.as_ref(), m),
        })
    }
}

struct Span<'a> {
    plan: &'a VideoPlan<'a>,
    lane: &'a VideoLane<'a>,
    x: i64,
    y: i64,
    now: i64,
    held: bool,
}

impl<'a> Span<'a> {
    fn nest_of(&self, c: Timed<&Clip>) -> Option<&'a Nest> {
        nest_in(self.lane.inner, self.lane.track, c)
    }

    fn playing(&self) -> Option<&'a transitions::Playing<'a>> {
        let played = &self.lane.played;
        let at = played.partition_point(|d| d.frames.1 <= self.now);
        played.get(at).filter(|d| d.frames.0 <= self.now)
    }

    fn laid(
        &self,
        sheet_id: &SheetId,
        c: Timed<&Clip>,
        nest: Option<&Nest>,
        crossed: &[Placed],
    ) -> Result<VideoPiece> {
        let laid = self.lane.inner.map_or_else(Laid::default, |i| i.laid);
        let mut piece =
            (self.plan).picture(sheet_id, (c, laid), (nest, crossed), self.x, self.y)?;
        if let VideoPiece::Source { excluded: e, .. }
        | VideoPiece::Generated { excluded: e, .. }
        | VideoPiece::Adjustment { excluded: e, .. }
        | VideoPiece::Flat { excluded: e, .. } = &mut piece
        {
            *e = !self.lane.track.render_cache;
        }
        Ok(piece)
    }

    fn ramp_of(&self, d: &transitions::Playing, falling: bool) -> Ramp {
        Edge::of(self.plan.p, d, falling, (None, (self.now, self.now), false))
            .ramp(self.now, self.held)
    }

    fn sided(&self, d: &transitions::Playing, falling: bool) -> (Option<Ramp>, Vec<Placed>) {
        let (x, now) = (self.x, self.now);
        let nest_of = |c| self.nest_of(c);
        let side = d.before.or(d.after).map(|c| whole(nest_of(c), c));
        let inside = d
            .before
            .or(d.after)
            .and_then(nest_of)
            .is_some_and(|n| !n.outer.is_empty());
        let edge = Edge::of(self.plan.p, d, falling, (side, (now, now + 1), inside));
        let ramp = edge.ramp(now, self.held);
        match (edge.crossed(x, ramp), ramp.moved) {
            (Some(across), true) => {
                let own = Placed {
                    picture: Picture::default(),
                    mapped: None,
                    ramp: Some(ramp),
                    crossing: false,
                    moving: None,
                    clock: Default::default(),
                    ..across.clone()
                };
                (None, vec![own, across])
            }
            (crossed, _) => (Some(ramp), crossed.into_iter().collect()),
        }
    }

    fn flat(
        &self,
        sheet_id: &SheetId,
        c: Timed<&Clip>,
        whole: Timed<&Clip>,
        (at, mode): (i64, SmoothMode),
    ) -> Result<Option<VideoPiece>> {
        let (p, t, (x, y)) = (self.plan.p, self.lane.track, (self.x, self.y));
        let excluded = !t.render_cache;
        if !t.video_enabled {
            return Ok(None);
        }
        let (a, b) = match (self.held, mode) {
            (true, _) => (self.now, self.now + 1),
            (false, SmoothMode::Faster) => (at, at + 1),
            (false, _) => (x, y),
        };
        let bare = without_mode(whole);
        let drawn = bare.as_ref().map_or(whole, Timed::view);
        let height = self.plan.height(self.nest_of(c));
        let pieces = flat_pieces(p, sheet_id, t, drawn, (a.max(0), b.max(1)), height)?;
        Ok(Some(VideoPiece::Flat {
            frames: y - x,
            pieces,
            skip: 0,
            placed: self.outer_of(c),
            excluded,
            timeline_grade: None,
            grade_from: 0,
            grade_phase: 0.0,
            grade_pace: Pace::default(),
        }))
    }

    fn outer_of(&self, c: Timed<&Clip>) -> Vec<Placed> {
        let mut bare = c.cloned();
        bare.picture = None;
        placed_of(bare.view(), self.nest_of(c), true, &[], self.x)
    }

    fn smoothed(
        &self,
        sheet_id: &SheetId,
        d: &transitions::Playing,
    ) -> Result<Option<(VideoPiece, VideoPiece, Smooth)>> {
        let (p, t, x) = (self.plan.p, self.lane.track, self.x);
        let shows = |c: &Timed<&Clip>| visible(p, t, c);
        let fills = |c: Timed<&Clip>| self.plan.fills(&c);
        let Some((smooth, mode)) = Smooth::of(p, d) else {
            return Ok(None);
        };
        let side = |c: Timed<&Clip>, at: i64| -> Result<Option<VideoPiece>> {
            let nest = self.nest_of(c);
            if let Some(whole) = nest.and_then(|n| n.flat.as_deref()) {
                return self.flat(sheet_id, c, whole.view(), (at, mode));
            }
            if !shows(&c) {
                return Ok(None);
            }
            let bare = without_mode(c);
            let drawn = bare.as_ref().map_or(c, Timed::view);
            let mut piece = self.laid(sheet_id, drawn, nest, &[])?;
            let moved = |p: &Placed| !fills(drawn) || !p.picture.is_usual();
            let backward = mode != SmoothMode::Faster && c.pace().speed() < 0.0;
            if backward || piece.placed().first().is_some_and(moved) {
                let mut wide = widened(c, d.frames);
                wide.retime = ClipRetime::Nearest;
                return self.flat(sheet_id, c, wide.view(), (at, mode));
            }
            match &mut piece {
                VideoPiece::Source {
                    source_frame,
                    phase,
                    pace,
                    retime,
                    ..
                } => {
                    *retime = Retime::Nearest;
                    if mode == SmoothMode::Faster {
                        (*source_frame, *phase) =
                            split_source_pos(c.play().frame_pos(at - c.start));
                        *pace = Pace::of(0.0, 0);
                    }
                }
                VideoPiece::Generated { picture, .. } => {
                    if mode == SmoothMode::Faster {
                        *picture = picture.after(at - x).held();
                    }
                }
                VideoPiece::Flat {
                    pieces,
                    skip,
                    timeline_grade,
                    grade_from,
                    grade_phase,
                    grade_pace,
                    ..
                } => {
                    if mode == SmoothMode::Faster {
                        let hold_at = match self.held {
                            true => self.now,
                            false => at,
                        }
                        .max(0);
                        let nested =
                            nested_flat_pieces(p, sheet_id, drawn, (hold_at, hold_at + 1))?;
                        let held_from = vidcut_project::pace::ClipPlay::new(
                            nested.grade_from,
                            nested.grade_phase,
                            nested.grade_pace,
                            vidcut_project::time::Rational::ONE,
                        )
                        .raw_media_frame(0);
                        *pieces = nested.pieces;
                        *skip = 0;
                        *timeline_grade = Some(Box::new(nested.grade));
                        *grade_from = held_from;
                        *grade_phase = 0.0;
                        *grade_pace = Pace::of(0.0, 0);
                    }
                }
                _ => return Ok(None),
            }
            Ok(Some(piece))
        };
        let gap = || VideoPiece::Flat {
            frames: self.y - x,
            pieces: vec![VideoPiece::black(self.y - x)].into(),
            skip: 0,
            placed: d
                .before
                .or(d.after)
                .map_or_else(Vec::new, |c| self.outer_of(c)),
            excluded: false,
            timeline_grade: None,
            grade_from: 0,
            grade_phase: 0.0,
            grade_pace: Pace::default(),
        };
        let either = |c: Option<Timed<&Clip>>, at: i64| match c {
            Some(c) => side(c, at),
            None => Ok(Some(gap())),
        };
        Ok(
            match (
                either(d.before, d.frames.0)?,
                either(d.after, d.frames.1 - 1)?,
            ) {
                (Some(f), Some(g)) => Some((f, g, smooth)),
                _ => None,
            },
        )
    }

    fn pictures(&self, sheet_id: &SheetId) -> Result<Drawn> {
        let Some(d) = self.playing() else {
            return self.plain(sheet_id);
        };
        match self.smoothed(sheet_id, d)? {
            Some(sides) => Ok(self.smooth_cut(d, sides)),
            None => self.crossing(sheet_id, d),
        }
    }

    fn smooth_cut(
        &self,
        d: &transitions::Playing,
        (f, g, smooth): (VideoPiece, VideoPiece, Smooth),
    ) -> Drawn {
        let ramp = self.ramp_of(d, false);
        let flat = [d.before, d.after]
            .into_iter()
            .flatten()
            .filter_map(|c| self.nest_of(c).filter(|n| n.flat.is_some()))
            .map(|n| n.opened)
            .collect();
        let smooth = Smooth {
            clear: [&f, &g]
                .iter()
                .any(|p| matches!(p, VideoPiece::Flat { .. })),
            ..smooth
        };
        let keeps_below = smooth.mode.is_some() || smooth.clear;
        Drawn {
            flat,
            hides: (!keeps_below).then(|| around(&f)),
            layers: vec![
                Layer::Picture(f, keeps_below.then(|| self.ramp_of(d, true))),
                Layer::Smoothed(g, ramp, smooth),
            ],
        }
    }

    fn crossing(&self, sheet_id: &SheetId, d: &transitions::Playing) -> Result<Drawn> {
        let (p, t, (x, y), now) = (self.plan.p, self.lane.track, (self.x, self.y), self.now);
        let shows = |c: &Timed<&Clip>| visible(p, t, c);
        let fills = |c: Timed<&Clip>| self.plan.fills(&c);
        let excluded = !t.render_cache;
        let sides = sides_at(d, now);
        let fill = sides
            .iter()
            .all(|(c, _)| c.filter(shows).is_some_and(fills));
        let mut moded = false;
        let mut layers = Vec::new();
        for (c, falling) in sides {
            let Some(c) = c.filter(shows) else {
                continue;
            };
            let (ramp, chain) = self.sided(d, falling);
            moded |= chain.iter().any(|c| c.picture.composite_mode.is_some());
            let matte = c.picture.as_ref().is_some_and(|p| p.mode().is_matte());
            let bare = without_mode(c).filter(|_| !chain.is_empty() || matte);
            let drawn = bare.as_ref().map_or(c, Timed::view);
            layers.push(Layer::Picture(
                self.laid(sheet_id, drawn, self.nest_of(c), &chain)?,
                ramp,
            ));
        }
        let outer = outer_at(d.before.or(d.after).and_then(|c| self.nest_of(c)), x);
        if let Some(color) = transitions::dip_of(d.transition) {
            let falling = now < middle(d.frames);
            let (ramp, chain) = self.sided(d, falling);
            let own = chain.first().map(|c| Placed {
                picture: Picture::default(),
                mapped: None,
                crossing: false,
                moving: None,
                clock: Default::default(),
                ..c.clone()
            });
            let piece = VideoPiece::Generated {
                frames: y - x,
                picture: Generated::SolidColor { color },
                placed: own.into_iter().chain(chain).chain(outer.clone()).collect(),
                excluded,
            };
            let ramp = ramp.map(|r| Ramp {
                falling: !falling,
                ..r
            });
            layers.push(Layer::Picture(piece, ramp));
        }
        Ok(Drawn {
            hides: (fill && !moded).then_some(outer),
            layers,
            ..Drawn::default()
        })
    }

    fn plain(&self, sheet_id: &SheetId) -> Result<Drawn> {
        let (p, t, now) = (self.plan.p, self.lane.track, self.now);
        let covering = t.clip_at(now).map(|ci| t.clips.at(ci));
        let Some(c) = covering.filter(|c| visible(p, t, c)) else {
            return Ok(Drawn::default());
        };
        let piece = self.laid(sheet_id, c, self.nest_of(c), &[])?;
        Ok(Drawn {
            hides: self.plan.fills(&c).then(|| around(&piece)),
            layers: vec![Layer::Picture(piece, None)],
            ..Drawn::default()
        })
    }
}
