use std::collections::BTreeSet;
use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use vidcut_project::error::{Error, Result};
use vidcut_project::grade_keys::LAST_PROFILE;
use vidcut_project::model::{
    Clip, ClipId, GradeKeyKind, InputSizing, Picture, Project, Sizing, Timed,
};
use vidcut_project::shared::Shared;

use super::grade_keys::KindChange;
use super::keyframes::Pick;
use vidcut_project::lookup;
use vidcut_project::lookup::locate;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SizingChange {
    pub pan: Option<f64>,
    pub tilt: Option<f64>,
    pub zoom: Option<f64>,
    pub rotate: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub pitch: Option<f64>,
    pub yaw: Option<f64>,
    pub flip_horizontal: Option<bool>,
    pub flip_vertical: Option<bool>,
}

impl SizingChange {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn on(&self, s: &Sizing) -> Sizing {
        Sizing {
            pan: self.pan.unwrap_or(s.pan),
            tilt: self.tilt.unwrap_or(s.tilt),
            zoom: self.zoom.unwrap_or(s.zoom),
            rotate: self.rotate.unwrap_or(s.rotate),
            width: self.width.unwrap_or(s.width),
            height: self.height.unwrap_or(s.height),
            pitch: self.pitch.unwrap_or(s.pitch),
            yaw: self.yaw.unwrap_or(s.yaw),
            flip_horizontal: self.flip_horizontal.unwrap_or(s.flip_horizontal),
            flip_vertical: self.flip_vertical.unwrap_or(s.flip_vertical),
        }
    }
}

fn values_checked(s: &Sizing) -> Result<()> {
    let (lo, hi) = Sizing::SCALE;
    for (name, v) in [("zoom", s.zoom), ("width", s.width), ("height", s.height)] {
        if !(lo..=hi).contains(&v) {
            return Err(Error::invalid(format!(
                "the Input Sizing {name} goes from {lo} to {hi}, not {v}"
            )));
        }
    }
    let reach = Sizing::REACH;
    for (name, v) in [("pan", s.pan), ("tilt", s.tilt)] {
        if !(-reach..=reach).contains(&v) {
            return Err(Error::invalid(format!(
                "the Input Sizing {name} goes from -{reach} to {reach} frames, not {v}"
            )));
        }
    }
    let turns = Picture::TURNS;
    if !(-turns..=turns).contains(&s.rotate) {
        return Err(Error::invalid(format!(
            "the Input Sizing rotate goes from -{turns} to {turns} degrees, not {}",
            s.rotate
        )));
    }
    let lean = Picture::LEAN;
    for (name, v) in [("pitch", s.pitch), ("yaw", s.yaw)] {
        if !(-lean..=lean).contains(&v) {
            return Err(Error::invalid(format!(
                "the Input Sizing {name} goes from -{lean} to {lean}, not {v}"
            )));
        }
    }
    Ok(())
}

pub(crate) fn checked(s: &InputSizing) -> Result<Option<InputSizing>> {
    values_checked(&s.values)?;
    for (i, k) in s.keys.iter().enumerate() {
        values_checked(&k.values)?;
        if k.start > LAST_PROFILE || k.end > LAST_PROFILE {
            return Err(Error::invalid(format!(
                "the start and the end of a keyframe go from 0 to {LAST_PROFILE}"
            )));
        }
        if i > 0 && s.keys[i - 1].frame >= k.frame {
            return Err(Error::invalid(
                "the Input Sizing keyframes go in the order of their frames, one on a frame",
            ));
        }
    }
    Ok((!s.is_usual()).then(|| s.clone()))
}

fn edited<T>(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    edit: impl FnOnce(Timed<&Clip>, &mut InputSizing) -> Result<T>,
) -> Result<T> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci).cloned();
    lookup::picture::takes(p, sheet_id, ti, &c)?;
    let mut picture = c
        .picture
        .clone()
        .map(Shared::into_inner)
        .unwrap_or_default();
    let mut s = picture.input_sizing.take().unwrap_or_default();
    let out = edit(c.view(), &mut s)?;
    picture.input_sizing = checked(&s)?;
    p.tracks_mut(sheet_id).clip_mut(ti, ci).picture = super::picture::checked(&picture)?;
    Ok(out)
}

fn values_at<'a>(
    c: Timed<&Clip>,
    s: &'a mut InputSizing,
    at: Option<i64>,
) -> Result<&'a mut Sizing> {
    match at {
        Some(t) => Ok(s.values_at_mut(c.content_at(t))),
        None if s.keys.is_empty() => Ok(&mut s.values),
        None => Err(Error::usage("give `at`: the Input Sizing has keyframes")),
    }
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    at: Option<i64>,
    change: &SizingChange,
) -> Result<()> {
    if change.is_empty() {
        return Err(Error::usage(
            "grade.sizing.set needs a pan, tilt, zoom, rotate, width, height, pitch, yaw or flip",
        ));
    }
    edited(p, sheet_id, id, |c, s| {
        let v = values_at(c, s, at)?;
        *v = change.on(v);
        Ok(())
    })
}

pub fn reset(p: &mut Project, sheet_id: &SheetId, id: ClipId, at: Option<i64>) -> Result<()> {
    edited(p, sheet_id, id, |c, s| {
        *values_at(c, s, at)? = Sizing::default();
        Ok(())
    })
}

pub fn add_key(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    at: i64,
    kind: GradeKeyKind,
) -> Result<Value> {
    let profile = p.settings.dynamics_profile;
    edited(p, sheet_id, id, |c, s| {
        let frame = c.content_at(at);
        match s.keys.iter_mut().find(|k| k.frame == frame) {
            Some(k) => k.kind = kind,
            None => {
                let k = s.key_here(frame, kind, profile);
                s.put_key(k);
            }
        }
        Ok(json!({ "frame": frame, "sizing": true }))
    })
}

fn picked(c: Timed<&Clip>, s: &InputSizing, pick: &Pick) -> Result<Vec<i64>> {
    let frames: Vec<i64> = s.keys.iter().map(|k| k.frame).collect();
    let mut wanted: Option<BTreeSet<i64>> = None;
    if let Some(f) = &pick.frames {
        wanted.get_or_insert_default().extend(f);
    }
    for &t in pick.at.iter().flatten() {
        let on = (frames.iter().copied()).find(|f| c.key_time(*f).round() as i64 == t);
        wanted
            .get_or_insert_default()
            .insert(on.unwrap_or(c.content_at(t)));
    }
    if let Some(w) = &wanted
        && let Some(f) = w.iter().find(|f| !frames.contains(f))
    {
        return Err(Error::not_found(format!(
            "the Input Sizing has no keyframe on frame {f}"
        )));
    }
    let out: Vec<i64> = (frames.into_iter())
        .filter(|f| wanted.as_ref().is_none_or(|w| w.contains(f)))
        .collect();
    match out.is_empty() {
        true => Err(Error::not_found("the Input Sizing has no keyframes")),
        false => Ok(out),
    }
}

pub fn set_keys(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    pick: &Pick,
    change: &KindChange,
) -> Result<()> {
    if *change == KindChange::default() {
        return Err(Error::usage("give `kind`, `start` or `end`"));
    }
    edited(p, sheet_id, id, |c, s| {
        let frames = picked(c, s, pick)?;
        for k in s.keys.iter_mut().filter(|k| frames.contains(&k.frame)) {
            k.kind = change.kind.unwrap_or(k.kind);
            k.start = change.start.unwrap_or(k.start);
            k.end = change.end.unwrap_or(k.end);
        }
        Ok(())
    })
}

pub fn shift_keys(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    pick: &Pick,
    (by, to): (Option<i64>, Option<i64>),
) -> Result<()> {
    if by.is_some() == to.is_some() {
        return Err(Error::usage("give `by` or `to`"));
    }
    edited(p, sheet_id, id, |c, s| {
        let frames = picked(c, s, pick)?;
        if to.is_some() && frames.len() != 1 {
            return Err(Error::usage(format!(
                "`to` moves the keyframes of one frame; {} frames are chosen",
                frames.len()
            )));
        }
        let moved = |f: i64| match (by, to) {
            (Some(b), _) => c.key_at(c.key_time(f) + b as f64).round() as i64,
            (_, Some(t)) => c.content_at(t),
            _ => f,
        };
        let mut taken: BTreeSet<i64> = (s.keys.iter().map(|k| k.frame))
            .filter(|f| !frames.contains(f))
            .collect();
        for f in &frames {
            if !taken.insert(moved(*f)) {
                return Err(Error::invalid(format!(
                    "the Input Sizing already has a keyframe on frame {}",
                    moved(*f)
                )));
            }
        }
        for k in s.keys.iter_mut().filter(|k| frames.contains(&k.frame)) {
            k.frame = moved(k.frame);
        }
        s.keys.sort_by_key(|k| k.frame);
        Ok(())
    })
}

pub fn remove_keys(p: &mut Project, sheet_id: &SheetId, id: ClipId, pick: &Pick) -> Result<()> {
    edited(p, sheet_id, id, |c, s| {
        let frames = picked(c, s, pick)?;
        s.keys.retain(|k| !frames.contains(&k.frame));
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::{SizingChange, checked};
    use vidcut_project::lookup::input_sizing::shown;
    use vidcut_project::model::{GradeKeyKind, InputSizing, Sizing, SizingKey};

    #[test]
    fn sizing_pitch_and_yaw_validate_bounds_and_blend_across_keys() {
        let mut s = InputSizing {
            values: SizingChange {
                pitch: Some(0.5),
                yaw: Some(-1.0),
                ..Default::default()
            }
            .on(&Sizing::default()),
            keys: vec![
                SizingKey {
                    frame: 0,
                    kind: GradeKeyKind::Dynamic,
                    start: 10,
                    end: 10,
                    values: Sizing {
                        pitch: -1.5,
                        yaw: 0.5,
                        ..Default::default()
                    },
                },
                SizingKey {
                    frame: 10,
                    kind: GradeKeyKind::Dynamic,
                    start: 10,
                    end: 10,
                    values: Sizing {
                        pitch: 1.5,
                        yaw: -0.5,
                        ..Default::default()
                    },
                },
            ],
        };
        let valid = checked(&s).unwrap().unwrap();
        let mid = valid.at(5.0);
        assert_eq!((mid.pitch, mid.yaw), (0.0, 0.0));
        assert_eq!(shown(Some(&valid))["pitch"], 0.5);
        assert_eq!(shown(Some(&valid))["yaw"], -1.0);
        s.values.pitch = 1.6;
        assert!(checked(&s).is_err());
        s.values.pitch = 0.0;
        s.values.yaw = -1.6;
        assert!(checked(&s).is_err());
    }
}
