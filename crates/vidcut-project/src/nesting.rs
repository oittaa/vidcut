use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::model::{
    Clip, Compound, Played, Project, Sheet, Timeline, TrackKind, TrackView, Tracks, Transition,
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
    let grade = t.grade.filter(|g| g.is_active())?;
    Some((grade, t.sheet.fps))
}

pub fn height(p: &Project, id: &str) -> Option<u32> {
    p.find_timeline(id).map(|t| t.format(&p.settings).height)
}

fn sheets(p: &Project) -> Vec<(Rational, &Tracks)> {
    let mut out = vec![(p.fps(), p.tracks())];
    let open_t = p.place_timeline();
    for t in p.timelines.iter().filter(|t| Some(t.id.as_str()) != open_t) {
        out.push((t.sheet.fps, &t.sheet.tracks));
    }
    let open_k = p.place_compound();
    for k in p.compounds.iter().filter(|k| Some(k.id.as_str()) != open_k) {
        out.push((k.sheet.fps, &k.sheet.tracks));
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

pub fn lowered(p: &Project) -> Option<Project> {
    let unlowered = |id: &str| is_nested(p, id) && p.compound(id).is_none();
    let uses = |tracks: &Tracks| tracks.compounds_held().any(unlowered);
    if !uses(p.tracks()) && !p.compounds.iter().any(|k| uses(&k.sheet.tracks)) {
        return None;
    }
    let reach = reached(p);
    let mut out = p.clone();
    let mut all = out.compounds.to_vec();
    let missing = (p.timelines.iter()).filter(|t| p.compound(&t.id).is_none());
    all.extend(missing.map(|t| compound_of(t, length_of(t, reach.get(&t.id)))));
    out.compounds = all.into();
    Some(out)
}

pub fn sequence_id(t: &Timeline) -> String {
    crate::otio_json::stack_id(&json!({ "timeline": t.id, "name": t.name }))
}

pub fn as_compound(p: &Project, t: &Timeline) -> Compound {
    compound_of(t, frames(p, t))
}

fn compound_of(t: &Timeline, frames: i64) -> Compound {
    Compound {
        id: t.id.clone(),
        name: t.name.clone(),
        bin: String::new(),
        removed: false,
        sequence_id: sequence_id(t),
        frames,
        sheet: Sheet {
            drop_frame: t.sheet.counts_drop_frame(),
            ..t.sheet.clone()
        },
        kept_otio: None,
        multicam: false,
        multicam_audio: Default::default(),
    }
}

pub fn frames(p: &Project, t: &Timeline) -> i64 {
    length_of(t, reached(p).get(&t.id))
}

pub fn lengths(p: &Project) -> HashMap<String, i64> {
    let reach = reached(p);
    (p.timelines.iter())
        .map(|t| (t.id.clone(), length_of(t, reach.get(&t.id))))
        .collect()
}

fn length_of(t: &Timeline, reach: Option<&Vec<(Rational, i64)>>) -> i64 {
    (reach.into_iter().flatten())
        .map(|&(host, hi)| at_least(hi, host, t.sheet.fps))
        .fold(
            end_of(&t.sheet.tracks).max(t.nested_end.unwrap_or(0)),
            i64::max,
        )
}

pub fn plays_track<'a>(k: impl Into<Played<'a>>, c: &Clip, t: TrackView<'_>) -> bool {
    let k = k.into();
    let Some(n) = c.angle().filter(|_| k.multicam()) else {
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

pub fn played_tracks<'a>(k: impl Into<Played<'a>>, c: &Clip, kind: TrackKind) -> Tracks {
    let k = k.into();
    let mut out = kept(&k.sheet().tracks, kind);
    out.retain(|t| plays_track(k, c, t));
    out
}

pub fn end_of(whole: &Tracks) -> i64 {
    let last = whole.iter().map(TrackView::end).max().unwrap_or(0);
    let fades = whole.iter().flat_map(|t| {
        let list = &t.head.transitions;
        let near = t.clips.within(last - list.reach(), i64::MAX);
        near.into_iter().flat_map(|c| {
            let out = |x: &&Transition| x.to.is_none() && x.from == Some(c.id);
            list.on(c.id).filter(out).map(|x| c.end() + x.after)
        })
    });
    fades.fold(last, i64::max)
}

pub fn length<'a>(p: &Project, k: impl Into<Played<'a>>) -> i64 {
    let k = k.into();
    match p.place_compound() == Some(k.id()) {
        true => k.frames(p).max(p.end()),
        false => k.frames(p),
    }
}

pub fn stretches(c: &Clip, kind: TrackKind) -> Vec<Clip> {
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

pub fn inside(x: &Clip, c: &Clip) -> Option<(Clip, Run)> {
    seen(x, c, (x.start, x.end()))
}

pub fn seen(x: &Clip, c: &Clip, (lo, hi): (i64, i64)) -> Option<(Clip, Run)> {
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
