use std::borrow::BorrowMut;
use std::collections::{HashMap, HashSet};

use crate::model::{
    Clip, ClipId, Cue, Marker, Marks, Media, Project, RenderJob, Section, Sheet, SheetId,
    SoundFade, Speed, SyncGroup, Takes, TapeMarks, Timed, Timeline, TimelineId, TrackClip,
    TrackCue, TrackMut, Tracks, Transition,
};
use crate::pace::{TIME_EPS, at_rate, split_source_pos};
use crate::renumber::Renumber;
use crate::shared::SharedVec;
use crate::time::{RangeEnd, Rational, TimeSpec, relabel, rescale};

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
        at_rate(f as f64, self.from.over(self.to))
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
        (self.was(frame) + TIME_EPS).floor()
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

pub fn file_of(p: &Project, c: &Clip) -> Option<Rational> {
    p.clip_media(c).map(|m| m.rate(p.settings.fps))
}

pub(crate) fn clips(p: &Project, list: &mut [TrackClip], r: Rates) {
    let pics = pictures(list.iter().map(|c| c.clip.view()), r);
    for c in list.iter_mut() {
        converted(p, &mut c.clip, r, &pics);
        c.automation.retimed(|f| r.frame(f));
    }
}

pub fn content(p: &Project, list: &mut Tracks, r: Rates) {
    let pics = pictures(list.every_clip(), r);
    list.each_clip(|_| true, |c| converted(p, c, r, &pics));
    for ti in 0..list.len() {
        settle(list.track_mut(ti), r);
    }
    unlinked(list);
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

pub(crate) fn speed(s: &mut Speed, was_start: i64, start: i64, r: Rates) {
    let ratio = r.scale();
    let origin_t = was_start - s.skip;
    let origin_2 = r.frame(origin_t);
    s.skip = start - origin_2;
    let mut mapped = Vec::with_capacity(s.sections.len());
    for x in s.sections.iter() {
        let at_2 = r.frame(origin_t + x.at) - origin_2;
        let next = Section {
            at: at_2,
            from: x.from * ratio,
            ease: x.ease.map(|[a, b]| [a * ratio, b * ratio]),
            ..*x
        };
        if let Some(last) = mapped
            .last_mut()
            .filter(|prev: &&mut Section| prev.at == at_2)
        {
            *last = next;
        } else {
            mapped.push(next);
        }
    }
    if let Some(first) = mapped.first_mut() {
        first.from = 0.0;
        first.ease = None;
    }
    for i in 1..mapped.len() {
        let (left, right) = mapped.split_at_mut(i);
        let prev = &left[i - 1];
        right[0].from = prev.from + (right[0].at - prev.at) as f64 * prev.speed;
    }
    s.sections = mapped.into();
    s.effect = None;
}

pub(crate) fn fades<'a>(list: impl IntoIterator<Item = &'a mut Option<SoundFade>>, r: Rates) {
    for f in list.into_iter().flatten() {
        f.frames *= r.scale();
    }
}

fn takes(p: &Project, t: &mut Takes, walk: f64, r: Rates) {
    let (mut n, was) = (0, t.current);
    t.list.retain_mut(|x| {
        n += 1;
        let Some(s) = x.source.as_mut() else {
            return true;
        };
        let still = s
            .media
            .and_then(|id| p.media(id))
            .is_some_and(Media::is_still);
        if still {
            s.source_in = r.frame(s.source_in);
            s.phase = 0.0;
        } else {
            let exact = at_rate(s.source_in as f64 + s.phase + walk, r.to.over(r.from));
            (s.source_in, s.phase) = split_source_pos(exact);
        }
        s.duration = r.frame(s.duration).max(0);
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
    let drift = c.linked_at.map(|was_at| was_start - c.source_in - was_at);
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
    let follow = match (c.video, c.link.and_then(|l| pictures.get(&l))) {
        (false, Some(&by)) => (rounding(was_start, r) - by) / r.scale(),
        _ => 0.0,
    };
    let walk = if c.unretimed() {
        follow
    } else {
        c.pace().walk(follow)
    };
    let still = p.clip_media(c).is_some_and(Media::is_still);
    if c.is_generator() || still {
        c.source_in = r.frame(c.source_in);
        c.phase = 0.0;
    } else {
        let was_pos = c.source_pos();
        c.set_source_pos(at_rate(was_pos + walk, r.to.over(r.from)));
    }
    if let Some(s) = c.speed.as_mut() {
        speed(s, was_start, start, r);
        if s.sections.len() == 1 && (s.sections[0].speed - 1.0).abs() <= TIME_EPS {
            c.speed = None;
        }
    }
    (*at, c.duration) = (start, end - start);
    if let Some(mut takes_val) = c.takes.take() {
        let untrimmed = takes_val.shown == was_end - was_start;
        takes(p, &mut takes_val, walk, r);
        if untrimmed {
            takes_val.shown = c.duration;
        }
        c.takes = Some(takes_val);
    }
    for k in &mut c.markers {
        on_clip(&mut k.at, &mut k.duration, r);
    }
    c.linked_at = drift.map(|d| start - c.source_in - conv(d));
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

fn tracks(p: &Project, list: &mut Tracks, r: Rates) {
    for ti in 0..list.len() {
        list.track_mut(ti).automation.retimed(|f| r.frame(f));
    }
    content(p, list, r);
}

fn sheet(p: &Project, s: &mut Sheet, r: Rates) {
    tracks(p, &mut s.tracks, r);
    marks(&mut s.marks, r);
    s.markers.iter_mut().for_each(|k| marker(k, r));
    s.fps = r.to;
}

fn timeline(p: &Project, t: &mut Timeline, r: Rates) {
    sheet(p, &mut t.sheet, r);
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
        tracks(&was, &mut p.draft.tracks, r);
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

fn each(p: &mut Project, to: &[(TimelineId, Rational, bool)], open: Rational) -> Retimed {
    let was = p.clone();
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
            timeline(&was, t, r);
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
