use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::model::{
    Clip, EffectKeys, Grade, GradeKey, GradeKeyKind, GradeNode, KeyStep, Keyframe, Project, Track,
    TrackKind, WindowKey,
};

use super::grade::{GradeOf, edited, locked, no_node, node};
use super::keyframes::Pick;
use super::locate;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KindChange {
    pub kind: Option<GradeKeyKind>,
    pub start: Option<u8>,
    pub end: Option<u8>,
}

enum Clock {
    Timeline,
    Clip(Box<Clip>),
}

impl Clock {
    fn of(p: &Project, of: &GradeOf) -> Result<Self> {
        Ok(match of {
            GradeOf::Timeline => Self::Timeline,
            GradeOf::Clip(id, _) | GradeOf::Group(id, _) => {
                let (ti, ci) = locate(p, id)?;
                Self::Clip(Box::new(p.tracks[ti].clips[ci].clone()))
            }
        })
    }

    fn frame(&self, t: i64) -> i64 {
        match self {
            Self::Timeline => t,
            Self::Clip(c) => c.content_at(t),
        }
    }

    fn time(&self, frame: i64) -> i64 {
        match self {
            Self::Timeline => frame,
            Self::Clip(c) => c.key_time(frame).round() as i64,
        }
    }

    fn moved(&self, frame: i64, by: i64) -> i64 {
        match self {
            Self::Timeline => frame + by,
            Self::Clip(c) => c.key_at(c.key_time(frame) + by as f64).round() as i64,
        }
    }
}

trait Framed {
    fn frame(&self) -> i64;
    fn frame_mut(&mut self) -> &mut i64;
}

impl Framed for GradeKey {
    fn frame(&self) -> i64 {
        self.frame
    }
    fn frame_mut(&mut self) -> &mut i64 {
        &mut self.frame
    }
}

impl Framed for WindowKey {
    fn frame(&self) -> i64 {
        self.frame
    }
    fn frame_mut(&mut self) -> &mut i64 {
        &mut self.frame
    }
}

impl Framed for Keyframe {
    fn frame(&self) -> i64 {
        self.frame
    }
    fn frame_mut(&mut self) -> &mut i64 {
        &mut self.frame
    }
}

fn shift_effect_keys(
    c: &mut EffectKeys,
    mine: impl Fn(i64) -> bool,
    moved: impl Fn(i64) -> i64,
) -> std::result::Result<(), i64> {
    if c.y.len() != c.keys.len() {
        return shifted(&mut c.keys, mine, moved);
    }
    let mut taken: BTreeSet<i64> = (c.keys.iter().map(|k| k.frame))
        .filter(|f| !mine(*f))
        .collect();
    for f in c.keys.iter().map(|k| k.frame).filter(|f| mine(*f)) {
        if !taken.insert(moved(f)) {
            return Err(moved(f));
        }
    }
    let mut pairs: Vec<(Keyframe, f64)> = c
        .keys
        .iter()
        .copied()
        .zip(c.y.iter().copied())
        .map(|(mut k, y)| {
            if mine(k.frame) {
                k.frame = moved(k.frame);
            }
            (k, y)
        })
        .collect();
    pairs.sort_by_key(|(k, _)| k.frame);
    (c.keys, c.y) = pairs.into_iter().unzip();
    Ok(())
}

fn remove_effect_frame(c: &mut EffectKeys, frame: i64) {
    if c.y.len() == c.keys.len() {
        let mut keep_keys = Vec::with_capacity(c.keys.len());
        let mut keep_y = Vec::with_capacity(c.y.len());
        for (k, y) in c.keys.iter().copied().zip(c.y.iter().copied()) {
            if k.frame != frame {
                keep_keys.push(k);
                keep_y.push(y);
            }
        }
        (c.keys, c.y) = (keep_keys, keep_y);
    } else {
        c.keys.retain(|k| k.frame != frame);
    }
}

fn shifted<K: Framed>(
    keys: &mut [K],
    mine: impl Fn(i64) -> bool,
    moved: impl Fn(i64) -> i64,
) -> std::result::Result<(), i64> {
    let mut taken: BTreeSet<i64> = (keys.iter().map(K::frame)).filter(|f| !mine(*f)).collect();
    for f in keys.iter().map(K::frame).filter(|f| mine(*f)) {
        if !taken.insert(moved(f)) {
            return Err(moved(f));
        }
    }
    for k in keys.iter_mut().filter(|k| mine(k.frame())) {
        *k.frame_mut() = moved(k.frame());
    }
    keys.sort_by_key(K::frame);
    Ok(())
}

fn frames_of(d: &GradeNode, window: Option<usize>) -> Vec<i64> {
    match window {
        None => d.key_frames(),
        Some(i) => {
            (d.windows.get(i)).map_or_else(Vec::new, |w| w.keys.iter().map(|k| k.frame).collect())
        }
    }
}

fn lanes(d: &mut GradeNode, window: Option<usize>) -> impl Iterator<Item = &mut Vec<WindowKey>> {
    (d.windows.iter_mut().enumerate())
        .filter(move |(i, _)| window.is_none_or(|j| j == *i))
        .map(|(_, w)| &mut w.keys)
}

fn targets(g: &Grade, n: Option<u32>, window: Option<usize>) -> Result<Vec<u32>> {
    if let Some(i) = window {
        let Some(n) = n else {
            return Err(Error::usage("give `node` with `window`"));
        };
        let count = g.node(n).map_or(0, |d| d.windows.len());
        if g.node(n).is_some() && i >= count {
            return Err(Error::not_found(format!(
                "node {n} has {count} windows: there is no window {i}"
            )));
        }
    }
    match n {
        Some(n) => match g.node(n) {
            Some(d) if !d.takes_keyframes() => Err(Error::invalid(format!(
                "node {n} is a mixer, which takes no keyframes"
            ))),
            Some(d) if d.locked => Err(locked(n)),
            Some(_) => Ok(vec![n]),
            None => Err(no_node(n)),
        },
        None => {
            let all: Vec<u32> = (g.nodes.iter().zip(1..))
                .filter(|(d, _)| d.takes_keyframes() && !d.locked)
                .map(|(_, k)| k)
                .collect();
            match all.is_empty() {
                true => Err(Error::invalid(
                    "the grade has no corrector or key mixer that is not locked",
                )),
                false => Ok(all),
            }
        }
    }
}

fn picked(
    g: &Grade,
    (n, window): (Option<u32>, Option<usize>),
    pick: &Pick,
    clock: &Clock,
) -> Result<Vec<(u32, i64)>> {
    let nodes = targets(g, n, window)?;
    let frames = |k: u32| g.node(k).map_or_else(Vec::new, |d| frames_of(d, window));
    let has = |k: u32, f: i64| frames(k).contains(&f);
    let mut wanted: Option<BTreeSet<i64>> = None;
    if let Some(frames) = &pick.frames {
        wanted.get_or_insert_default().extend(frames);
    }
    for &t in pick.at.iter().flatten() {
        let on = (nodes.iter().copied())
            .flat_map(frames)
            .find(|f| clock.time(*f) == t);
        wanted
            .get_or_insert_default()
            .insert(on.unwrap_or(clock.frame(t)));
    }
    let out: Vec<(u32, i64)> = (nodes.iter().copied())
        .flat_map(|k| frames(k).into_iter().map(move |f| (k, f)))
        .filter(|(_, f)| wanted.as_ref().is_none_or(|w| w.contains(f)))
        .collect();
    if let Some(w) = &wanted
        && let Some(f) = w.iter().find(|f| !nodes.iter().any(|k| has(*k, **f)))
    {
        return Err(Error::not_found(format!(
            "the grade has no keyframe on frame {f}"
        )));
    }
    if out.is_empty() {
        return Err(Error::not_found("the grade has no keyframes"));
    }
    Ok(out)
}

pub fn add(
    p: &mut Project,
    of: &GradeOf,
    (n, window): (Option<u32>, Option<usize>),
    at: i64,
    kind: GradeKeyKind,
) -> Result<Value> {
    let frame = Clock::of(p, of)?.frame(at);
    let profile = p.settings.dynamics_profile;
    let mut made = Vec::new();
    edited(p, of, |g| {
        for k in targets(g, n, window)? {
            let d = node(g, k)?;
            if window.is_none() {
                match d.keys.iter_mut().find(|key| key.frame == frame) {
                    Some(key) => key.kind = kind,
                    None => {
                        let key = d.key_here(frame, kind, profile);
                        d.put_key(key);
                    }
                }
            }
            for (i, w) in d.windows.iter_mut().enumerate() {
                if window.is_some_and(|j| j != i) {
                    continue;
                }
                match w.keys.iter_mut().find(|key| key.frame == frame) {
                    Some(key) => key.kind = kind,
                    None => {
                        let key = w.key_here(frame, kind, profile);
                        w.put_key(key);
                    }
                }
            }
            made.push(k);
        }
        Ok(())
    })?;
    Ok(json!({ "frame": frame, "nodes": made }))
}

pub fn edl_frames(p: &Project) -> Vec<i64> {
    let end = p.end();
    let frames: BTreeSet<i64> = (p.tracks.iter())
        .filter(|t| t.kind == TrackKind::Video)
        .flat_map(Track::edit_points)
        .filter(|f| *f > 0 && *f < end)
        .collect();
    frames.into_iter().collect()
}

pub fn add_marks(p: &mut Project, n: Option<u32>) -> Result<Value> {
    let frames = edl_frames(p);
    if frames.is_empty() {
        return Err(Error::invalid("the timeline has no edits"));
    }
    let profile = p.settings.dynamics_profile;
    let mut made = Vec::new();
    edited(p, &GradeOf::Timeline, |g| {
        for k in targets(g, n, None)? {
            let d = node(g, k)?;
            let marks: Vec<GradeKey> = (frames.iter())
                .filter(|f| d.key_on(**f).is_none())
                .map(|f| GradeKey {
                    edl: true,
                    ..d.key_here(*f, GradeKeyKind::Static, profile)
                })
                .collect();
            for mark in marks {
                d.put_key(mark);
            }
            for w in &mut d.windows {
                let marks: Vec<WindowKey> = (frames.iter())
                    .filter(|f| w.keys.iter().all(|k| k.frame != **f))
                    .map(|f| WindowKey {
                        edl: true,
                        ..w.key_here(*f, GradeKeyKind::Static, profile)
                    })
                    .collect();
                for mark in marks {
                    w.put_key(mark);
                }
            }
            made.push(k);
        }
        Ok(())
    })?;
    Ok(json!({ "frames": frames, "nodes": made }))
}

pub fn remove_marks(p: &mut Project, of: &GradeOf, n: Option<u32>) -> Result<()> {
    edited(p, of, |g| {
        let mut gone = false;
        for k in targets(g, n, None)? {
            let d = node(g, k)?;
            gone |= d.keys.iter().any(|key| key.edl);
            d.keys.retain(|key| !key.edl);
            for keys in lanes(d, None) {
                gone |= keys.iter().any(|key| key.edl);
                keys.retain(|key| !key.edl);
            }
        }
        match gone {
            true => Ok(()),
            false => Err(Error::not_found("the grade has no EDL marks")),
        }
    })
}

pub fn set(
    p: &mut Project,
    of: &GradeOf,
    (n, window): (Option<u32>, Option<usize>),
    pick: &Pick,
    change: &KindChange,
) -> Result<()> {
    if *change == KindChange::default() {
        return Err(Error::usage("give `kind`, `start` or `end`"));
    }
    let clock = Clock::of(p, of)?;
    edited(p, of, |g| {
        for (k, f) in picked(g, (n, window), pick, &clock)? {
            let d = node(g, k)?;
            if window.is_none() {
                if let Some(key) = d.keys.iter_mut().find(|key| key.frame == f) {
                    key.kind = change.kind.unwrap_or(key.kind);
                    key.start = change.start.unwrap_or(key.start);
                    key.end = change.end.unwrap_or(key.end);
                }
                if let Some(kind) = change.kind
                    && let Some(e) = d.effect.as_mut()
                {
                    for c in &mut e.keys {
                        if let Some(key) = c.keys.iter_mut().find(|k| k.frame == f) {
                            match kind {
                                GradeKeyKind::Static => {
                                    key.step = Some(KeyStep::In);
                                    (key.in_handle, key.out_handle) = (None, None);
                                }
                                GradeKeyKind::Dynamic => key.step = None,
                            }
                        }
                    }
                }
            }
            for key in
                lanes(d, window).flat_map(|keys| keys.iter_mut().filter(|key| key.frame == f))
            {
                key.kind = change.kind.unwrap_or(key.kind);
                key.start = change.start.unwrap_or(key.start);
                key.end = change.end.unwrap_or(key.end);
            }
        }
        Ok(())
    })
}

pub fn shift(
    p: &mut Project,
    of: &GradeOf,
    (n, window): (Option<u32>, Option<usize>),
    pick: &Pick,
    (by, to): (Option<i64>, Option<i64>),
) -> Result<()> {
    if by.is_some() == to.is_some() {
        return Err(Error::usage("give `by` or `to`"));
    }
    let clock = Clock::of(p, of)?;
    edited(p, of, |g| {
        let chosen = picked(g, (n, window), pick, &clock)?;
        let frames: BTreeSet<i64> = chosen.iter().map(|(_, f)| *f).collect();
        if to.is_some() && frames.len() != 1 {
            return Err(Error::usage(format!(
                "`to` moves the keyframes of one frame; {} frames are chosen",
                frames.len()
            )));
        }
        let moved = |f: i64| match (by, to) {
            (Some(b), _) => clock.moved(f, b),
            (_, Some(t)) => clock.frame(t),
            _ => f,
        };
        for k in chosen.iter().map(|(k, _)| *k).collect::<BTreeSet<u32>>() {
            let d = node(g, k)?;
            let mine = |f: i64| chosen.contains(&(k, f));
            let taken =
                |f: i64| Error::invalid(format!("node {k} already has a keyframe on frame {f}"));
            if window.is_none() {
                shifted(&mut d.keys, mine, moved).map_err(taken)?;
                if let Some(e) = d.effect.as_mut() {
                    for c in &mut e.keys {
                        shift_effect_keys(c, mine, moved).map_err(taken)?;
                    }
                }
            }
            for keys in lanes(d, window) {
                shifted(keys, mine, moved).map_err(taken)?;
            }
        }
        Ok(())
    })
}

pub fn remove(
    p: &mut Project,
    of: &GradeOf,
    (n, window): (Option<u32>, Option<usize>),
    pick: &Pick,
) -> Result<()> {
    let clock = Clock::of(p, of)?;
    edited(p, of, |g| {
        let chosen = picked(g, (n, window), pick, &clock)?;
        for (k, f) in chosen {
            let d = node(g, k)?;
            if window.is_none() {
                d.keys.retain(|key| key.frame != f);
                if let Some(e) = d.effect.as_mut() {
                    for c in &mut e.keys {
                        remove_effect_frame(c, f);
                    }
                    e.keys.retain(|c| !c.keys.is_empty());
                }
            }
            for keys in lanes(d, window) {
                keys.retain(|key| key.frame != f);
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect_keys::Keyed as _;
    use crate::model::{EffectType, EffectValue, Grade, Picture};
    use crate::test_support::Fixture;

    #[test]
    fn grade_key_ops_include_node_effect_keyframes_and_align_y() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let cid = f.append("m1", 0, 100);
        let mut p = f.editor.project().clone();
        let mut g = Grade::usual(p.frame_size());
        let mut fx = EffectType::Vignette.made();
        fx.put_point(EffectValue::Center, 10, [0.2, 0.3]);
        fx.put_point(EffectValue::Center, 20, [0.8, 0.7]);
        g.nodes[0].effect = Some(fx);
        let (ti, ci) = p.find_clip(&cid).unwrap();
        p.tracks[ti].clips[ci].picture = Some(
            Picture {
                grade: Some(g),
                ..Picture::default()
            }
            .into(),
        );
        let of = GradeOf::Clip(cid.clone(), 1);
        let at_pick = |frame: i64| Pick {
            at: Some(vec![frame]),
            ..Pick::default()
        };
        let node = |p: &Project| {
            p.clip(&cid)
                .unwrap()
                .picture
                .as_ref()
                .unwrap()
                .grade
                .as_ref()
                .unwrap()
                .nodes[0]
                .clone()
        };
        assert_eq!(node(&p).marks(), vec![(10, true), (20, true)]);
        assert_eq!(node(&p).keys_on(10), vec![(GradeKeyKind::Dynamic, 0, 0)]);

        let change = KindChange {
            kind: Some(GradeKeyKind::Static),
            start: None,
            end: None,
        };
        set(&mut p, &of, (Some(1), None), &at_pick(10), &change).unwrap();
        assert_eq!(node(&p).marks(), vec![(10, false), (20, true)]);
        assert_eq!(node(&p).keys_on(10), vec![(GradeKeyKind::Static, 0, 0)]);

        shift(&mut p, &of, (Some(1), None), &at_pick(10), (None, Some(25))).unwrap();
        let ch = &node(&p).effect.unwrap().keys[0];
        let frames: Vec<i64> = ch.keys.iter().map(|k| k.frame).collect();
        let xs: Vec<f64> = ch.keys.iter().map(|k| k.value).collect();
        assert_eq!(frames, vec![20, 25]);
        assert_eq!(xs, vec![0.8, 0.2]);
        assert_eq!(ch.y, vec![0.7, 0.3]);

        remove(&mut p, &of, (Some(1), None), &at_pick(20)).unwrap();
        let ch = &node(&p).effect.unwrap().keys[0];
        assert_eq!(ch.keys.len(), 1);
        assert_eq!(ch.keys[0].frame, 25);
        assert_eq!(ch.keys[0].value, 0.2);
        assert_eq!(ch.y, vec![0.3]);
    }
}
