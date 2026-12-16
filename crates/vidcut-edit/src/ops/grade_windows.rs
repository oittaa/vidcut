use std::sync::Arc;
use vidcut_project::model::SheetId;

use vidcut_project::error::{Error, Result};
use vidcut_project::grade_keys::corners;
use vidcut_project::model::{
    CurvePoint, DynamicsProfile, Grade, GradeKeyKind, GradeNode, GradeWindow, Project, WindowKey,
    WindowKind, WindowMove, WindowShape, WindowTrack,
};
use vidcut_project::motion::{MATRICES_KEPT, POLYGON_LEAST, POLYGON_MOST};
use vidcut_project::stabilize::invertible;
use vidcut_project::window_key::{
    CIRCLE_RADIUS, CURVE_HANDLE, PAN_STEP, aspect_shrink, circle_scale, linear_scale, linear_scales,
};

use super::grade::{edited, frame_of, key_frame, unlocked};
use vidcut_project::lookup::grade::{GradeOf, no_node, stored};
use vidcut_project::lookup::locate;

const MOVES_KEPT: usize = 10_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindowChange {
    pub on: Option<bool>,
    pub name: Option<String>,
    pub invert: Option<bool>,
    pub mask: Option<bool>,
    pub size: Option<f64>,
    pub aspect: Option<f64>,
    pub pan: Option<f64>,
    pub tilt: Option<f64>,
    pub rotate: Option<f64>,
    pub opacity: Option<f64>,
    pub soft: Option<Vec<f64>>,
    pub inside: Option<f64>,
    pub outside: Option<f64>,
    pub points: Option<Vec<[f64; 2]>>,
    pub inner: Option<Vec<[f64; 2]>>,
    pub outer: Option<Vec<[f64; 2]>>,
    pub auto_key: Option<bool>,
    pub follow: Option<Option<super::motion::PathFollowPatch>>,
}

fn corrector(g: &mut Grade, n: u32) -> Result<&mut GradeNode> {
    let d = unlocked(g, n)?;
    if d.tool.is_mixer() {
        return Err(Error::invalid(format!(
            "node {n} is a mixer, which has no windows"
        )));
    }
    Ok(d)
}

fn window(d: &mut GradeNode, n: u32, i: usize) -> Result<&mut GradeWindow> {
    let count = d.windows.len();
    d.windows.get_mut(i).ok_or_else(|| {
        Error::not_found(format!(
            "node {n} has {count} windows: there is no window {i}"
        ))
    })
}

pub fn add(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    n: u32,
    kind: WindowKind,
) -> Result<usize> {
    let frame = p.frame_size();
    let mut made = 0;
    edited(p, sheet_id, of, |g| {
        let d = corrector(g, n)?;
        d.windows.push(GradeWindow::new(kind, frame));
        made = d.windows.len() - 1;
        Ok(())
    })?;
    Ok(made)
}

fn in_range(name: &str, v: f64, (lo, hi): (f64, f64)) -> Result<f64> {
    match v.is_finite() && v >= lo && v <= hi {
        true => Ok(v),
        false => Err(Error::invalid(format!(
            "`{name}` is {v}: give a value from {lo} to {hi}"
        ))),
    }
}

fn changed(w: &mut GradeWindow, c: &WindowChange) -> Result<()> {
    let soft_range = (0.0, f64::MAX);
    if let Some(v) = c.size {
        w.size = in_range("size", v, (0.0, f64::MAX))?;
    }
    if let Some(v) = c.aspect {
        w.aspect = in_range("aspect", v, (0.0, 100.0))?;
    }
    if let Some(v) = c.opacity {
        w.opacity = in_range("opacity", v, (0.0, 100.0))?;
    }
    for (name, v, to) in [
        ("pan", c.pan, &mut w.pan),
        ("tilt", c.tilt, &mut w.tilt),
        ("rotate", c.rotate, &mut w.rotate),
    ] {
        if let Some(v) = v {
            *to = in_range(name, v, (f64::MIN, f64::MAX))?;
        }
    }
    w.on = c.on.unwrap_or(w.on);
    w.invert = c.invert.unwrap_or(w.invert);
    w.mask = c.mask.unwrap_or(w.mask);
    if let Some(name) = &c.name {
        w.name.clone_from(name);
    }
    let wrong = |field: &str| Error::invalid(format!("this window has no `{field}`"));
    match (&mut w.shape, &c.soft) {
        (_, None) => {}
        (WindowShape::Linear { soft, .. }, Some(given)) => {
            let given: [f64; 4] = given.as_slice().try_into().map_err(|_| {
                Error::invalid("a linear window takes four `soft` values: left, top, right, bottom")
            })?;
            for (i, v) in given.into_iter().enumerate() {
                soft[i] = in_range("soft", v, soft_range)?;
            }
        }
        (
            WindowShape::Circle { soft }
            | WindowShape::Curve { soft, .. }
            | WindowShape::Gradient { soft },
            Some(given),
        ) => {
            let [v] = given.as_slice() else {
                return Err(Error::invalid("this window takes one `soft` value"));
            };
            *soft = in_range("soft", *v, soft_range)?;
        }
        (WindowShape::Polygon { .. }, Some(_)) => return Err(wrong("soft")),
    }
    if c.points.iter().flatten().flatten().any(|v| !v.is_finite()) {
        return Err(Error::invalid("each point takes two numbers"));
    }
    let curve = matches!(w.shape, WindowShape::Curve { .. });
    for (field, given) in [("inner", c.inner.is_some()), ("outer", c.outer.is_some())] {
        if given && !curve {
            return Err(wrong(field));
        }
    }
    match &mut w.shape {
        WindowShape::Polygon {
            points,
            inside,
            outside,
        } => {
            if let Some(v) = c.inside {
                *inside = in_range("inside", v, soft_range)?;
            }
            if let Some(v) = c.outside {
                *outside = in_range("outside", v, soft_range)?;
            }
            if let Some(given) = &c.points {
                if !(POLYGON_LEAST..=POLYGON_MOST).contains(&given.len()) {
                    return Err(Error::invalid(format!(
                        "a polygon takes {POLYGON_LEAST} to {POLYGON_MOST} `points`"
                    )));
                }
                points.clone_from(given);
            }
        }
        WindowShape::Curve {
            points,
            inside,
            outside,
            inner,
            outer,
            ..
        } => {
            if let Some(v) = c.inside {
                *inside = in_range("inside", v, soft_range)?;
                *inner = None;
            }
            if let Some(v) = c.outside {
                *outside = in_range("outside", v, soft_range)?;
                *outer = None;
            }
            if let Some(given) = &c.points {
                if given.len() % 3 != 0 {
                    return Err(Error::invalid(
                        "a curve takes three `points` for each point: the in handle, the point, the out handle",
                    ));
                }
                *points = given.as_chunks::<3>().0.to_vec();
            }
            for (name, given, to) in [("inner", &c.inner, inner), ("outer", &c.outer, outer)] {
                if let Some(given) = given {
                    if given.iter().flatten().any(|v| !v.is_finite()) {
                        return Err(Error::invalid(format!(
                            "each `{name}` move takes two numbers"
                        )));
                    }
                    *to = Some(given.clone());
                }
                if to.as_ref().is_some_and(|m| m.len() != points.len()) {
                    match given {
                        Some(_) => {
                            return Err(Error::invalid(format!(
                                "`{name}` takes one move for each point of the curve"
                            )));
                        }
                        None => *to = None,
                    }
                }
            }
        }
        WindowShape::Linear { points, .. } => {
            if let Some(given) = &c.points {
                *points = given.as_slice().try_into().map_err(|_| {
                    Error::invalid("a linear window takes four `points`: bottom left, top left, top right, bottom right")
                })?;
            }
            no_inside_outside(c, &wrong)?;
        }
        _ => {
            if c.points.is_some() {
                return Err(wrong("points"));
            }
            no_inside_outside(c, &wrong)?;
        }
    }
    Ok(())
}

fn no_inside_outside(c: &WindowChange, wrong: &dyn Fn(&str) -> Error) -> Result<()> {
    for (field, given) in [
        ("inside", c.inside.is_some()),
        ("outside", c.outside.is_some()),
    ] {
        if given {
            return Err(wrong(field));
        }
    }
    Ok(())
}

pub(super) fn checked(w: &GradeWindow) -> Result<()> {
    let (soft, inside, outside, points) = match &w.shape {
        WindowShape::Linear { soft, points } => {
            (Some(soft.to_vec()), None, None, Some(points.to_vec()))
        }
        WindowShape::Circle { soft } | WindowShape::Gradient { soft } => {
            (Some(vec![*soft]), None, None, None)
        }
        WindowShape::Polygon {
            points,
            inside,
            outside,
        } => (None, Some(*inside), Some(*outside), Some(points.clone())),
        WindowShape::Curve {
            points,
            soft,
            inside,
            outside,
            ..
        } => (
            Some(vec![*soft]),
            Some(*inside),
            Some(*outside),
            Some(points.iter().flatten().copied().collect()),
        ),
    };
    let (inner, outer) = match &w.shape {
        WindowShape::Curve { inner, outer, .. } => (inner.clone(), outer.clone()),
        _ => (None, None),
    };
    let all = WindowChange {
        size: Some(w.size),
        aspect: Some(w.aspect),
        pan: Some(w.pan),
        tilt: Some(w.tilt),
        rotate: Some(w.rotate),
        opacity: Some(w.opacity),
        soft,
        inside,
        outside,
        points,
        inner,
        outer,
        ..WindowChange::default()
    };
    changed(&mut w.clone(), &all)?;
    if (w.track.is_some() || w.follow.is_some()) && matches!(w.shape, WindowShape::Gradient { .. })
    {
        return Err(Error::invalid(GRADIENT_UNTRACKED));
    }
    if let Some(f) = &w.follow
        && let Some(why) = vidcut_project::motion::follow_problem(f)
    {
        return Err(Error::invalid(why));
    }
    w.track.as_ref().map_or(Ok(()), track_checked)?;
    moves_checked(&w.moves)
}

pub(super) fn keys_checked(w: &GradeWindow, n: u32) -> Result<()> {
    if w.keys.windows(2).any(|p| p[0].frame >= p[1].frame) {
        return Err(Error::invalid(format!(
            "the keyframes of each window of node {n} must be in the order of their frames, one on a frame"
        )));
    }
    let last = vidcut_project::grade_keys::LAST_PROFILE;
    for key in &w.keys {
        if key.start > last || key.end > last {
            return Err(Error::invalid(format!(
                "start and end must be from 0 to {last}"
            )));
        }
        let v = &key.window;
        if v.shape.kind() != w.shape.kind() {
            return Err(Error::invalid(format!(
                "each keyframe of a window of node {n} has the shape of the window"
            )));
        }
        if v.track.is_some()
            || v.follow.is_some()
            || !v.moves.is_empty()
            || !v.keys.is_empty()
            || v.auto_key
        {
            return Err(Error::invalid(format!(
                "the window of a keyframe of node {n} has no track, follow, moves, keys or auto_key"
            )));
        }
        checked(v)?;
    }
    Ok(())
}

fn moves_checked(moves: &[WindowMove]) -> Result<()> {
    if moves.len() > MOVES_KEPT {
        return Err(Error::invalid(format!(
            "a window has {MOVES_KEPT} Frame mode keyframes at most, not {}",
            moves.len()
        )));
    }
    if moves.windows(2).any(|m| m[0].frame >= m[1].frame) {
        return Err(Error::invalid(
            "the Frame mode keyframes of a window go by frame, one on a frame",
        ));
    }
    let finite = |m: &WindowMove| {
        let one = [m.size, m.aspect, m.pan, m.tilt, m.rotate, m.opacity];
        let edges = [m.inside, m.outside];
        (one.iter().chain(&edges).chain(&m.soft)).all(|v| v.is_finite())
            && m.points.iter().flatten().all(|v| v.is_finite())
    };
    match moves.iter().all(finite) {
        true => Ok(()),
        false => Err(Error::invalid(
            "each number of a Frame mode keyframe must be finite",
        )),
    }
}

fn framed(p: &Project, sheet_id: &SheetId, of: &GradeOf, at: Option<i64>) -> Result<i64> {
    key_frame(p, sheet_id, of, at)?.ok_or_else(|| {
        Error::usage("Frame mode needs a frame of the grade of a clip or of the timeline")
    })
}

fn head(p: &Project, sheet_id: &SheetId, of: &GradeOf) -> Result<i64> {
    match *of {
        GradeOf::Clip(id, _) => {
            let (ti, ci) = locate(p, sheet_id, id)?;
            frame_of(
                p,
                sheet_id,
                of,
                p.tracks(sheet_id).at(ti).clips.at(ci).start,
            )
        }
        _ => Ok(0),
    }
}

fn started(w: &mut GradeWindow, head: i64) {
    if w.moves.is_empty() {
        w.moves.push(WindowMove {
            frame: head,
            ..WindowMove::default()
        });
    }
}

fn keyed_move(w: &mut GradeWindow, frame: i64) -> Result<&mut WindowMove> {
    let i = w.moves.partition_point(|m| m.frame < frame);
    if w.moves.get(i).is_none_or(|m| m.frame != frame) {
        if w.moves.len() >= MOVES_KEPT {
            return Err(Error::invalid(format!(
                "a window has {MOVES_KEPT} Frame mode keyframes at most"
            )));
        }
        let now = match w.keys.is_empty() {
            true => w.move_at(frame as f64).ok_or_else(|| {
                Error::invalid("a window with no Frame mode keyframe has no blend")
            })?,
            false => WindowMove::between(frame, w, &w.placed_at(frame as f64)),
        };
        w.moves.insert(i, WindowMove { frame, ..now });
    }
    Ok(&mut w.moves[i])
}

fn track_checked(t: &WindowTrack) -> Result<()> {
    if t.matrices.is_empty() {
        return Err(Error::invalid("a track has at least one matrix"));
    }
    if t.matrices.len() > MATRICES_KEPT {
        return Err(Error::invalid(format!(
            "a track has {MATRICES_KEPT} matrices at most, not {}",
            t.matrices.len()
        )));
    }
    if t.matrices.first().is_some_and(Option::is_none)
        || t.matrices.last().is_some_and(Option::is_none)
    {
        return Err(Error::invalid(
            "the first and the last matrix of a track are not null",
        ));
    }
    if t.matrices
        .iter()
        .flatten()
        .flatten()
        .any(|v| !v.is_finite())
    {
        return Err(Error::invalid("each matrix of a track takes nine numbers"));
    }
    match t
        .matrices
        .iter()
        .position(|m| m.is_some_and(|m| !invertible(&m)))
    {
        Some(i) => Err(Error::invalid(format!(
            "matrix {i} of the track has no inverse"
        ))),
        None => Ok(()),
    }
}

pub(super) fn window_keyed(
    w: &mut GradeWindow,
    (n, i, auto): (u32, usize, bool),
    (frame, profile): (Option<i64>, DynamicsProfile),
) -> Result<i64> {
    let frame = match frame {
        Some(f) => f,
        None if w.keys.is_empty() => return Ok(i64::MIN),
        None => {
            return Err(Error::usage(format!(
                "window {i} of node {n} has keyframes: give `at` for the keyframe"
            )));
        }
    };
    if (auto || w.auto_key) && w.keys.iter().all(|k| k.frame != frame) {
        let key = w.key_here(frame, GradeKeyKind::Dynamic, profile);
        w.put_key(key);
    }
    Ok(frame)
}

fn keyed(
    g: &mut Grade,
    (n, i): (u32, usize),
    (frame, profile): (Option<i64>, DynamicsProfile),
    change: impl FnOnce(&mut GradeWindow) -> Result<()>,
) -> Result<()> {
    let d = corrector(g, n)?;
    let auto = d.auto_key;
    let w = window(d, n, i)?;
    let frame = window_keyed(w, (n, i, auto), (frame, profile))?;
    let mut now = w.changed_at(frame).untracked();
    change(&mut now)?;
    w.change_at(frame, |_| now);
    Ok(())
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    (n, i): (u32, usize),
    c: &WindowChange,
    at: Option<i64>,
) -> Result<()> {
    if *c == WindowChange::default() {
        return Err(Error::usage("give a value to change"));
    }
    let frame = key_frame(p, sheet_id, of, at)?;
    let profile = p.settings.dynamics_profile;
    let follow = match &c.follow {
        Some(Some(patch)) => {
            let default_clip = match of {
                GradeOf::Clip(id, _) => Some(*id),
                _ => None,
            };
            let current = stored(p, sheet_id, of)?;
            let old = current.node(n).and_then(|d| d.windows.get(i));
            if old.is_some_and(|w| matches!(w.shape, WindowShape::Gradient { .. })) {
                return Err(Error::invalid(GRADIENT_UNTRACKED));
            }
            Some(Some(super::motion::apply_follow(
                p,
                sheet_id,
                old.and_then(|w| w.follow.as_ref()),
                patch,
                default_clip,
                true,
                None,
            )?))
        }
        Some(None) => Some(None),
        None => None,
    };
    let values = WindowChange {
        auto_key: None,
        follow: None,
        ..c.clone()
    };
    edited(p, sheet_id, of, |g| {
        if let Some(auto) = c.auto_key {
            window(corrector(g, n)?, n, i)?.auto_key = auto;
        }
        if let Some(follow) = &follow {
            let w = window(corrector(g, n)?, n, i)?;
            if follow.is_some() && matches!(w.shape, WindowShape::Gradient { .. }) {
                return Err(Error::invalid(GRADIENT_UNTRACKED));
            }
            w.follow = follow.clone();
        }
        match values == WindowChange::default() {
            true => Ok(()),
            false => keyed(g, (n, i), (frame, profile), |w| changed(w, &values)),
        }
    })
}

pub fn set_frame(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    (n, i): (u32, usize),
    c: &WindowChange,
    at: Option<i64>,
) -> Result<()> {
    let moved = WindowChange {
        size: c.size,
        aspect: c.aspect,
        pan: c.pan,
        tilt: c.tilt,
        rotate: c.rotate,
        opacity: c.opacity,
        soft: c.soft.clone(),
        inside: c.inside,
        outside: c.outside,
        points: c.points.clone(),
        ..WindowChange::default()
    };
    if moved == WindowChange::default() || *c != moved {
        return Err(Error::usage(
            "Frame mode takes the numbers of a window only: `size`, `aspect`, `pan`, `tilt`, `rotate`, `opacity`, `soft`, `inside`, `outside` and `points`",
        ));
    }
    let frame = framed(p, sheet_id, of, at)?;
    let head = head(p, sheet_id, of)?;
    let profile = p.settings.dynamics_profile;
    edited(p, sheet_id, of, |g| {
        let shape = window(corrector(g, n)?, n, i)?
            .placed_at(frame as f64)
            .shape;
        let count = corners(&shape).len();
        let (inner, outer) = match &shape {
            WindowShape::Curve { inner, outer, .. } => (inner.is_some(), outer.is_some()),
            _ => (false, false),
        };
        let clip = WindowChange {
            points: moved.points.clone().filter(|q| q.len() != count),
            inside: moved.inside.filter(|_| inner),
            outside: moved.outside.filter(|_| outer),
            ..WindowChange::default()
        };
        if clip != WindowChange::default() {
            keyed(g, (n, i), (Some(frame), profile), |w| changed(w, &clip))?;
        }
        let rest = WindowChange {
            points: moved.points.clone().filter(|_| clip.points.is_none()),
            inside: moved.inside.filter(|_| clip.inside.is_none()),
            outside: moved.outside.filter(|_| clip.outside.is_none()),
            ..moved.clone()
        };
        if rest == WindowChange::default() {
            return Ok(());
        }
        let w = window(corrector(g, n)?, n, i)?;
        let now = w.placed_at(frame as f64);
        let mut next = now.clone();
        changed(&mut next, &rest)?;
        started(w, head);
        let m = keyed_move(w, frame)?;
        *m = m.added(&WindowMove::between(frame, &now, &next));
        Ok(())
    })
}

pub fn move_add(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    (n, i): (u32, usize),
    at: Option<i64>,
) -> Result<()> {
    let frame = framed(p, sheet_id, of, at)?;
    let head = head(p, sheet_id, of)?;
    edited(p, sheet_id, of, |g| {
        let w = window(corrector(g, n)?, n, i)?;
        if w.moves.iter().any(|m| m.frame == frame) {
            return Err(Error::invalid(format!(
                "window {i} of node {n} has a Frame mode keyframe on frame {frame}"
            )));
        }
        started(w, head);
        keyed_move(w, frame)?;
        Ok(())
    })
}

pub fn move_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    (n, i): (u32, usize),
    at: Option<i64>,
) -> Result<()> {
    let frame = framed(p, sheet_id, of, at)?;
    edited(p, sheet_id, of, |g| {
        let w = window(corrector(g, n)?, n, i)?;
        let k = (w.moves.iter().position(|m| m.frame == frame)).ok_or_else(|| {
            Error::invalid(format!(
                "window {i} of node {n} has no Frame mode keyframe on frame {frame}"
            ))
        })?;
        w.moves.remove(k);
        Ok(())
    })
}

pub fn copy(
    p: &Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    (n, i): (u32, usize),
    at: Option<i64>,
) -> Result<GradeWindow> {
    let frame = key_frame(p, sheet_id, of, at)?;
    let g = stored(p, sheet_id, of)?;
    let d = g.node(n).ok_or_else(|| no_node(n))?;
    if d.tool.is_mixer() {
        return Err(Error::invalid(format!(
            "node {n} is a mixer, which has no windows"
        )));
    }
    let count = d.windows.len();
    let shown = frame.map_or_else(|| d.windows.clone(), |f| d.windows_changed_at(f));
    shown.get(i).map(GradeWindow::untracked).ok_or_else(|| {
        Error::not_found(format!(
            "node {n} has {count} windows: there is no window {i}"
        ))
    })
}

pub fn paste(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    n: u32,
    (to, append): (Option<usize>, bool),
    copied: &GradeWindow,
    at: Option<i64>,
) -> Result<usize> {
    checked(copied)?;
    let frame = key_frame(p, sheet_id, of, at)?;
    let profile = p.settings.dynamics_profile;
    let mut made = 0;
    edited(p, sheet_id, of, |g| {
        let d = corrector(g, n)?;
        let onto = match (append, to) {
            (true, _) => None,
            (false, Some(i)) => Some(i),
            (false, None) => {
                return Err(Error::usage(
                    "give `window`, the window that takes the copy, or `append`",
                ));
            }
        };
        if let Some(i) = onto
            && window(d, n, i)?.shape.kind() == copied.shape.kind()
        {
            made = i;
            return keyed(g, (n, i), (frame, profile), |w| {
                *w = GradeWindow {
                    on: w.on,
                    name: std::mem::take(&mut w.name),
                    track: w.track.take(),
                    follow: w.follow.take(),
                    moves: std::mem::take(&mut w.moves),
                    ..copied.clone()
                };
                Ok(())
            });
        }
        d.windows.push(GradeWindow {
            on: true,
            name: String::new(),
            ..copied.untracked()
        });
        made = d.windows.len() - 1;
        Ok(())
    })?;
    Ok(made)
}

const GRADIENT_UNTRACKED: &str = "a gradient window takes no track";

pub fn track(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    (n, i): (u32, usize),
    t: Option<&WindowTrack>,
) -> Result<()> {
    if let Some(t) = t {
        track_checked(t)?;
    }
    let head = head(p, sheet_id, of)?;
    edited(p, sheet_id, of, |g| {
        let d = corrector(g, n)?;
        let w = window(d, n, i)?;
        match t {
            Some(_) if matches!(w.shape, WindowShape::Gradient { .. }) => {
                return Err(Error::invalid(GRADIENT_UNTRACKED));
            }
            Some(t) => {
                w.track = Some(t.clone());
                started(w, head);
                let last = t.first.saturating_add(t.matrices.len() as i64 - 1);
                for f in [t.first, last] {
                    keyed_move(w, f)?;
                }
            }
            None => {
                if w.track.is_none() && w.moves.is_empty() {
                    return Err(Error::invalid(format!(
                        "window {i} of node {n} has no track"
                    )));
                }
                w.track = None;
                if let Some(first) = w.moves.first().map(|m| m.frame) {
                    d.fold_moves(i, first as f64);
                }
            }
        }
        Ok(())
    })
}

pub fn track_run(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    (n, i): (u32, usize),
    (start, put): (i64, &[(i64, [f64; 9])]),
) -> Result<[i64; 2]> {
    let head = head(p, sheet_id, of)?;
    let frames = put.iter().map(|v| v.0);
    let reached = [
        frames.clone().min().unwrap_or(start),
        frames.max().unwrap_or(start),
    ];
    edited(p, sheet_id, of, |g| {
        let d = corrector(g, n)?;
        let w = window(d, n, i)?;
        if matches!(w.shape, WindowShape::Gradient { .. }) {
            return Err(Error::invalid(GRADIENT_UNTRACKED));
        }
        let old = w.track.as_ref();
        let old_ends = old.map(|t| [t.first, t.first + t.matrices.len() as i64 - 1]);
        let [lo, hi] = old_ends.map_or(reached, |[a, b]| [a.min(reached[0]), b.max(reached[1])]);
        let span = usize::try_from(hi - lo + 1).unwrap_or(usize::MAX);
        if span > MATRICES_KEPT {
            return Err(Error::invalid(format!(
                "a track has {MATRICES_KEPT} matrices at most, not {span}"
            )));
        }
        let mut all = vec![None; span];
        if let Some(t) = old {
            let at = (t.first - lo) as usize;
            all[at..at + t.matrices.len()].copy_from_slice(&t.matrices);
        }
        for (f, m) in put {
            all[(f - lo) as usize] = Some(*m);
        }
        let made = WindowTrack {
            first: lo,
            matrices: Arc::new(all),
        };
        track_checked(&made)?;
        w.track = Some(made);
        started(w, head);
        for f in [start, reached[0], reached[1]] {
            keyed_move(w, f)?;
        }
        Ok(())
    })?;
    Ok(reached)
}

pub fn track_cut(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    (n, i): (u32, usize),
    [from, to]: [i64; 2],
) -> Result<()> {
    if from > to {
        return Err(Error::invalid(format!("`from` {from} is after `to` {to}")));
    }
    edited(p, sheet_id, of, |g| {
        let d = corrector(g, n)?;
        let w = window(d, n, i)?;
        let Some(t) = w.track.as_ref() else {
            return Err(Error::invalid(format!(
                "window {i} of node {n} has no track"
            )));
        };
        let (first, mut all) = (t.first, t.matrices.to_vec());
        let at = |frame: i64| frame.saturating_sub(first).clamp(0, all.len() as i64) as usize;
        let cut = at(from)..at(to.saturating_add(1));
        if all[cut.clone()].iter().all(Option::is_none) {
            return Err(Error::invalid(format!(
                "the track of window {i} of node {n} has no matrix from frame {from} to frame {to}"
            )));
        }
        all[cut].fill(None);
        w.track = all.iter().position(Option::is_some).map(|start| {
            let end = all.iter().rposition(Option::is_some).unwrap_or(start) + 1;
            WindowTrack {
                first: first.saturating_add(start as i64),
                matrices: Arc::new(all[start..end].to_vec()),
            }
        });
        Ok(())
    })
}

pub fn remove(p: &mut Project, sheet_id: &SheetId, of: &GradeOf, n: u32, i: usize) -> Result<()> {
    edited(p, sheet_id, of, |g| {
        let d = corrector(g, n)?;
        window(d, n, i)?;
        if i < WindowKind::ALL.len() {
            return Err(Error::invalid(format!(
                "window {i} is one of the first windows of node {n}, which stay: turn it off with `on`"
            )));
        }
        d.windows.remove(i);
        Ok(())
    })
}

fn curve_points(w: &GradeWindow, [fw, fh]: [f64; 2]) -> Result<(Vec<CurvePoint>, [f64; 2])> {
    let k = linear_scale(w.size);
    let sharp = |p: [f64; 2]| [p, p, p];
    match &w.shape {
        WindowShape::Circle { .. } => {
            let shrink = aspect_shrink(w.aspect);
            if shrink.contains(&0.0) {
                return Err(Error::invalid(
                    "a circle at aspect 0 or 100 is a band, which has no outline",
                ));
            }
            let r = CIRCLE_RADIUS * fw * circle_scale(w.size) / k;
            let [a, b] = [r / shrink[0] / fw, r / shrink[1] / fh];
            let [ka, kb] = [CURVE_HANDLE * a, CURVE_HANDLE * b];
            let points = vec![
                [[-ka, b], [0.0, b], [ka, b]],
                [[a, kb], [a, 0.0], [a, -kb]],
                [[ka, -b], [0.0, -b], [-ka, -b]],
                [[-a, -kb], [-a, 0.0], [-a, kb]],
            ];
            Ok((points, [0.0, 0.0]))
        }
        WindowShape::Linear { points, .. } => {
            let n = points.len() as f64;
            let [mx, my] =
                (points.iter()).fold([0.0, 0.0], |[x, y], [px, py]| [x + px / n, y + py / n]);
            let [sx, sy] = linear_scales(w.size, w.aspect);
            let corners = points
                .iter()
                .map(|[px, py]| sharp([(px - mx) * sx / k, (py - my) * sy / k]));
            Ok((corners.collect(), [mx * fw, my * fh]))
        }
        WindowShape::Polygon { points, .. } => {
            Ok((points.iter().map(|p| sharp(*p)).collect(), [0.0, 0.0]))
        }
        WindowShape::Curve { .. } | WindowShape::Gradient { .. } => Err(Error::invalid(
            "only a circle, a linear window or a polygon turns into a curve",
        )),
    }
}

pub fn convert(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    n: u32,
    i: usize,
) -> Result<usize> {
    let frame = p.frame_size();
    let mut made = 0;
    edited(p, sheet_id, of, |g| {
        let d = corrector(g, n)?;
        window(d, n, i)?;
        let curve = |w: &GradeWindow| -> Result<GradeWindow> {
            let (points, [dx, dy]) = curve_points(w, frame)?;
            Ok(GradeWindow {
                shape: WindowShape::Curve {
                    points,
                    soft: 0.0,
                    inside: 0.0,
                    outside: 0.0,
                    inner: None,
                    outer: None,
                },
                on: true,
                name: String::new(),
                aspect: GradeWindow::new(WindowKind::Curve, frame).aspect,
                pan: w.pan + dx / PAN_STEP,
                tilt: w.tilt + dy / PAN_STEP,
                ..w.clone()
            })
        };
        let from = d.windows[i].clone();
        let keys = (from.keys.iter())
            .map(|k| {
                Ok(WindowKey {
                    window: curve(&k.window)?,
                    ..k.clone()
                })
            })
            .collect::<Result<_>>()?;
        let made_curve = GradeWindow {
            keys,
            ..curve(&from)?
        };
        match i < WindowKind::ALL.len() {
            true => {
                let w = &mut d.windows[i];
                w.on = false;
                for k in &mut w.keys {
                    k.window.on = false;
                }
            }
            false => {
                d.windows.remove(i);
            }
        }
        d.windows.push(made_curve);
        made = d.windows.len() - 1;
        Ok(())
    })?;
    Ok(made)
}
