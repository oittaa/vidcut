use std::borrow::BorrowMut;
use std::collections::{HashMap, HashSet};

use crate::model::{
    Clip, ClipId, Cue, Marker, Marks, Media, Played, Project, RenderJob, Section, Sheet, SheetId,
    SoundFade, Speed, SyncGroup, Takes, TapeMarks, Timed, Timeline, TimelineId, TrackClip,
    TrackCue, TrackMut, Tracks, Transition,
};
use crate::pace::source_frame;
use crate::renumber::Renumber;
use crate::shared::SharedVec;
use crate::time::{RangeEnd, Rational, TimeSpec, relabel, rescale, rescale_started};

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

#[derive(Clone, Copy)]
struct Limits<'a> {
    p: &'a Project,
    to: Rational,
    along: &'a HashMap<TimelineId, Rates>,
}

impl Limits<'_> {
    fn of(&self, c: &Clip) -> Option<i64> {
        let p = self.p;
        if let Some(k) = p.clip_played(c) {
            if let Played::Timeline(t) = k
                && let Some(r) = self.along.get(&t.id)
            {
                return Some(rescale_started(r.frame(k.frames(p)), r.to, self.to));
            }
            return Some(p.compound_frames_at(k, self.to));
        }
        let m = p.clip_media(c).filter(|m| !m.is_still())?;
        Some(p.media_range_at(m, c, self.to).end)
    }
}

pub(crate) fn clips(p: &Project, list: &mut [TrackClip], r: Rates) {
    let pictures = pictures(list.iter().map(|c| c.clip.view()), r);
    for c in list.iter_mut() {
        converted(p, &mut c.clip, r, &pictures);
        c.automation.retimed(|f| r.frame(f));
    }
    let cuts = cuts(list.iter().map(|c| Timed {
        start: c.clip.start,
        clip: &c.clip.clip,
    }));
    let none = HashMap::new();
    let limits = Limits {
        p,
        to: r.to,
        along: &none,
    };
    for c in list.iter_mut() {
        fitted(limits, &mut c.clip);
    }
    let mut rows: HashMap<&str, Vec<usize>> = HashMap::new();
    for (at, c) in list.iter().enumerate() {
        rows.entry(c.track.as_str()).or_default().push(at);
    }
    let rows: Vec<Vec<usize>> = rows.into_values().collect();
    for mut row in rows {
        row.sort_by_key(|&at| list[at].clip.start);
        let mut row_clips: Vec<Timed> = row.iter().map(|&at| list[at].clip.clone()).collect();
        for k in joined(limits, &mut row_clips, &cuts) {
            list[row[k]].clip = row_clips[k].clone();
        }
    }
}

pub fn content(p: &Project, list: &mut Tracks, r: Rates) {
    conformed(p, list, r, &HashMap::new());
}

fn conformed(p: &Project, list: &mut Tracks, r: Rates, along: &HashMap<TimelineId, Rates>) {
    let limits = Limits { p, to: r.to, along };
    let pictures = pictures(list.every_clip(), r);
    list.each_clip(|_| true, |c| converted(p, c, r, &pictures));
    let cuts = cuts(list.every_clip());
    list.each_clip(|_| true, |c| fitted(limits, c));
    for ti in 0..list.len() {
        let mut t = list.track_mut(ti);
        for layer in 0..=t.layers.len() {
            let mut row = t.row(layer);
            let mut row_clips: Vec<Timed> = row.view().iter().map(Timed::cloned).collect();
            for k in joined(limits, &mut row_clips, &cuts) {
                row.edit(k).set(row_clips[k].clone());
            }
        }
        settle(t, r);
    }
    unlinked(list);
}

pub fn pictures<'a>(list: impl Iterator<Item = Timed<&'a Clip>>, r: Rates) -> HashMap<u32, f64> {
    let mut out = HashMap::new();
    for c in list.filter(|c| c.video) {
        if let Some(link) = c.link {
            out.entry(link).or_insert(rounding(c.start, r));
        }
    }
    out
}

fn rounding(at: i64, r: Rates) -> f64 {
    r.frame(at) as f64 - at as f64 * r.scale()
}

fn cuts<'a>(list: impl Iterator<Item = Timed<&'a Clip>>) -> HashMap<ClipId, (i64, i64)> {
    list.map(|c| (c.id, (c.start, c.start + c.duration)))
        .collect()
}

fn fitted<C: BorrowMut<Clip>>(limits: Limits<'_>, t: &mut Timed<C>) {
    let Some(limit) = limits.of(t.clip.borrow()) else {
        return;
    };
    let c: &mut Clip = t.clip.borrow_mut();
    if c.duration <= 0 {
        return;
    }
    if limit <= 0 {
        c.duration = 0;
        return;
    }
    let out = |c: &Clip| {
        let (lo, hi) = reach(c);
        lo < 0 || hi > limit
    };
    if !out(t.clip.borrow()) {
        return;
    }
    let mut cut = Timed {
        start: t.start,
        clip: t.clip.borrow().clone(),
    };
    while cut.duration > 0 && out(&cut.clip) {
        let (lo, hi) = reach(&cut.clip);
        let mut head = cut.clip.clone();
        head.duration = 1;
        if out(&head) {
            let k = if cut.speed.is_none() { -lo } else { 1 };
            let k = k.clamp(1, cut.duration);
            cut.move_head(k);
            continue;
        }
        let mut tail = cut.clip.clone();
        tail.cut_head(cut.duration - 1);
        if !out(&tail) {
            break;
        }
        let k = if cut.speed.is_none() { hi - limit } else { 1 };
        cut.duration -= k.clamp(1, cut.duration);
    }
    if cut.duration > 0 && !out(&cut.clip) {
        t.start = cut.start;
        *t.clip.borrow_mut() = cut.clip;
    } else {
        fit(t.clip.borrow_mut(), limit);
    }
}

fn joined(limits: Limits<'_>, row: &mut [Timed], cuts: &HashMap<ClipId, (i64, i64)>) -> Vec<usize> {
    let live: Vec<usize> = (0..row.len()).filter(|&k| row[k].duration > 0).collect();
    let mut changed = Vec::new();
    for pair in live.windows(2) {
        let (x, y) = (pair[0], pair[1]);
        let (done, rest) = row.split_at_mut(y);
        let (a, b) = (&mut done[x], &mut rest[0]);
        let shared = cuts.get(&a.id).map(|c| c.1);
        if shared.is_none() || shared != cuts.get(&b.id).map(|c| c.0) {
            continue;
        }
        let was = (a.duration, b.start);
        while a.start + a.duration < b.start {
            if !grown(limits, a, |c| c.duration += 1) && !grown(limits, b, |c| c.move_head(-1)) {
                break;
            }
        }
        if (a.duration, b.start) != was {
            changed.extend([x, y]);
        }
    }
    changed
}

fn grown(limits: Limits<'_>, c: &mut Timed, change: impl FnOnce(&mut Timed)) -> bool {
    let mut tried = c.clone();
    change(&mut tried);
    let fits = limits.of(&tried).is_none_or(|limit| {
        let (lo, hi) = reach(&tried);
        lo >= 0 && hi <= limit
    });
    if fits {
        *c = tried;
    }
    fits
}

fn settle(mut t: TrackMut<'_>, r: Rates) {
    t.retain_clips(|c| c.duration > 0);
    t.drop_empty_layers();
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
        content(p, tracks, r);
    }
}

fn unlinked(list: &mut Tracks) {
    for at in list.lone() {
        let mut c = list.edit(at);
        (c.link, c.linked_at) = (None, None);
    }
}

pub(crate) fn cues(list: &mut [TrackCue], r: Rates) {
    for c in list.iter_mut().map(|c| &mut c.cue) {
        cue(c, r);
    }
}

pub fn cue(c: &mut Cue, r: Rates) {
    let was = c.start;
    let (start, end) = (r.frame(c.start), r.frame(c.start + c.duration));
    (c.start, c.duration) = (start, (end - start).max(1));
    for w in &mut c.words {
        w.at = (w.at).map(|a| (r.frame(was + a) - start).clamp(0, c.duration - 1));
    }
    c.renumber(&r);
}

fn pair(mark_in: &mut Option<i64>, mark_out: &mut Option<i64>, r: Rates) {
    *mark_in = mark_in.map(|f| r.frame(f));
    *mark_out = mark_out.map(|f| r.frame(f));
    if let (Some(a), Some(b)) = (*mark_in, mark_out.as_mut()) {
        *b = (*b).max(a + 1);
    }
}

pub fn marks(m: &mut Marks, r: Rates) {
    pair(&mut m.mark_in, &mut m.mark_out, r);
    if let Some(a) = m.audio.as_mut() {
        pair(&mut a.mark_in, &mut a.mark_out, r);
    }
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

fn source(
    file: Option<Rational>,
    sound: bool,
    (at, phase): (i64, f64),
    lead: f64,
    r: Rates,
) -> (i64, f64) {
    let exact = (at as f64 + phase) * r.scale() + lead;
    if sound {
        let first = (exact + 1e-6).floor();
        return (first as i64, (exact - first).max(0.0));
    }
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

fn takes(p: &Project, c: &Clip, t: &mut Takes, follow: f64, r: Rates) {
    let (mut n, was) = (0, t.current);
    t.list.retain_mut(|x| {
        n += 1;
        let Some(s) = x.source.as_mut() else {
            return true;
        };
        let m = s.media.and_then(|id| p.media(id));
        let (file, sound) = (
            m.map(|m| m.rate(p.settings.fps)),
            m.is_some_and(Media::is_sound),
        );
        let lead = m
            .filter(|m| !m.is_still())
            .map_or(0.0, |_| follow * c.heard().speed_from(0));
        (s.source_in, s.phase) = source(file, sound, (s.source_in, s.phase), lead, r);
        s.duration = r.frame(s.duration).max(1);
        let mut tried = c.clone();
        s.clone().put(&mut tried);
        (tried.duration, tried.speed) = (s.duration, None);
        let none = HashMap::new();
        let limits = Limits {
            p,
            to: r.to,
            along: &none,
        };
        if let Some(limit) = limits.of(&tried) {
            fit(&mut tried, limit);
        }
        (s.source_in, s.duration) = (tried.source_in, tried.duration);
        let kept = s.duration > 0;
        if !kept && n < was {
            t.current -= 1;
        }
        kept
    });
    for f in [&mut t.length, &mut t.out, &mut t.shown] {
        *f = r.frame(*f);
    }
    t.length = t.length.max(1);
}

pub fn clip<C: BorrowMut<Clip>>(
    p: &Project,
    t: &mut Timed<C>,
    r: Rates,
    pictures: &HashMap<u32, f64>,
) {
    converted(p, t, r, pictures);
    let none = HashMap::new();
    let limits = Limits {
        p,
        to: r.to,
        along: &none,
    };
    fitted(limits, t);
}

fn converted<C: BorrowMut<Clip>>(
    p: &Project,
    t: &mut Timed<C>,
    r: Rates,
    pictures: &HashMap<u32, f64>,
) {
    let Timed { start: at, clip: c } = t;
    let c: &mut Clip = c.borrow_mut();
    let conv = |f: i64| r.frame(f);
    let (was_start, was_end) = (*at, *at + c.duration);
    let (start, end) = (conv(was_start), conv(was_end));
    let follow = match (c.video, c.link.and_then(|l| pictures.get(&l))) {
        (false, Some(&by)) => rounding(was_start, r) - by,
        _ => 0.0,
    };
    let still = p.clip_media(c).is_some_and(Media::is_still);
    let lead = match c.is_generator() || still {
        true => 0.0,
        false => follow * c.heard().speed_from(0),
    };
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
    let sound = p.clip_media(c).is_some_and(Media::is_sound);
    (c.source_in, c.phase) = source(file, sound, (c.source_in, c.phase), lead, r);
    if let Some(s) = c.speed.as_mut() {
        speed(s, r);
    }
    (*at, c.duration) = (start, end - start);
    if let Some(mut t) = c.takes.take() {
        let untrimmed = t.shown == was_end - was_start;
        takes(p, c, &mut t, follow, r);
        if untrimmed {
            t.shown = c.duration;
        }
        c.takes = Some(t);
    }
    for k in &mut c.markers {
        on_clip(&mut k.at, &mut k.duration, r);
    }
    c.linked_at = drift.map(|d| start - c.source_in - conv(d));
}

fn reach(c: &Clip) -> (i64, i64) {
    let (lo, hi) = c.shown();
    c.heard_frames()
        .map_or((lo, hi), |(s, e)| (lo.min(s), hi.max(e)))
}

fn fit(c: &mut Clip, limit: i64) {
    if c.duration <= 0 {
        return;
    }
    if limit <= 0 {
        c.duration = 0;
        return;
    }
    loop {
        let (lo, hi) = reach(c);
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
            c.duration = (c.duration - (hi - limit)).max(0);
            break;
        }
        c.duration -= 1;
        if c.duration <= 0 {
            break;
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Retimed {
    pub clips: usize,
    pub transitions: usize,
}

impl Retimed {
    fn held(list: &Tracks) -> Self {
        Self {
            clips: list.every_clip().count(),
            transitions: list.iter().map(|t| t.head.transitions.len()).sum(),
        }
    }

    fn gone(self, now: Self) -> Self {
        Self {
            clips: self.clips - now.clips,
            transitions: self.transitions - now.transitions,
        }
    }
}

impl std::ops::AddAssign for Retimed {
    fn add_assign(&mut self, other: Self) {
        self.clips += other.clips;
        self.transitions += other.transitions;
    }
}

fn tracks(p: &Project, list: &mut Tracks, r: Rates, along: &HashMap<TimelineId, Rates>) {
    for ti in 0..list.len() {
        list.track_mut(ti).automation.retimed(|f| r.frame(f));
    }
    conformed(p, list, r, along);
}

fn sheet(p: &Project, s: &mut Sheet, r: Rates, along: &HashMap<TimelineId, Rates>) {
    tracks(p, &mut s.tracks, r, along);
    marks(&mut s.marks, r);
    s.markers.iter_mut().for_each(|k| marker(k, r));
    s.fps = r.to;
}

fn timeline(p: &Project, t: &mut Timeline, r: Rates, along: &HashMap<TimelineId, Rates>) {
    sheet(p, &mut t.sheet, r, along);
    for c in t.subtitles.iter_mut().flat_map(|s| &mut s.cues) {
        cue(c, r);
    }
    if let Some(g) = t.grade.as_mut() {
        g.renumber(&r);
    }
    if let Some(o) = t.offline_ref.as_mut() {
        o.offset = r.frame(o.offset);
    }
    for v in &mut t.vcas {
        v.automation.retimed(|f| r.frame(f));
    }
    t.nested_end = t.nested_end.map(|f| r.frame(f));
}

pub fn retime(p: &mut Project, to: &[(TimelineId, Rational, bool)]) -> Retimed {
    let open = p.fps();
    each(p, to, open)
}

pub fn project(p: &mut Project, fps: Rational) -> Retimed {
    let open = p.fps();
    let from = p.settings.fps;
    p.settings.set_fps(fps);
    let mut out = Retimed::default();
    let drop_frame = p.settings.drop_frame;
    let to: Vec<_> = (p.timelines.iter())
        .filter(|t| t.own.is_none())
        .map(|t| (t.id, fps, drop_frame))
        .collect();
    if let Some(r) = Rates::new(from, fps) {
        let was = p.clone();
        let had = Retimed::held(&p.draft.tracks);
        tracks(&was, &mut p.draft.tracks, r, &along(&was, &to));
        marks(&mut p.draft.marks, r);
        p.draft.markers.iter_mut().for_each(|k| marker(k, r));
        for c in p.draft.subtitles.iter_mut().flat_map(|s| &mut s.cues) {
            cue(c, r);
        }
        if p.timelines.is_empty() {
            crate::transitions::shorten(p, &SheetId::Draft);
            crate::transitions::prune(p, &SheetId::Draft);
        }
        out += had.gone(Retimed::held(&p.draft.tracks));
        groups(&mut p.groups, r);
        p.media.each(counts_project_frames, |m| media(m, r));
    }
    out += each(p, &to, open);
    out
}

fn along(p: &Project, to: &[(TimelineId, Rational, bool)]) -> HashMap<TimelineId, Rates> {
    (to.iter())
        .filter_map(|&(id, fps, _)| {
            let t = p.timelines.iter().find(|t| t.id == id)?;
            Some((id, Rates::new(t.sheet.fps, fps)?))
        })
        .collect()
}

fn each(p: &mut Project, to: &[(TimelineId, Rational, bool)], open: Rational) -> Retimed {
    let was = p.clone();
    let along = along(&was, to);
    let mut out = Retimed::default();
    let mut moved = Vec::new();
    for &(id, fps, drop_frame) in to {
        let Some(t) = p.timelines.iter_mut().find(|t| t.id == id) else {
            continue;
        };
        let now = (fps, drop_frame && fps.has_drop_frame());
        let then = (t.sheet.fps, t.sheet.counts_drop_frame());
        t.sheet.start_tc = relabel(t.sheet.start_tc, then, now);
        t.sheet.drop_frame = now.1;
        if let Some(r) = Rates::new(then.0, fps) {
            moved.push((id, r, Retimed::held(&t.sheet.tracks)));
            timeline(&was, t, r, &along);
        }
    }
    for &(id, r, had) in &moved {
        for j in p.queue.iter_mut().filter(|j| j.timeline == id) {
            job(j, r);
        }
        crate::transitions::shorten(p, &SheetId::Timeline(id));
        crate::transitions::prune(p, &SheetId::Timeline(id));
        if let Some(t) = p.timelines.iter().find(|t| t.id == id) {
            out += had.gone(Retimed::held(&t.sheet.tracks));
        }
    }
    if let Some(r) = Rates::new(open, p.fps()) {
        tape(&mut p.tape_marks, r);
    }
    out
}

pub fn groups(list: &mut SharedVec<SyncGroup>, r: Rates) {
    for g in list {
        g.start = r.frame(g.start);
        for c in g.rows.iter_mut().flat_map(|row| &mut row.clips) {
            c.at = r.frame(c.at);
            c.hidden = r.frame(c.hidden);
            c.head = r.frame(c.head);
            c.tail = r.frame(c.tail);
        }
    }
}

fn counts_project_frames(m: &Media) -> bool {
    m.info.video.as_ref().is_none_or(|v| v.still)
}

fn media(m: &mut Media, r: Rates) {
    marks(&mut m.marks, r);
    m.markers.iter_mut().for_each(|k| marker(k, r));
    let mut kept: Vec<(i64, i64)> = Vec::with_capacity(m.left_out.len());
    for (a, b) in m.left_out.iter().map(|&(a, b)| (r.frame(a), r.frame(b))) {
        match kept.last_mut() {
            Some((_, e)) if a <= *e => *e = (*e).max(b),
            _ if a < b => kept.push((a, b)),
            _ => {}
        }
    }
    m.left_out = kept;
}

fn job(j: &mut RenderJob, r: Rates) {
    if let Some(range) = j.export.range.as_mut() {
        frames(&mut range.start, r);
        match &mut range.end {
            RangeEnd::At(t) | RangeEnd::Length(t) => frames(t, r),
        }
    }
}

fn frames(t: &mut TimeSpec, r: Rates) {
    match t {
        TimeSpec::Frames(f) => *f = r.frame(*f),
        TimeSpec::Relative(_, inner) => frames(inner, r),
        TimeSpec::Seconds(_) | TimeSpec::Timecode(..) | TimeSpec::Keyword(_) => {}
    }
}

fn tape(m: &mut TapeMarks, r: Rates) {
    pair(&mut m.mark_in, &mut m.mark_out, r);
}
