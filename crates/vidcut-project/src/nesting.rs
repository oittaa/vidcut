use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::conform;
use crate::model::{
    Clip, Compound, Played, Project, Sheet, SheetId, Timed, Timeline, TimelineId, TrackKind,
    TrackView, Tracks, Transition,
};
use crate::pace::{ClipPlay, TIME_EPS, at_rate, paced, paced_keys};
use crate::time::Rational;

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

pub fn is_nested(p: &Project, id: TimelineId) -> bool {
    p.timelines.iter().any(|t| t.id == id)
}

pub fn active_grade(p: &Project, id: TimelineId) -> Option<(crate::model::Grade, Rational)> {
    let t = p.whole_timeline(id)?;
    let grade = t.grade.filter(|g| g.is_active())?;
    Some((grade, t.sheet.fps))
}

pub fn height(p: &Project, id: TimelineId) -> Option<u32> {
    p.find_timeline(id).map(|t| t.format(&p.settings).height)
}

pub fn lowered(p: &Project, sheet_id: &SheetId) -> Option<Project> {
    let unlowered = |id: TimelineId| is_nested(p, id) && p.compound(id).is_none();
    let uses = |tracks: &Tracks| tracks.compounds_held().any(unlowered);
    if !uses(p.tracks(sheet_id)) && !p.compounds.iter().any(|k| uses(&k.sheet.tracks)) {
        return None;
    }
    let mut out = p.clone();
    let mut all = out.compounds.to_vec();
    let missing = (p.timelines.iter()).filter(|t| p.compound(t.id).is_none());
    all.extend(missing.map(|t| compound_of(t, length_of(t))));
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
        id: t.id,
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

pub fn frames(_: &Project, t: &Timeline) -> i64 {
    length_of(t)
}

pub fn lengths(p: &Project) -> HashMap<TimelineId, (i64, Rational)> {
    (p.timelines.iter())
        .map(|t| (t.id, (length_of(t), t.sheet.fps)))
        .collect()
}

fn length_of(t: &Timeline) -> i64 {
    end_of(&t.sheet.tracks).max(t.nested_end.unwrap_or(0))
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
    let mut out = k.sheet().tracks.clone();
    out.retain(|t| t.kind == kind && t.has_clips() && plays_track(k, c, t));
    out
}

pub fn end_of(whole: &Tracks) -> i64 {
    let last = whole.iter().map(TrackView::end).max().unwrap_or(0);
    let fades = whole.iter().flat_map(|t| {
        let list = &t.head.transitions;
        let near = t.clips.within(last - list.reach(), i64::MAX);
        near.into_iter().flat_map(|c| {
            let out = move |x: &&Transition| x.to.is_none() && x.from == Some(c.id);
            list.on(c.id).filter(out).map(move |x| c.end() + x.after)
        })
    });
    fades.fold(last, i64::max)
}

pub fn length<'a>(p: &Project, sheet_id: &SheetId, k: impl Into<Played<'a>>) -> i64 {
    let k = k.into();
    match sheet_id.compound() == Some(k.id()) {
        true => k.frames(p).max(p.end(sheet_id)),
        false => k.frames(p),
    }
}

pub fn stretches(c: Timed<&Clip>, kind: TrackKind) -> Vec<Timed> {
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
            let mut part = c.cloned();
            part.move_head(a - c.start);
            part.duration = b - a;
            part
        })
        .collect()
}

pub fn inside(x: Timed<&Clip>, c: Timed<&Clip>) -> Option<(Timed, Run)> {
    let r = Rational::ONE;
    inside_at(x, c, r, r, 0).into_iter().next()
}

pub fn inside_at(
    x: Timed<&Clip>,
    c: Timed<&Clip>,
    host_fps: Rational,
    inner_fps: Rational,
    inner_frames: i64,
) -> Vec<(Timed, Run)> {
    seen_at(x, c, (x.start, x.end()), host_fps, inner_fps, inner_frames)
}

pub fn seen(x: Timed<&Clip>, c: Timed<&Clip>, (lo, hi): (i64, i64)) -> Option<(Timed, Run)> {
    let r = Rational::ONE;
    seen_at(x, c, (lo, hi), r, r, 0).into_iter().next()
}

pub fn seen_at(
    x: Timed<&Clip>,
    c: Timed<&Clip>,
    (lo, hi): (i64, i64),
    host_fps: Rational,
    inner_fps: Rational,
    inner_frames: i64,
) -> Vec<(Timed, Run)> {
    if hi <= lo || c.duration <= 0 {
        return Vec::new();
    }
    let per_frame = inner_fps.over(host_fps);
    let play = ClipPlay::new(c.source_in, c.phase, c.pace(), per_frame);
    let mut segs: Vec<(i64, i64, Option<i64>)> = Vec::new();
    let mut cur: Option<(i64, i64, Option<i64>)> = None;
    for k in 0..c.duration {
        let raw = play.raw_media_frame(k);
        let f = if inner_frames > 0 {
            raw.clamp(0, inner_frames - 1)
        } else {
            raw
        };
        let state = (lo..hi).contains(&f).then_some((raw != f).then_some(f));
        match (cur, state) {
            (Some((a, b, tag)), Some(next)) if b == k && tag == next => {
                cur = Some((a, k + 1, tag));
            }
            (Some(done), Some(next)) => {
                segs.push(done);
                cur = Some((k, k + 1, next));
            }
            (None, Some(next)) => {
                cur = Some((k, k + 1, next));
            }
            (Some(done), None) => {
                segs.push(done);
                cur = None;
            }
            (None, None) => {}
        }
    }
    if let Some(done) = cur {
        segs.push(done);
    }
    let to_host = host_fps.over(inner_fps);
    let x_dur_host = at_rate(x.duration as f64, to_host).round().max(1.0) as i64;
    let rates = conform::Rates::new(inner_fps, host_fps);
    let mut out = Vec::with_capacity(segs.len());
    for (k0, k1, hold) in segs {
        let mut y = x.cloned();
        if let Some(r) = rates {
            y.renumber(&r.on(None));
            if let Some(a) = y.audio.as_mut() {
                conform::fades([&mut a.fade_in, &mut a.fade_out], r);
            }
            if let Some(s) = y.speed.as_mut() {
                conform::speed(s, x.start, r.frame(x.start), r);
            }
        }
        let held = hold.is_some() || (k0..k1).all(|k| c.pace().rate(k) == 0.0);
        if held {
            let f_ref = hold.unwrap_or_else(|| play.raw_media_frame(k0));
            let u_freeze = f_ref - x.start;
            let walked = at_rate(u_freeze as f64, to_host).round() as i64;
            let pos_inner = if x.unretimed() {
                x.source_pos() + u_freeze as f64
            } else {
                x.play().frame_pos(u_freeze)
            };
            let first_key = match rates {
                Some(r) => r.frame(x.content_from(u_freeze)),
                None => x.content_from(u_freeze),
            };
            y.set_source_pos(at_rate(pos_inner, to_host));
            if let Some(s) = y.speed.as_mut() {
                s.skip += walked;
            }
            (y.start, y.duration) = (c.start + k0, k1 - k0);
            let freeze_speed = crate::model::Speed {
                sections: crate::model::Speed::constant(0.0).sections,
                skip: 0,
                effect: None,
            };
            y.speed = Some(freeze_speed);
            let mut tmp = c.cloned();
            tmp.speed = Some(crate::model::Speed::constant(0.0));
            tmp.duration = c.duration;
            paced_keys(&mut y, &tmp, k0, first_key);
            let run = Run {
                at: walked,
                of: x_dur_host,
                held: true,
            };
            out.push((y, run));
            continue;
        }
        let u_inner = play.exact_media_pos(k0 as f64) - x.start as f64;
        let walked = at_rate(u_inner, to_host).round() as i64;
        let u_frame = play.raw_media_frame(k0) - x.start;
        let first_key = match rates {
            Some(r) => r.frame(x.content_from(u_frame)),
            None => x.content_from(u_frame),
        };
        let pos_inner = x.source_pos()
            + if x.unretimed() {
                u_inner
            } else {
                x.pace().walk(u_inner)
            };
        y.set_source_pos(at_rate(pos_inner, to_host));
        if let Some(s) = y.speed.as_mut() {
            s.skip += walked;
        }
        (y.start, y.duration) = (c.start + k0, k1 - k0);
        if c.speed.is_some() {
            let own = y.speed.take();
            y.speed = paced(&c, own.as_ref(), k0);
            paced_keys(&mut y, &c, k0, first_key);
        }
        let run = if c.speed.is_some() {
            let speed = (k0..k1)
                .map(|k| c.pace().rate(k))
                .find(|&v| v.abs() > TIME_EPS)
                .unwrap_or(0.0);
            if (speed).abs() <= TIME_EPS {
                Run {
                    at: walked,
                    of: x_dur_host,
                    held: true,
                }
            } else {
                let walked_run = if speed < 0.0 {
                    at_rate((play.raw_media_frame(k0) - x.start) as f64, to_host).round() as i64
                } else {
                    walked
                };
                let of = (x_dur_host as f64 / speed).round() as i64;
                Run {
                    at: (walked_run as f64 / speed).round() as i64 - y.start,
                    of: if of == 0 { speed.signum() as i64 } else { of },
                    held: false,
                }
            }
        } else {
            Run {
                at: walked - y.start,
                of: x_dur_host,
                held: false,
            }
        };
        out.push((y, run));
    }
    out
}

impl Run {
    pub fn after(&self, k: i64) -> Self {
        Self {
            at: if self.held { self.at } else { self.at + k },
            ..*self
        }
    }

    pub fn top(&self, k: i64, picture: f64, (lift, travel): (f64, f64)) -> f64 {
        let (at, of) = match self.of < 0 {
            true => (-(self.at + k), -self.of),
            false => (self.at + k, self.of.max(1)),
        };
        let t = (at as f64 + 1.0) / of as f64;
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::model::{ClipId, ClipSource, MediaId, Section, Speed};

    #[test]
    fn seen_at_keeps_inner_speed_skip_and_moving_ramp_starting_at_zero() {
        let mut inner = Clip::new(ClipId::new(1), ClipSource::Media(MediaId::new(1)));
        inner.duration = 20;
        inner.source_in = 10;
        inner.speed = Some(Speed {
            sections: Arc::from([
                Section {
                    at: 0,
                    from: 0.0,
                    speed: 1.0,
                    ease: None,
                },
                Section {
                    at: 10,
                    from: 10.0,
                    speed: 2.0,
                    ease: None,
                },
            ]),
            skip: 5,
            effect: None,
        });
        let mut outer = Clip::new(
            ClipId::new(2),
            ClipSource::Timeline {
                id: TimelineId::new(1),
                angle: None,
            },
        );
        outer.duration = 10;
        let kept = seen_at(
            Timed {
                start: 0,
                clip: &inner,
            },
            Timed {
                start: 0,
                clip: &outer,
            },
            (0, 20),
            Rational::new(24, 1).unwrap(),
            Rational::new(24, 1).unwrap(),
            20,
        );
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0.speed.as_ref().unwrap().skip, 5);
        assert!(!kept[0].1.held);

        let mut ramp_outer = Clip::new(
            ClipId::new(3),
            ClipSource::Timeline {
                id: TimelineId::new(1),
                angle: None,
            },
        );
        ramp_outer.duration = 10;
        ramp_outer.speed = Some(Speed {
            sections: Arc::from([
                Section {
                    at: 0,
                    from: 0.0,
                    speed: 0.0,
                    ease: None,
                },
                Section {
                    at: 5,
                    from: 0.0,
                    speed: 1.0,
                    ease: None,
                },
            ]),
            skip: 0,
            effect: None,
        });
        let ramped = seen_at(
            Timed {
                start: 0,
                clip: &inner,
            },
            Timed {
                start: 0,
                clip: &ramp_outer,
            },
            (0, 20),
            Rational::new(24, 1).unwrap(),
            Rational::new(24, 1).unwrap(),
            20,
        );
        assert_eq!(ramped.len(), 1);
        assert!(!ramped[0].1.held);
    }
}
