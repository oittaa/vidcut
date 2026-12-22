use crate::model::{GradeWindow, WindowMove, WindowShape, WindowTrack};
use crate::motion::{MATRICES_KEPT, POLYGON_LEAST, POLYGON_MOST};
use crate::stabilize::invertible;
use vidcut_base::error::{Error, Result};

pub const MOVES_KEPT: usize = 10_000;
pub const GRADIENT_UNTRACKED: &str = "a gradient window takes no track";

#[derive(Debug, Clone, Copy, Default)]
pub struct WindowValues<'a> {
    pub on: Option<bool>,
    pub name: Option<&'a str>,
    pub invert: Option<bool>,
    pub mask: Option<bool>,
    pub size: Option<f64>,
    pub aspect: Option<f64>,
    pub pan: Option<f64>,
    pub tilt: Option<f64>,
    pub rotate: Option<f64>,
    pub opacity: Option<f64>,
    pub soft: Option<&'a [f64]>,
    pub inside: Option<f64>,
    pub outside: Option<f64>,
    pub points: Option<&'a [[f64; 2]]>,
    pub inner: Option<&'a [[f64; 2]]>,
    pub outer: Option<&'a [[f64; 2]]>,
}

fn in_range(name: &str, v: f64, (lo, hi): (f64, f64)) -> Result<f64> {
    match v.is_finite() && v >= lo && v <= hi {
        true => Ok(v),
        false => Err(Error::invalid(format!(
            "`{name}` is {v}: give a value from {lo} to {hi}"
        ))),
    }
}

pub fn apply(w: &mut GradeWindow, c: &WindowValues<'_>) -> Result<()> {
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
    if let Some(name) = c.name {
        w.name.clear();
        w.name.push_str(name);
    }
    let wrong = |field: &str| Error::invalid(format!("this window has no `{field}`"));
    match (&mut w.shape, c.soft) {
        (_, None) => {}
        (WindowShape::Linear { soft, .. }, Some(given)) => {
            let given: [f64; 4] = given.try_into().map_err(|_| {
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
            let [v] = given else {
                return Err(Error::invalid("this window takes one `soft` value"));
            };
            *soft = in_range("soft", *v, soft_range)?;
        }
        (WindowShape::Polygon { .. }, Some(_)) => return Err(wrong("soft")),
    }
    if c.points
        .iter()
        .copied()
        .flatten()
        .flatten()
        .any(|v| !v.is_finite())
    {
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
            if let Some(given) = c.points {
                if !(POLYGON_LEAST..=POLYGON_MOST).contains(&given.len()) {
                    return Err(Error::invalid(format!(
                        "a polygon takes {POLYGON_LEAST} to {POLYGON_MOST} `points`"
                    )));
                }
                *points = given.to_vec();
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
            if let Some(given) = c.points {
                if given.len() % 3 != 0 {
                    return Err(Error::invalid(
                        "a curve takes three `points` for each point: the in handle, the point, the out handle",
                    ));
                }
                *points = given.as_chunks::<3>().0.to_vec();
            }
            for (name, given, to) in [("inner", c.inner, inner), ("outer", c.outer, outer)] {
                if let Some(given) = given {
                    if given.iter().flatten().any(|v| !v.is_finite()) {
                        return Err(Error::invalid(format!(
                            "each `{name}` move takes two numbers"
                        )));
                    }
                    *to = Some(given.to_vec());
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
            if let Some(given) = c.points {
                *points = given.try_into().map_err(|_| {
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

fn no_inside_outside(c: &WindowValues<'_>, wrong: &dyn Fn(&str) -> Error) -> Result<()> {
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

pub fn checked(w: &GradeWindow) -> Result<()> {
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
        WindowShape::Curve { inner, outer, .. } => (inner.as_deref(), outer.as_deref()),
        _ => (None, None),
    };
    let all = WindowValues {
        size: Some(w.size),
        aspect: Some(w.aspect),
        pan: Some(w.pan),
        tilt: Some(w.tilt),
        rotate: Some(w.rotate),
        opacity: Some(w.opacity),
        soft: soft.as_deref(),
        inside,
        outside,
        points: points.as_deref(),
        inner,
        outer,
        ..WindowValues::default()
    };
    apply(&mut w.clone(), &all)?;
    if (w.track.is_some() || w.follow.is_some()) && matches!(w.shape, WindowShape::Gradient { .. })
    {
        return Err(Error::invalid(GRADIENT_UNTRACKED));
    }
    if let Some(f) = &w.follow
        && let Some(why) = crate::motion::follow_problem(f)
    {
        return Err(Error::invalid(why));
    }
    w.track.as_ref().map_or(Ok(()), track_checked)?;
    moves_checked(&w.moves)
}

pub(crate) fn keys_checked(w: &GradeWindow, n: u32) -> Result<()> {
    if w.keys.windows(2).any(|p| p[0].frame >= p[1].frame) {
        return Err(Error::invalid(format!(
            "the keyframes of each window of node {n} must be in the order of their frames, one on a frame"
        )));
    }
    let last = crate::grade_keys::LAST_PROFILE;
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

pub fn track_checked(t: &WindowTrack) -> Result<()> {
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

pub fn trackable(grade: &crate::model::Grade, n: u32, i: usize) -> bool {
    let d = grade.node(n);
    let w = d.and_then(|d| d.windows.get(i));
    !d.is_some_and(|d| d.locked)
        && w.is_some_and(|w| w.on && !matches!(w.shape, WindowShape::Gradient { .. }))
}
