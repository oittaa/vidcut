use serde_json::{Value, json};

use vidcut_project::automation::{Move, OnStop, Param, Point, Ramp, RecordMode, Touch, line_at};
use vidcut_project::error::{Error, Result};
use vidcut_project::fader::fader_px;
use vidcut_project::model::TrackView;
use vidcut_project::model::{Project, Vca};

const FIT_ERROR: f64 = 1e-4;

pub type Span = (i64, Option<i64>);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pass {
    pub mode: RecordMode,
    pub on_stop: OnStop,
    pub glide: i64,
}

impl Pass {
    pub fn of(p: &Project, glide_ms: u32) -> Self {
        Self {
            mode: p.settings.automation_mode,
            on_stop: p.settings.automation_on_stop,
            glide: glide_frames(p, glide_ms),
        }
    }

    pub fn trims(&self, param: Param) -> bool {
        self.mode == RecordMode::Trim && !param.switched()
    }
}

pub fn glide_frames(p: &Project, ms: u32) -> i64 {
    ((f64::from(ms) * p.fps().as_f64() / 1000.0).round() as i64).max(1)
}

pub fn latched(p: &Project, t: TrackView<'_>, param: Param) -> Result<bool> {
    latched_strip(p, &t.id, t.automation_armed, false, param)
}

pub fn latched_vca(p: &Project, v: &Vca, param: Param) -> Result<bool> {
    latched_strip(p, &v.id(), v.automation_armed, true, param)
}

fn latched_strip(p: &Project, id: &str, armed: bool, is_vca: bool, param: Param) -> Result<bool> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: automation is on the tracks of a timeline",
        ));
    }
    if !p.automation_on() {
        return Err(Error::invalid(
            "the Automation button is off: turn it on with automation.button",
        ));
    }
    if is_vca && param == Param::Pan {
        return Err(Error::invalid(format!(
            "{id} has no pan: a VCA automates fader and mute"
        )));
    }
    if !p.settings.automation_enables.contains(&param) {
        return Err(Error::invalid(format!(
            "the {} Enable is off: turn it on with project.set automation_enables",
            param.title()
        )));
    }
    match p.settings.automation_touch {
        Touch::Off if !armed => Err(Error::invalid(format!(
            "Touch is off and {id} is not armed: arm it with {} automation_armed",
            if is_vca { "vca.set" } else { "track.set" }
        ))),
        Touch::Off | Touch::Latch => Ok(true),
        Touch::Snap => Ok(false),
        Touch::SnapLatch => Ok(param != Param::Fader),
    }
}

pub fn record(p: &mut Project, moves: &[Move], stop: i64, glide_ms: u32) -> Result<Value> {
    if moves.is_empty() {
        return Err(Error::usage("give the moves of the pass"));
    }
    if stop < 0 {
        return Err(Error::invalid(
            "the stop is before the start of the timeline",
        ));
    }
    let pass = Pass::of(p, glide_ms);
    let mut controls: Vec<(&str, Param)> = Vec::new();
    for m in moves {
        if !controls.contains(&(m.track.as_str(), m.param)) {
            controls.push((m.track.as_str(), m.param));
        }
    }
    let mut out = Vec::new();
    for &(track, param) in &controls {
        super::automation::check_shown(p, track, param)?;
        let mine: Vec<&Move> = (moves.iter())
            .filter(|m| m.track == track && m.param == param)
            .collect();
        let (points, span) = if let Some(v) = p.vca(track) {
            let latch = latched_vca(p, v, param)?;
            written_vca(v, param, &mine, &pass, latch, stop)?
        } else {
            let t = p.track(track).expect("found");
            let latch = latched(p, t, param)?;
            written(t, param, &mine, &pass, latch, stop)?
        };
        out.push((track, param, points, span));
    }
    let mut spans = Vec::new();
    for (track, param, points, (from, to)) in out {
        *super::automation::points_mut_shown(p, track, param)? = points;
        let mut v = json!({ "track": track, "param": param, "from": from });
        if let Some(to) = to {
            v["to"] = json!(to);
        }
        spans.push(v);
    }
    Ok(json!(spans))
}

struct Run {
    points: Vec<Point>,
    release: Option<i64>,
}

pub fn written(
    t: TrackView<'_>,
    param: Param,
    moves: &[&Move],
    pass: &Pass,
    latch: bool,
    stop: i64,
) -> Result<(Vec<Point>, Span)> {
    let line = (
        t.automation.points(param),
        super::automation::own_value(t.head, param),
    );
    lines(&t.id, line, param, moves, pass, latch, stop)
}

pub fn written_vca(
    v: &Vca,
    param: Param,
    moves: &[&Move],
    pass: &Pass,
    latch: bool,
    stop: i64,
) -> Result<(Vec<Point>, Span)> {
    let id = v.id();
    let line = (
        v.automation.points(param),
        super::automation::vca_own_value(v, param),
    );
    lines(&id, line, param, moves, pass, latch, stop)
}

pub fn lines(
    track: &str,
    (old, own): (&[Point], f64),
    param: Param,
    moves: &[&Move],
    pass: &Pass,
    latch: bool,
    stop: i64,
) -> Result<(Vec<Point>, Span)> {
    let runs = runs(track, param, moves, latch, stop)?;
    let mut points = old.to_vec();
    let mut span: Option<Span> = None;
    for run in &runs {
        let (next, (a, z)) = applied(&points, own, param, run, pass, stop);
        points = next;
        span = Some(match span {
            None => (a, z),
            Some((a0, z0)) => (a0.min(a), z0.zip(z).map(|(x, y)| x.max(y))),
        });
    }
    let span = span.ok_or_else(|| Error::usage("give the moves of the pass"))?;
    Ok((points, span))
}

fn runs(track: &str, param: Param, moves: &[&Move], latch: bool, stop: i64) -> Result<Vec<Run>> {
    let name = param.title().to_lowercase();
    let mut runs = Vec::new();
    for m in moves {
        let mut points = (m.points.iter().rev())
            .map(|k| match (0..=stop).contains(&k.frame) {
                true => Ok(Point {
                    frame: k.frame,
                    value: param.checked(k.value)?,
                }),
                false => Err(Error::invalid(format!(
                    "the {track} {name} moves at frame {}: outside the pass, from 0 to the stop {stop}",
                    k.frame
                ))),
            })
            .collect::<Result<Vec<_>>>()?;
        points.sort_by_key(|k| k.frame);
        points.dedup_by_key(|k| k.frame);
        let Some(last) = points.last() else {
            return Err(Error::usage(format!(
                "the move of the {track} {name} has no points"
            )));
        };
        if let Some(r) = m.release
            && (r < last.frame || r > stop)
        {
            return Err(Error::invalid(format!(
                "the {track} {name} lets go at frame {r}: before its last point or after the stop"
            )));
        }
        runs.push(Run {
            points,
            release: m.release,
        });
    }
    runs.sort_by_key(|r| r.points[0].frame);
    for w in runs.windows(2) {
        if w[1].points[0].frame <= w[0].release.unwrap_or(stop) {
            return Err(Error::invalid(format!(
                "two moves of the {track} {name} overlap"
            )));
        }
    }
    if !latch {
        return Ok(runs);
    }
    let mut points: Vec<Point> = Vec::new();
    for r in &runs {
        let first = r.points[0].frame;
        if let Some(&held) = points.last()
            && first - 1 > held.frame
        {
            points.push(Point {
                frame: first - 1,
                value: held.value,
            });
        }
        points.extend(&r.points);
    }
    Ok(vec![Run {
        points,
        release: None,
    }])
}

fn applied(
    old: &[Point],
    own: f64,
    param: Param,
    run: &Run,
    pass: &Pass,
    stop: i64,
) -> (Vec<Point>, Span) {
    let line = |f: i64| line_at(old, param.ramp(), f as f64).unwrap_or(own);
    let trim = pass.trims(param);
    let back = |f: i64| Point {
        frame: f,
        value: if trim { 0.0 } else { line(f) },
    };
    let rec = &run.points;
    let a = rec[0].frame;
    let last = rec[rec.len() - 1].value;
    let held = |f: i64| Point {
        frame: f,
        value: last,
    };
    let mut new = rec.clone();
    let z = match run.release {
        Some(r) => {
            new.extend([held(r), back(r + pass.glide)]);
            Some(r + pass.glide)
        }
        None => {
            new.push(held(stop));
            match pass.on_stop {
                OnStop::Hold => None,
                OnStop::Return => {
                    new.push(back(stop + pass.glide));
                    Some(stop + pass.glide)
                }
                OnStop::Event => old.iter().find(|k| k.frame > stop).map(|n| {
                    new.push(held(n.frame - 1));
                    n.frame - 1
                }),
            }
        }
    };
    let new = merged(new);
    let inside = |f: i64| f >= a && z.is_none_or(|z| f <= z);
    let new = match trim {
        false => thinned(new),
        true => {
            let fixed: Vec<i64> = (old.iter().map(|k| k.frame))
                .filter(|&f| inside(f))
                .collect();
            let range = param.range();
            let end = (new.iter().map(|k| k.frame))
                .chain(fixed.iter().copied())
                .max()
                .unwrap_or(a);
            let summed = (a..=end)
                .map(|f| {
                    let by = line_at(&new, Ramp::Straight, f as f64).unwrap_or(0.0);
                    Point {
                        frame: f,
                        value: (line(f) + by).clamp(*range.start(), *range.end()),
                    }
                })
                .collect();
            fitted(summed, &fixed, param)
        }
    };
    let mut points: Vec<Point> = old.iter().copied().filter(|k| k.frame < a).collect();
    if a > 0 && points.last().is_none_or(|k| k.frame != a - 1) {
        points.push(Point {
            frame: a - 1,
            value: line(a - 1),
        });
    }
    points.extend(new);
    points.extend(
        old.iter()
            .copied()
            .filter(|k| z.is_some_and(|z| k.frame > z)),
    );
    (points, (a, z))
}

fn merged(mut points: Vec<Point>) -> Vec<Point> {
    points.sort_by_key(|k| k.frame);
    let mut out: Vec<Point> = Vec::with_capacity(points.len());
    for k in points {
        match out.last_mut() {
            Some(x) if x.frame == k.frame => *x = k,
            _ => out.push(k),
        }
    }
    out
}

fn thinned(points: Vec<Point>) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(points.len());
    for (i, k) in points.iter().enumerate() {
        let flat = match (out.last(), points.get(i + 1)) {
            (Some(a), Some(b)) => a.value == k.value && b.value == k.value,
            _ => false,
        };
        if !flat {
            out.push(*k);
        }
    }
    out
}

fn fitted(points: Vec<Point>, fixed: &[i64], param: Param) -> Vec<Point> {
    let scale = |v: f64| match param.ramp() {
        Ramp::Fader => fader_px(v),
        _ => v,
    };
    let range = param.range();
    let error = (scale(*range.end()) - scale(*range.start())).abs() * FIT_ERROR;
    let open = (f64::NEG_INFINITY, f64::INFINITY);
    let mut out: Vec<Point> = Vec::new();
    let Some(&first) = points.first() else {
        return out;
    };
    out.push(first);
    let mut anchor = first;
    let mut cone = open;
    for (i, &k) in points.iter().enumerate().skip(1) {
        let slope = |from: Point, by: f64| {
            (scale(k.value) + by - scale(from.value)) / (k.frame - from.frame) as f64
        };
        if !(cone.0..=cone.1).contains(&slope(anchor, 0.0)) {
            anchor = points[i - 1];
            out.push(anchor);
            cone = open;
        }
        cone = (
            cone.0.max(slope(anchor, -error)),
            cone.1.min(slope(anchor, error)),
        );
        if i == points.len() - 1 || fixed.contains(&k.frame) {
            out.push(k);
            anchor = k;
            cone = open;
        }
    }
    out
}
