use std::borrow::BorrowMut;
use std::collections::HashSet;

use crate::model::{
    Clip, ClipId, Cue, Marker, Marks, Project, Section, SoundFade, Speed, Takes, Timed, TrackClip,
    TrackCue, TrackMut, Tracks, Transition,
};
use crate::pace::source_frame;
use crate::renumber::Renumber;
use crate::time::{Rational, rescale};

#[derive(Clone, Copy)]
pub struct Rates {
    pub from: Rational,
    pub to: Rational,
}

impl Rates {
    pub fn new(from: Rational, to: Rational) -> Option<Self> {
        (from != to).then_some(Self { from, to })
    }

    pub fn frame(self, f: i64) -> i64 {
        rescale(f, self.from, self.to)
    }

    pub(crate) fn on(self, file: Option<Rational>) -> OnFile {
        OnFile {
            rates: self,
            finer: file.is_some_and(|f| f.as_f64() > self.from.as_f64()),
        }
    }

    fn scale(self) -> f64 {
        self.to.as_f64() / self.from.as_f64()
    }

    fn was(self, f: i64) -> f64 {
        let per = self.from.over(self.to);
        (f * per.num()) as f64 / per.den() as f64
    }
}

impl Renumber for Rates {
    fn key(&self, frame: i64) -> i64 {
        self.frame(frame)
    }

    fn ratio(&self, _: i64) -> f64 {
        self.scale()
    }

    fn seen(&self, frame: i64) -> f64 {
        source_frame(self.was(frame)) as f64
    }

    fn time(&self, t: i64) -> i64 {
        self.frame(t)
    }

    fn tracked(&self) -> &dyn Renumber {
        self
    }
}

pub(crate) struct OnFile {
    rates: Rates,
    finer: bool,
}

impl Renumber for OnFile {
    fn key(&self, frame: i64) -> i64 {
        self.rates.key(frame)
    }

    fn ratio(&self, frame: i64) -> f64 {
        self.rates.ratio(frame)
    }

    fn seen(&self, frame: i64) -> f64 {
        match self.finer {
            true => self.rates.was(frame),
            false => self.rates.seen(frame),
        }
    }

    fn time(&self, t: i64) -> i64 {
        self.rates.time(t)
    }

    fn tracked(&self) -> &dyn Renumber {
        self
    }
}

pub fn file_of(p: &Project, c: &Clip) -> Option<Rational> {
    p.clip_media(c).map(|m| m.rate(p.settings.fps))
}

pub(crate) fn clips(p: &Project, list: &mut [TrackClip], r: Rates) {
    for c in list {
        clip(p, &mut c.clip, r);
        c.automation.retimed(|f| r.frame(f));
    }
}

pub fn track(p: &Project, mut t: TrackMut<'_>, r: Rates) {
    t.each_clip(|_| true, |c| clip(p, c, r));
    t.retain_clips(|c| c.duration > 0);
    let held: HashSet<ClipId> = t.view().clips.iter().map(|c| c.id).collect();
    t.transitions.retain(|x| {
        [&x.from, &x.to]
            .into_iter()
            .flatten()
            .all(|id| held.contains(id))
    });
    (t.transitions).change(|list| list.iter_mut().for_each(|x| transition(x, r)));
    t.transitions.retain(|x| x.before > 0 || x.after > 0);
}

pub fn played(p: &Project, tracks: &mut Tracks, rates: Option<Rates>) {
    tracks.each_clip(|c| c.versions.is_some(), |c| c.versions = None);
    if let Some(r) = rates {
        for ti in 0..tracks.len() {
            track(p, tracks.track_mut(ti), r);
        }
    }
}

pub(crate) fn cues(list: &mut [TrackCue], r: Rates) {
    for c in list.iter_mut().map(|c| &mut c.cue) {
        cue(c, r);
    }
}

pub fn cue(c: &mut Cue, r: Rates) {
    let (start, end) = (r.frame(c.start), r.frame(c.start + c.duration));
    (c.start, c.duration) = (start, (end - start).max(1));
    for w in &mut c.words {
        w.at = w.at.map(|a| r.frame(a));
    }
    c.renumber(&r);
}

pub fn marks(m: &mut Marks, r: Rates) {
    m.mark_in = m.mark_in.map(|f| r.frame(f));
    m.mark_out = m.mark_out.map(|f| r.frame(f));
}

pub fn marker(k: &mut Marker, r: Rates) {
    marked(&mut k.at, &mut k.duration, r);
}

pub fn on_clip(at: &mut i64, duration: &mut i64, r: Rates) {
    let end = r.frame(*at + (*duration).max(1));
    *at = r.frame(*at);
    *duration = (end - *at).max(1);
}

pub fn marked(at: &mut i64, duration: &mut i64, r: Rates) {
    (*at, *duration) = (r.frame(*at), r.frame(*duration).max(1));
}

fn transition(x: &mut Transition, r: Rates) {
    (x.before, x.after) = (r.frame(x.before), r.frame(x.after));
    crate::transitions::scale_curve(x.otio.make_mut(), |f| r.frame(f), r.scale());
}

fn source(file: Option<Rational>, (at, phase): (i64, f64), r: Rates) -> (i64, f64) {
    let exact = (at as f64 + phase) * r.scale();
    match file
        .map(|rate| r.to.over(rate))
        .filter(|per| per.den() != 1)
    {
        Some(per) => {
            let units = (exact * per.den() as f64).round() as i64;
            (
                units.div_euclid(per.den()),
                units.rem_euclid(per.den()) as f64 / per.den() as f64,
            )
        }
        None => (exact.round() as i64, 0.0),
    }
}

pub(crate) fn speed(s: &mut Speed, r: Rates) {
    let ratio = r.scale();
    s.skip = r.frame(s.skip);
    let sections: Vec<_> = (s.sections.iter())
        .map(|x| Section {
            at: r.frame(x.at),
            from: x.from * ratio,
            ease: x.ease.map(|[a, b]| [a * ratio, b * ratio]),
            ..*x
        })
        .collect();
    s.sections = sections.into();
}

pub(crate) fn fades<'a>(list: impl IntoIterator<Item = &'a mut Option<SoundFade>>, r: Rates) {
    for f in list.into_iter().flatten() {
        f.frames *= r.scale();
    }
}

pub(crate) fn takes(p: &Project, t: &mut Takes, r: Rates) {
    for s in t.list.iter_mut().filter_map(|x| x.source.as_mut()) {
        let file = s
            .media
            .and_then(|id| p.media(id))
            .map(|m| m.rate(p.settings.fps));
        (s.source_in, s.phase) = source(file, (s.source_in, s.phase), r);
        s.duration = r.frame(s.duration).max(1);
    }
    for f in [&mut t.length, &mut t.out, &mut t.shown] {
        *f = r.frame(*f);
    }
    t.length = t.length.max(1);
}

pub fn clip<C: BorrowMut<Clip>>(p: &Project, t: &mut Timed<C>, r: Rates) {
    let Timed { start: at, clip: c } = t;
    let c: &mut Clip = c.borrow_mut();
    let conv = |f: i64| r.frame(f);
    let (was_start, was_end) = (*at, *at + c.duration);
    let (start, end) = (conv(was_start), conv(was_end));
    let drift = c.linked_at.map(|at| was_start - c.source_in - at);
    let file = file_of(p, c);
    c.renumber(&r.on(file));
    if c.shares_grade()
        && let Some(g) = c.picture.as_mut().and_then(|x| x.grade.as_mut())
    {
        g.renumber(&r.on(file));
    }
    if let (None, Some(picture)) = (file, c.picture.as_mut()) {
        picture.keep_rate(r.from, r.to);
    }
    if let Some(a) = c.audio.as_mut() {
        fades([&mut a.fade_in, &mut a.fade_out], r);
    }
    (c.source_in, c.phase) = source(file, (c.source_in, c.phase), r);
    if let Some(s) = c.speed.as_mut() {
        speed(s, r);
    }
    (*at, c.duration) = (start, end - start);
    if let Some(t) = c.takes.as_mut() {
        let untrimmed = t.shown == was_end - was_start;
        takes(p, t, r);
        if untrimmed {
            t.shown = c.duration;
        }
    }
    for k in &mut c.markers {
        on_clip(&mut k.at, &mut k.duration, r);
    }
    c.linked_at = drift.map(|d| start - c.source_in - conv(d));
    if let Some(k) = p.clip_played(c) {
        fit_compound(c, rescale(k.frames(p), k.sheet().fps, r.to));
    }
}

fn fit_compound(c: &mut Clip, limit: i64) {
    if c.duration <= 0 {
        return;
    }
    if limit <= 0 {
        c.duration = 0;
        return;
    }
    loop {
        let (lo, hi) = c.shown();
        if lo < 0 {
            c.source_in -= lo;
            continue;
        }
        if hi <= limit {
            break;
        }
        let shift = (hi - limit).min(lo);
        if shift > 0 {
            c.source_in -= shift;
            continue;
        }
        if c.speed.is_none() {
            c.duration = (limit - lo).max(0);
            break;
        }
        c.duration -= 1;
        if c.duration <= 0 {
            break;
        }
    }
}
