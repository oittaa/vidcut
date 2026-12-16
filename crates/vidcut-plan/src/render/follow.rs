use std::collections::HashSet;
use std::sync::Arc;
use vidcut_project::model::SheetId;

use vidcut_project::model::{
    Clip, ClipAt, ClipId, ClipScaling, Grade, GradeWindow, PathFollow, Picture, Project, Timed,
    WindowTrack,
};
use vidcut_project::motion::{FollowPose, FollowedPath};
use vidcut_project::nesting::Run;
use vidcut_project::pace::FileClock;
use vidcut_project::text_modifiers::tag_clip_context;

use super::expand::{Laid, Within};
use super::video::Placed;

#[derive(Clone, Copy)]
pub(super) struct Mates<'a> {
    pub(super) p: &'a Project,
    pub(super) within: Option<(&'a Within, Laid)>,
}

impl<'a> Mates<'a> {
    fn open(p: &'a Project) -> Self {
        Self { p, within: None }
    }

    fn clip(self, sheet_id: &SheetId, id: ClipId) -> Option<Timed<&'a Clip>> {
        let Some((within, own)) = self.within else {
            return self.p.clip(sheet_id, id);
        };
        let tracks = self.p.tracks(sheet_id);
        let laid = |at: &ClipAt| within[at.track].laid;
        let same = tracks.places_of(id).filter(|at| laid(at).host == own.host);
        let at = same.min_by_key(|at| (laid(at).part != own.part, at.track, at.clip))?;
        tracks.at(at.track).clips.get(at.clip)
    }
}

fn resolve_follow(
    sheet_id: &SheetId,
    m: Mates,
    follow: &PathFollow,
    span: (i64, i64),
    default_ref: i64,
    hold: bool,
) -> Option<FollowedPath> {
    let mut visited = HashSet::new();
    resolve_follow_inner(sheet_id, m, follow, span, default_ref, hold, &mut visited)
}

fn resolve_follow_inner(
    sheet_id: &SheetId,
    m: Mates,
    follow: &PathFollow,
    span: (i64, i64),
    default_ref: i64,
    hold: bool,
    visited: &mut HashSet<ClipId>,
) -> Option<FollowedPath> {
    if !follow.active() || span.1 <= span.0 || !visited.insert(follow.clip) {
        return None;
    }
    let out = (|| {
        let p = m.p;
        let s = m.clip(sheet_id, follow.clip)?;
        let pattern = (s
            .clip
            .picture
            .as_ref()?
            .composition
            .as_ref()?
            .node(&follow.node)?)
        .tool
        .tracker()?
        .patterns
        .get((follow.pattern as usize).checked_sub(1)?)?;
        let path_holds = pattern.path.as_ref().is_none_or(|m| m.tracked);
        let effective_hold = hold || path_holds;
        let clock = FileClock::of(p, &s);
        let (pw, ph) = (p.width().max(1), p.height().max(1));
        let (fw, fh) = (f64::from(pw), f64::from(ph));
        let (fitted, pixels, mapped) = clip_geometry(p, &s);
        let src_aspect = if pixels.1 > 0.0 {
            pixels.0 / pixels.1
        } else {
            1.0
        };
        let s_follow = s
            .picture
            .as_ref()
            .and_then(|x| x.follow.as_ref())
            .filter(|f| f.active())
            .and_then(|f| {
                resolve_follow_inner(sheet_id, m, f, (s.start, s.end()), s.start, true, visited)
            });
        let bare = bare_picture(&s);
        let pose_at = |t: i64, force_hold: bool| -> Option<FollowPose> {
            if !force_hold && (t < s.start || t >= s.end()) {
                return None;
            }
            let ts = t.clamp(s.start, (s.end() - 1).max(s.start));
            let file_frame = clock.frame(s.content_at(ts)) as f64;
            let area = match (&pattern.path, force_hold) {
                (Some(m), true) => m.held_at(file_frame)?,
                (Some(m), false) => m.base_at(file_frame)?,
                (None, _) => pattern.own(),
            };
            let shift = pattern.shift();
            let uv = [area.center[0] + shift[0], area.center[1] - shift[1]];
            let run = Run {
                at: ts - s.start,
                of: s.duration,
                held: false,
            };
            let mut s_placed = Placed::at(s, bare.clone(), run, ts);
            s_placed.mapped = mapped;
            s_placed.clock = clock.clone();
            s_placed.follow = s_follow.clone();
            let s_level = crate::place::Placing::new(&[s_placed], (fw, fh), fitted, pixels).level;
            let c_px = vidcut_project::place::ahead(&s_level.back, uv);
            if !c_px[0].is_finite() || !c_px[1].is_finite() {
                return None;
            }
            let (sin, cos) = area.rotation.to_radians().sin_cos();
            let sx = if area.size[0] > 1e-6 {
                area.size[0]
            } else {
                0.05
            };
            let sy = if area.size[1] > 1e-6 {
                area.size[1]
            } else {
                0.05
            };
            let uv_x = [uv[0] + 0.5 * sx * cos, uv[1] - 0.5 * sx * sin * src_aspect];
            let uv_y = [uv[0] + 0.5 * sy * sin / src_aspect, uv[1] + 0.5 * sy * cos];
            let px_x = vidcut_project::place::ahead(&s_level.back, uv_x);
            let px_y = vidcut_project::place::ahead(&s_level.back, uv_y);
            let vx = [px_x[0] - c_px[0], px_x[1] - c_px[1]];
            let vy = [px_y[0] - c_px[0], px_y[1] - c_px[1]];
            let wx = if area.size[0] > 1e-6 && vx[0].is_finite() && vx[1].is_finite() {
                2.0 * vx[0].hypot(vx[1]) / fw
            } else {
                0.0
            };
            let hy = if area.size[1] > 1e-6 && vy[0].is_finite() && vy[1].is_finite() {
                2.0 * vy[0].hypot(vy[1]) / fh
            } else {
                0.0
            };
            let rotation = if vx[0].is_finite() && vx[1].is_finite() && vx[0].hypot(vx[1]) > 1e-9 {
                (-vx[1]).atan2(vx[0]).to_degrees()
            } else {
                area.rotation
            };
            Some(FollowPose {
                center: [c_px[0] / fw, c_px[1] / fh],
                size: [wx, hy],
                rotation,
            })
        };
        let ref_frame = follow.reference.unwrap_or(default_ref);
        let reference = pose_at(ref_frame, true)?;
        let cap = vidcut_project::motion::MATRICES_KEPT as i64;
        let end = span.0 + (span.1 - span.0).min(cap);
        let poses: Vec<Option<FollowPose>> =
            (span.0..end).map(|t| pose_at(t, effective_hold)).collect();
        if poses.iter().all(Option::is_none) {
            return None;
        }
        Some(FollowedPath {
            first: span.0,
            reference,
            poses: Arc::new(poses),
            hold: effective_hold,
            position: follow.position,
            scale: follow.scale,
            rotation: follow.rotation,
            relative: follow.relative,
            offset: follow.offset,
        })
    })();
    visited.remove(&follow.clip);
    out
}

fn clip_geometry(p: &Project, c: &Clip) -> ([f64; 4], (f64, f64), Option<[f64; 2]>) {
    let (pw, ph) = (p.width().max(1), p.height().max(1));
    let (fw, fh) = (f64::from(pw), f64::from(ph));
    match p
        .clip_media(c)
        .and_then(|m| m.info.video.as_ref())
        .filter(|v| v.width > 0 && v.height > 0)
    {
        Some(v) => {
            let size = (v.width, v.height);
            let sar = (v.sar[0], v.sar[1]);
            let fitted = vidcut_project::place::fitted(size, sar, v.rotation, (pw, ph));
            let pixels = match v.rotation % 180 == 90 {
                true => (f64::from(v.height), f64::from(v.width)),
                false => (f64::from(v.width), f64::from(v.height)),
            };
            let own = c
                .picture
                .as_ref()
                .map_or(ClipScaling::Project, |x| x.scaling);
            let mapped = vidcut_project::place::map_of(v, own.or(p.scaling()), (pw, ph));
            (fitted, pixels, mapped)
        }
        None => ([0.0, 0.0, fw, fh], (fw, fh), None),
    }
}

fn bare_picture(c: &Clip) -> Picture {
    c.picture
        .as_deref()
        .cloned()
        .map(|mut pic| {
            pic.effects.clear();
            pic.composition = None;
            pic.grade = None;
            pic.pre_clip_grade = None;
            pic
        })
        .unwrap_or_default()
}

fn clip_window_back(
    p: &Project,
    c: Timed<&Clip>,
    follow: Option<&FollowedPath>,
    at: i64,
    (fw, fh): (f64, f64),
) -> [f64; 8] {
    let (fitted, pixels, mapped) = clip_geometry(p, &c);
    let ts = at.clamp(c.start, (c.end() - 1).max(c.start));
    let run = Run {
        at: ts - c.start,
        of: c.duration,
        held: false,
    };
    let mut placed = Placed::at(c, bare_picture(&c), run, ts);
    placed.mapped = mapped;
    placed.clock = FileClock::of(p, &c);
    placed.follow = follow.cloned();
    let mapped_fit = placed.mapped_rect(fitted, (fw, fh));
    let level = crate::place::Placing::new(&[placed], (fw, fh), fitted, pixels).level;
    vidcut_project::place::window_back(&level.back, mapped_fit, (fw, fh))
}

fn jacobian_2x2(wb: &[f64; 8], at: [f64; 2], (fw, fh): (f64, f64)) -> Option<[f64; 4]> {
    let to_win = |px: [f64; 2]| {
        let uv = vidcut_project::place::apply(wb, px);
        [uv[0] * fw, uv[1] * fh]
    };
    let step = 0.05 * fw.min(fh).max(1.0);
    let o = to_win(at);
    let x = to_win([at[0] + step, at[1]]);
    let y = to_win([at[0], at[1] + step]);
    let j = [
        (x[0] - o[0]) / step,
        (y[0] - o[0]) / step,
        (x[1] - o[1]) / step,
        (y[1] - o[1]) / step,
    ];
    j.iter().all(|v| v.is_finite()).then_some(j)
}

fn mat2_mul([a0, b0, c0, d0]: [f64; 4], [a1, b1, c1, d1]: [f64; 4]) -> [f64; 4] {
    [
        a0 * a1 + b0 * c1,
        a0 * b1 + b0 * d1,
        c0 * a1 + d0 * c1,
        c0 * b1 + d0 * d1,
    ]
}

fn mat2_inv([a, b, c, d]: [f64; 4]) -> Option<[f64; 4]> {
    let det = a * d - b * c;
    (det.is_finite() && det.abs() > 1e-12).then_some([d / det, -b / det, -c / det, a / det])
}

struct WindowRef {
    wb: [f64; 8],
    jr_inv: Option<[f64; 4]>,
}

fn window_ref(
    sheet_id: &SheetId,
    m: Mates,
    fp: &FollowedPath,
    (c, c_follow): (Timed<&Clip>, Option<&FollowedPath>),
    ref_t: i64,
    (fw, fh): (f64, f64),
) -> WindowRef {
    let ref_follow = match c_follow {
        Some(cf) if ref_t >= cf.first && ref_t < cf.first + cf.poses.len() as i64 => None,
        _ => follow_at(
            sheet_id,
            m,
            c,
            c.picture.as_ref().and_then(|pic| pic.follow.as_ref()),
            ref_t,
        ),
    };
    let wb = clip_window_back(m.p, c, ref_follow.as_ref().or(c_follow), ref_t, (fw, fh));
    let ref_px = [fp.reference.center[0] * fw, fp.reference.center[1] * fh];
    let jr_inv = jacobian_2x2(&wb, ref_px, (fw, fh)).and_then(mat2_inv);
    WindowRef { wb, jr_inv }
}

fn follow_matrix_in_window(
    p: &Project,
    fp: &FollowedPath,
    target: Option<(Timed<&Clip>, Option<&FollowedPath>, &WindowRef)>,
    pinned_from: [f64; 2],
    (at, ref_t): (i64, i64),
    (fw, fh): (f64, f64),
) -> Option<[f64; 9]> {
    let m = fp.forward_from(at, (fw, fh), pinned_from)?;
    let Some((c, c_follow, wref)) = target else {
        return Some(vidcut_project::window_key::on_middle(&m, [fw, fh]));
    };
    let (from_px, to_px, s, deg) = fp.params(at, (fw, fh), pinned_from)?;
    let wb_t = match at == ref_t {
        true => wref.wb,
        false => clip_window_back(p, c, c_follow, at, (fw, fh)),
    };
    let to_win = |wb: &[f64; 8], px: [f64; 2]| {
        let uv = vidcut_project::place::apply(wb, px);
        [uv[0] * fw, uv[1] * fh]
    };
    let from_w = match fp.relative {
        true => to_win(&wref.wb, from_px),
        false => pinned_from,
    };
    let to_w = to_win(&wb_t, to_px);
    if !from_w[0].is_finite()
        || !from_w[1].is_finite()
        || !to_w[0].is_finite()
        || !to_w[1].is_finite()
    {
        return Some(vidcut_project::window_key::on_middle(&m, [fw, fh]));
    }
    let (sin, cos) = deg.to_radians().sin_cos();
    let lin = [s * cos, s * sin, -s * sin, s * cos];
    let [a, b, c0, d] = match (jacobian_2x2(&wb_t, to_px, (fw, fh)), wref.jr_inv) {
        (Some(jt), Some(jr_inv)) => mat2_mul(mat2_mul(jt, lin), jr_inv),
        _ => lin,
    };
    let e = to_w[0] - a * from_w[0] - b * from_w[1];
    let f = to_w[1] - c0 * from_w[0] - d * from_w[1];
    let mat = [a, b, e, c0, d, f, 0.0, 0.0, 1.0];
    Some(vidcut_project::window_key::on_middle(&mat, [fw, fh]))
}

pub fn follow_for(
    p: &Project,
    sheet_id: &SheetId,
    c: Timed<&Clip>,
    follow: Option<&PathFollow>,
    at: i64,
) -> Option<FollowedPath> {
    follow_at(sheet_id, Mates::open(p), c, follow, at)
}

fn follow_at(
    sheet_id: &SheetId,
    m: Mates,
    c: Timed<&Clip>,
    follow: Option<&PathFollow>,
    at: i64,
) -> Option<FollowedPath> {
    let follow = follow.filter(|f| f.active())?;
    let mut visited = HashSet::from([c.id]);
    resolve_follow_inner(
        sheet_id,
        m,
        follow,
        (at, at + 1),
        c.start,
        true,
        &mut visited,
    )
}

pub fn window_follow_matrix(
    p: &Project,
    sheet_id: &SheetId,
    clip: Option<Timed<&Clip>>,
    w: &GradeWindow,
    at: i64,
) -> Option<[f64; 9]> {
    let follow = w.follow.as_ref().filter(|f| f.active())?;
    let default_ref = clip
        .map(|c| c.start)
        .or_else(|| p.clip(sheet_id, follow.clip).map(|c| c.start))
        .unwrap_or(at);
    let ref_t = follow.reference.unwrap_or(default_ref);
    let m = Mates::open(p);
    let fp = resolve_follow(sheet_id, m, follow, (at, at + 1), default_ref, true)?;
    let frame = (f64::from(p.width().max(1)), f64::from(p.height().max(1)));
    let pinned_from = vidcut_project::window_key::shaped(w, [frame.0, frame.1]).middle;
    let c_follow = clip.and_then(|c| {
        follow_for(
            p,
            sheet_id,
            c,
            c.picture.as_ref().and_then(|pic| pic.follow.as_ref()),
            at,
        )
    });
    let wref = clip.map(|c| window_ref(sheet_id, m, &fp, (c, c_follow.as_ref()), ref_t, frame));
    let target = clip
        .zip(wref.as_ref())
        .map(|(c, r)| (c, c_follow.as_ref(), r));
    follow_matrix_in_window(p, &fp, target, pinned_from, (at, ref_t), frame)
}

pub fn resolve_grade_follows(
    p: &Project,
    sheet_id: &SheetId,
    grade: &mut Grade,
    span: (i64, i64),
    key_first: i64,
    target: Option<(Timed<&Clip>, Option<&FollowedPath>)>,
) {
    grade_follows(sheet_id, Mates::open(p), grade, span, key_first, target);
}

fn grade_follows(
    sheet_id: &SheetId,
    m: Mates,
    grade: &mut Grade,
    span: (i64, i64),
    key_first: i64,
    target: Option<(Timed<&Clip>, Option<&FollowedPath>)>,
) {
    if span.1 <= span.0 {
        return;
    }
    let p = m.p;
    let frame = (f64::from(p.width().max(1)), f64::from(p.height().max(1)));
    let cap = vidcut_project::motion::MATRICES_KEPT as i64;
    let end = span.0 + (span.1 - span.0).min(cap);
    let default_ref = target.map(|(c, _)| c.start);
    grade.visit_nodes_mut(&mut |d| {
        for w in &mut d.windows {
            let Some(follow) = w.follow.as_ref().filter(|f| f.active()) else {
                continue;
            };
            let ref_default = default_ref
                .or_else(|| m.clip(sheet_id, follow.clip).map(|c| c.start))
                .unwrap_or(span.0);
            let ref_t = follow.reference.unwrap_or(ref_default);
            let Some(fp) = resolve_follow(sheet_id, m, follow, (span.0, end), ref_default, true)
            else {
                continue;
            };
            let pinned_from = vidcut_project::window_key::shaped(w, [frame.0, frame.1]).middle;
            let wref = target.map(|t| window_ref(sheet_id, m, &fp, t, ref_t, frame));
            let win_target = target.zip(wref.as_ref()).map(|((c, cf), r)| (c, cf, r));
            let matrices: Vec<Option<[f64; 9]>> = (span.0..end)
                .map(|t| {
                    follow_matrix_in_window(p, &fp, win_target, pinned_from, (t, ref_t), frame)
                })
                .collect();
            if matrices.iter().any(Option::is_some) {
                w.track = Some(WindowTrack {
                    first: key_first,
                    matrices: Arc::new(matrices),
                });
            }
        }
    });
}

pub fn attach_follows(
    p: &Project,
    sheet_id: &SheetId,
    c: Timed<&Clip>,
    own: &mut Placed,
    span: (i64, i64),
) {
    attach_beside(sheet_id, Mates::open(p), c, own, span);
}

pub(super) fn attach_beside(
    sheet_id: &SheetId,
    m: Mates,
    c: Timed<&Clip>,
    own: &mut Placed,
    span: (i64, i64),
) {
    let p = m.p;
    own.clock = FileClock::of(p, &c);
    if span.1 <= span.0 {
        return;
    }
    if let Some(follow) = own.picture.follow.as_ref().filter(|f| f.active()) {
        let mut visited = HashSet::from([c.id]);
        own.follow = resolve_follow_inner(sheet_id, m, follow, span, c.start, true, &mut visited);
    }
    if let Some(comp) = own.picture.composition.as_mut() {
        tag_clip_context(comp, p, &c);
    }
    own.effect_follows.clear();
    for (i, e) in own.picture.effects.iter().enumerate() {
        let Some(follow) = e
            .mask
            .as_ref()
            .filter(|m| m.on)
            .and_then(|m| m.follow.as_ref())
            .filter(|f| f.active())
        else {
            continue;
        };
        if let Some(fp) = resolve_follow(sheet_id, m, follow, span, c.start, false) {
            own.effect_follows.push((i, fp));
        }
    }
    let key_first = c.content_at(span.0);
    let target = Some((c, own.follow.as_ref()));
    if let Some(g) = own.picture.grade.as_mut() {
        grade_follows(sheet_id, m, g, span, key_first, target);
    }
    if let Some(g) = own.picture.pre_clip_grade.as_mut() {
        grade_follows(sheet_id, m, g, span, key_first, target);
    }
}
