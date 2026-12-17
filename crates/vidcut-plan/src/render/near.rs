use std::collections::{BTreeSet, HashMap, HashSet};
use vidcut_project::model::SheetId;

use vidcut_project::conform::{self, Rates};
use vidcut_project::layers;
use vidcut_project::model::{
    Clip, ClipAt, ClipId, Clips, Compound, Grade, Project, Timed, TimelineId, Track, TrackKind,
    TrackView, Tracks,
};
use vidcut_project::nesting::{self, NESTED};
use vidcut_project::time::Rational;

type Frames = (i64, i64);

#[derive(Clone, Copy)]
struct Sheet<'a> {
    compound: Option<&'a Compound>,
    tracks: &'a Tracks,
    fps: Rational,
    host: Rational,
    depth: usize,
}

impl<'a> Sheet<'a> {
    fn within(self, k: &'a Compound) -> Self {
        Self {
            compound: Some(k),
            tracks: &k.sheet.tracks,
            fps: k.sheet.fps,
            depth: self.depth.saturating_sub(1),
            ..self
        }
    }

    fn scaled((a, b): Frames, from: Rational, to: Rational) -> Frames {
        Rates::new(from, to).map_or((a, b), |r| (r.frame(a) - 1, r.frame(b) + 1))
    }

    fn own(&self, frames: Frames) -> Frames {
        Self::scaled(frames, self.host, self.fps)
    }

    fn hosts(&self, frames: Frames) -> Frames {
        Self::scaled(frames, self.fps, self.host)
    }
}

#[derive(Default)]
struct Kept {
    rows: HashMap<(usize, usize), BTreeSet<usize>>,
    transitions: HashMap<usize, BTreeSet<usize>>,
    followed: HashSet<ClipAt>,
}

struct Near<'a> {
    p: &'a Project,
    sheets: HashMap<Option<TimelineId>, Kept>,
}

pub(super) fn near(p: &Project, sheet_id: &SheetId, frames: Frames) -> Project {
    let lowered = nesting::lowered(p, sheet_id);
    let p = lowered.as_ref().unwrap_or(p);
    let mut near = Near {
        p,
        sheets: HashMap::new(),
    };
    let open = Sheet {
        compound: None,
        tracks: p.tracks(sheet_id),
        fps: p.fps(),
        host: p.fps(),
        depth: NESTED,
    };
    near.shown(open, frames);
    near.graded(open, p.timeline_grade());
    near.taken(sheet_id)
}

impl<'a> Near<'a> {
    fn kept(&mut self, sheet: Sheet<'a>) -> &mut Kept {
        let key = sheet.compound.map(|k| k.id);
        self.sheets.entry(key).or_default()
    }

    fn keep(&mut self, sheet: Sheet<'a>, at: ClipAt) -> bool {
        let row = (self.kept(sheet).rows.entry((at.track, at.layer))).or_default();
        let new = row.insert(at.clip);
        let c = layers::row(sheet.tracks.at(at.track), at.layer).at(at.clip);
        if let Some(k) = self.p.clip_compound(&c).filter(|_| new) {
            self.opened(sheet.within(k));
        }
        new
    }

    fn opened(&mut self, sheet: Sheet<'a>) {
        let Some(k) = sheet.compound else {
            return;
        };
        if self.sheets.contains_key(&Some(k.id)) {
            return;
        }
        self.kept(sheet);
        if let Some(at) = first_picture(&k.sheet.tracks) {
            self.keep(sheet, at);
        }
        if let Some((grade, _)) = nesting::active_grade(self.p, k.id) {
            self.graded(sheet, Some(&grade));
        }
    }

    fn shown(&mut self, sheet: Sheet<'a>, frames: Frames) {
        let (a, b) = sheet.own(frames);
        let pictures = sheet.tracks.iter().enumerate();
        for (track, t) in pictures.filter(|(_, t)| t.kind == TrackKind::Video) {
            for (layer, row) in t.rows().enumerate() {
                for clip in row.range(a, b) {
                    self.clip(sheet, ClipAt { track, layer, clip }, frames);
                }
            }
            self.joined(sheet, track, (a, b));
        }
    }

    fn joined(&mut self, sheet: Sheet<'a>, track: usize, seen: Frames) {
        let t = sheet.tracks.at(track);
        let list = &t.head.transitions;
        let mut done = BTreeSet::new();
        let mut open = vec![ends(t.clips.within(seen.0, seen.1), seen)];
        while let Some((a, b)) = open.pop().filter(|_| !list.is_empty()) {
            let near = t.clips.within(a - list.reach() - 1, b + list.reach() + 1);
            for &at in near.iter().flat_map(|c| list.places(c.id)) {
                let sides = [list[at].from, list[at].to].map(|id| t.clip(id?));
                let cut = sides[0].map(|c| c.end()).or(sides[1].map(|c| c.start));
                let Some(cut) = cut.filter(|_| !done.contains(&at)) else {
                    continue;
                };
                let frames = (cut - list[at].before, cut + list[at].after);
                if frames.0 > b || frames.1 < a {
                    continue;
                }
                done.insert(at);
                open.push(frames);
                let known = self.kept(sheet).transitions.entry(track).or_default();
                known.insert(at);
                for (layer, row) in t.rows().enumerate() {
                    for clip in row.range(frames.0 - 1, frames.1 + 1) {
                        self.keep(sheet, ClipAt { track, layer, clip });
                    }
                }
                let plays = frames.0 < seen.1 && frames.1 > seen.0;
                for c in sides.into_iter().flatten() {
                    let clip = t.clips.position_of(c).expect("a clip of the track");
                    let side = ClipAt {
                        track,
                        layer: 0,
                        clip,
                    };
                    if plays {
                        self.clip(sheet, side, sheet.hosts(frames));
                        open.push((c.start, c.end()));
                    } else {
                        self.keep(sheet, side);
                        self.covers(sheet, side, c);
                    }
                }
            }
        }
    }

    fn clip(&mut self, sheet: Sheet<'a>, at: ClipAt, frames: Frames) {
        let t = sheet.tracks.at(at.track);
        let c = layers::row(t, at.layer).at(at.clip);
        self.keep(sheet, at);
        self.covers(sheet, at, c);
        self.followed(sheet, &c.followed());
        if let Some(g) = vidcut_project::grade::acting(self.p, &c) {
            self.graded(sheet, g.pre.iter().chain(&g.post).map(|g| g.raw()));
        }
        if let Some(k) = self.p.clip_compound(&c).filter(|_| sheet.depth > 0) {
            self.inside(sheet, c, k, frames);
        }
    }

    fn covers(&mut self, sheet: Sheet<'a>, ClipAt { track, layer, .. }: ClipAt, c: Timed<&Clip>) {
        let t = sheet.tracks.at(track);
        for layer in layer + 1..=t.layers.len() {
            for clip in layers::row(t, layer).range(c.start, c.end()) {
                self.keep(sheet, ClipAt { track, layer, clip });
            }
        }
    }

    fn followed(&mut self, sheet: Sheet<'a>, ids: &[ClipId]) {
        for at in ids.iter().filter_map(|&id| sheet.tracks.find(id)) {
            if self.kept(sheet).followed.insert(at) {
                self.keep(sheet, at);
                let c = layers::row(sheet.tracks.at(at.track), at.layer).at(at.clip);
                self.covers(sheet, at, c);
                self.followed(sheet, &c.followed());
            }
        }
    }

    fn graded<'g>(&mut self, sheet: Sheet<'a>, grades: impl IntoIterator<Item = &'g Grade>) {
        let mut ids = Vec::new();
        for grade in grades {
            grade.each_follow(&mut |f| ids.push(f.clip));
        }
        self.followed(sheet, &ids);
    }

    fn inside(&mut self, sheet: Sheet<'a>, c: Timed<&Clip>, k: &'a Compound, (a, b): Frames) {
        let mut own;
        let mut c = c;
        if let Some(rates) = Rates::new(sheet.fps, sheet.host) {
            own = c.cloned();
            conform::clip(self.p, &mut own, rates, &std::collections::HashMap::new());
            c = own.view();
        }
        let ends = [(c.start, c.start + 1), (c.end() - 1, c.end())];
        let parts = match c.constant_speed() {
            Some(_) => vec![ends[0], (a, b), ends[1]],
            None => vec![(a.min(c.start), b.max(c.end()))],
        };
        for (a, b) in parts {
            let sides = c.runs(a, b).into_iter().flat_map(|(a, b)| [a, b - 1]);
            let frames = sides.map(|f| c.source_at(f));
            let (lo, hi) = frames.fold((i64::MAX, i64::MIN), |(lo, hi), f| (lo.min(f), hi.max(f)));
            if lo <= hi {
                self.shown(sheet.within(k), (lo, hi + 1));
            }
        }
    }

    fn taken(mut self, sheet_id: &SheetId) -> Project {
        let mut out = self.p.clone();
        let open = sheet_id.compound();
        let compounds = (self.p.compounds.iter()).filter_map(|k| {
            if Some(k.id) == open {
                return Some(k.clone());
            }
            let kept = self.sheets.get(&Some(k.id))?;
            let mut k = k.clone();
            k.sheet.tracks = cropped(&k.sheet.tracks, kept);
            Some(k)
        });
        out.compounds = compounds.collect();
        *out.tracks_mut(sheet_id) = cropped(
            self.p.tracks(sheet_id),
            &self.sheets.remove(&None).unwrap_or_default(),
        );
        out
    }
}

fn ends(clips: Clips, (a, b): Frames) -> Frames {
    let (first, last) = (clips.first(), clips.last());
    (
        first.map_or(a, |c| c.start.min(a)),
        last.map_or(b, |c| c.end().max(b)),
    )
}

fn first_picture(tracks: &Tracks) -> Option<ClipAt> {
    let mut pictures = (tracks.iter().enumerate()).filter(|(_, t)| t.kind == TrackKind::Video);
    pictures.find_map(|(track, t)| {
        let clip = t.clips.iter().position(|c| c.video)?;
        let layer = 0;
        Some(ClipAt { track, layer, clip })
    })
}

fn cropped(tracks: &Tracks, kept: &Kept) -> Tracks {
    let pictures = (tracks.iter().enumerate()).filter(|(_, t)| t.kind == TrackKind::Video);
    let tracks = pictures.map(|(track, t)| cropped_track(t, track, kept));
    tracks.collect::<Vec<Track>>().into()
}

fn cropped_track(t: TrackView<'_>, track: usize, kept: &Kept) -> Track {
    let mut out = t.picked(|layer| {
        let kept = kept.rows.get(&(track, layer)).into_iter();
        kept.flatten().copied()
    });
    let transitions = kept.transitions.get(&track).into_iter().flatten();
    let list = &t.head.transitions;
    out.transitions = transitions.map(|&at| list[at].clone()).collect();
    out
}
