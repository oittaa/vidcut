use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::model::{
    Clip, ClipRef, Compound, Project, Timeline, TimelineSettings, TrackKind, TrackView, Tracks,
    Transition,
};
use crate::pace::{paced, paced_keys, shown_between};
use crate::time::{Rational, rescale};

pub const NESTED: usize = 8;

/// Where a piece is in its clip, which a moving title and a Dynamic Zoom
/// are placed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    /// Frames of the clip before the piece's first.
    pub at: i64,
    /// The clip's length in frames, negative where it plays backward.
    pub of: i64,
    /// The clip stays on its frame `at`, as in a frozen compound clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

pub fn is_nested(p: &Project, id: &str) -> bool {
    p.timelines.iter().any(|t| t.id == id)
}

pub fn active_grade(p: &Project, id: &str) -> Option<(crate::model::Grade, Rational)> {
    let t = p.whole_timeline(id)?;
    let fps = format(p, &t).fps;
    let grade = t.grade.filter(|g| g.is_active())?;
    Some((grade, fps))
}

pub fn height(p: &Project, id: &str) -> Option<u32> {
    p.find_timeline(id).map(|t| format(p, t).height)
}

pub fn format(p: &Project, t: &Timeline) -> TimelineSettings {
    t.own.unwrap_or_else(|| TimelineSettings::of(&p.settings))
}

fn sheets(p: &Project) -> Vec<(Rational, &Tracks)> {
    let mut out = vec![(p.fps(), &p.tracks)];
    let open_t = p.checked_out_timeline();
    for t in p.timelines.iter().filter(|t| Some(t.id.as_str()) != open_t) {
        out.push((format(p, t).fps, &t.tracks));
    }
    let open_k = p.checked_out_compound();
    for k in p.compounds.iter().filter(|k| Some(k.id.as_str()) != open_k) {
        out.push((k.fps, &k.tracks));
    }
    out
}

fn at_least(hi: i64, from: Rational, to: Rational) -> i64 {
    let mut f = rescale(hi, from, to);
    while rescale(f, to, from) < hi {
        f += 1;
    }
    f
}

pub fn reached(p: &Project) -> HashMap<String, Vec<(Rational, i64)>> {
    let mut out: HashMap<String, Vec<(Rational, i64)>> = HashMap::new();
    for (fps, tracks) in sheets(p) {
        for (id, end) in tracks.compound_ends() {
            if is_nested(p, id) {
                out.entry(id.to_string()).or_default().push((fps, end));
            }
        }
    }
    out
}

fn mirror(p: &Project, t: &Timeline, reach: Option<&Vec<(Rational, i64)>>) -> Compound {
    let (tracks, markers, marks) = match p.checked_out_timeline() == Some(t.id.as_str()) {
        true => (p.tracks.clone(), p.markers.clone(), p.marks.clone()),
        false => (t.tracks.clone(), t.markers.clone(), t.marks.clone()),
    };
    let f = format(p, t);
    let frames = (reach.into_iter().flatten())
        .map(|&(host, hi)| at_least(hi, host, f.fps))
        .fold(end_of(&tracks).max(t.nested_end.unwrap_or(0)), i64::max);
    Compound {
        id: t.id.clone(),
        name: t.name.clone(),
        bin: String::new(),
        removed: false,
        sequence_id: crate::otio_json::stack_id(&json!({ "timeline": t.id, "name": t.name })),
        fps: f.fps,
        drop_frame: f.counts_drop_frame(),
        start_tc: t.start_tc,
        frames,
        tracks,
        marks,
        markers,
        kept_otio: None,
        multicam: false,
        multicam_audio: Default::default(),
    }
}

pub fn synced(p: &mut Project) {
    let reach = reached(p);
    let made: Vec<Compound> = (p.timelines.iter())
        .map(|t| mirror(p, t, reach.get(&t.id)))
        .collect();
    p.nested = made.into();
}

pub fn lowered(p: &Project) -> Option<Project> {
    let uses = |tracks: &Tracks| tracks.compounds_held().any(|id| is_nested(p, id));
    if !uses(&p.tracks) && !p.compounds.iter().any(|k| uses(&k.tracks)) {
        return None;
    }
    let mut out = p.clone();
    let mut all = out.compounds.to_vec();
    all.extend(out.nested.iter().cloned());
    out.compounds = all.into();
    out.nested = Default::default();
    Some(out)
}

pub fn plays_track<'a>(k: &Compound, c: impl Into<ClipRef<'a>>, t: TrackView<'_>) -> bool {
    let c = c.into();
    let Some(n) = c.angle.filter(|_| k.multicam) else {
        return true;
    };
    let kind = match c.video {
        true => TrackKind::Video,
        false => TrackKind::Audio,
    };
    t.kind == kind && t.number() == n as usize
}

pub fn kept(whole: &Tracks, kind: TrackKind) -> Tracks {
    let mut out = whole.clone();
    out.retain(|t| t.kind == kind && t.has_clips());
    out
}

pub fn played_tracks<'a>(k: &Compound, c: impl Into<ClipRef<'a>>, kind: TrackKind) -> Tracks {
    let c = c.into();
    let mut out = kept(&k.tracks, kind);
    out.retain(|t| plays_track(k, c, t));
    out
}

pub fn end_of(whole: &Tracks) -> i64 {
    let last = whole.iter().map(TrackView::end).max().unwrap_or(0);
    let fades = whole.iter().flat_map(|t| {
        let list = &t.head.transitions;
        let near = t.clips.within(last - list.reach(), i64::MAX);
        near.into_iter().flat_map(move |c| {
            let out = move |x: &&Transition| x.to.is_none() && x.from.as_ref() == Some(c.id);
            list.on(c.id).filter(out).map(move |x| c.end() + x.after)
        })
    });
    fades.fold(last, i64::max)
}

pub fn length(p: &Project, k: &Compound) -> i64 {
    match p.checked_out_compound() == Some(k.id.as_str()) {
        true => k.frames.max(p.end()),
        false => k.frames,
    }
}

pub fn stretches<'a>(c: impl Into<ClipRef<'a>>, kind: TrackKind) -> Vec<Clip> {
    let c = c.into();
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
            let mut part = c.to_clip();
            part.move_head(a - c.start);
            part.duration = b - a;
            part
        })
        .collect()
}

pub fn inside<'a, 'b>(x: impl Into<ClipRef<'a>>, c: impl Into<ClipRef<'b>>) -> Option<(Clip, Run)> {
    let x = x.into();
    let bounds = (x.start, x.end());
    seen(x, c, bounds)
}

pub fn seen<'a, 'b>(
    x: impl Into<ClipRef<'a>>,
    c: impl Into<ClipRef<'b>>,
    (lo, hi): (i64, i64),
) -> Option<(Clip, Run)> {
    let x = x.into();
    let c = c.into();
    if c.speed.is_some() {
        let speed = c.pace().rate(0);
        let (k0, k1) = shown_between(c, lo, hi)?;
        let mut y = x.to_clip();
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
    let mut y = x.to_clip();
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

impl Run {
    pub fn after(&self, k: i64) -> Self {
        Self {
            at: if self.held { self.at } else { self.at + k },
            ..*self
        }
    }

    pub fn top(&self, k: i64, picture: f64, (lift, travel): (f64, f64)) -> f64 {
        let t = ((self.at + k) as f64 + 1.0) / self.of.max(1) as f64;
        picture + lift - t * travel
    }

    pub fn share(&self) -> f64 {
        if self.of == 0 {
            0.0
        } else {
            self.at as f64 / self.of as f64
        }
    }
}
