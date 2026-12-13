use std::borrow::Cow;
use std::collections::HashSet;

use serde_json::{Value, json};

use super::locate;
use crate::effect_keys::Keyed;
use crate::error::{Error, Result};
use crate::generators::{Axis, CENTER, checked_center};
use crate::keyframes::{
    PictureValue, checked, checked_handle, clamped_pan, ease_mark, ease_of, put_pair, reshape,
    tilt, value_limits,
};
use crate::model::{
    Clip, ClipAudio, Copied, Ease, Effect, EffectValue, Generator, Gradient, Handle, Inside,
    KeyRepeat, KeyStep, Keyframe, LowerThirdLine, Picture, Project, Title, TitleKind,
};
use crate::request::{CopiedKey, EffectParam, KeyParam, KeyPicks, KeyScale, KeySkew, KeyValue};
use crate::validate::{GAIN, PAN};

const ANCHOR_LINEAR: &str = "the anchor point's keyframes are linear: they take no ease or handles";
const SMOOTH_POSITION: &str = "`smooth` takes the position of a clip";
const SPEED_SET: &str =
    "a speed keyframe takes no value or handles: speed.set sets the speed of a section";
const SPEED_ADD: &str = "a new speed keyframe takes no value or ease: speed.set sets the speed \
     of a section, and keyframes.set its ease";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pick {
    pub frames: Option<Vec<i64>>,
    pub at: Option<Vec<i64>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyChange {
    pub value: Option<KeyValue>,
    pub by: Option<KeyValue>,
    pub ease: Option<Ease>,
    pub tilt: bool,
    pub smooth: bool,
    pub in_handle: Option<Option<Handle>>,
    pub out_handle: Option<Option<Handle>>,
}

fn check_keyed_audio(
    p: &Project,
    ids: &[String],
    at: Option<i64>,
    name: &str,
    has: impl Fn(&ClipAudio) -> bool,
) -> Result<()> {
    let clips: Vec<&Clip> = ids.iter().filter_map(|id| p.clip(id)).collect();
    let all_keyed = clips.iter().all(|c| c.audio.as_ref().is_some_and(&has));
    if clips.is_empty() || !all_keyed {
        return Ok(());
    }
    match at {
        None => Err(Error::usage(format!(
            "{} has {name} keyframes: give `at` for the keyframe",
            clips[0].id
        ))),
        Some(_) => Ok(()),
    }
}

pub fn check_keyed_gain(p: &Project, ids: &[String], at: Option<i64>) -> Result<()> {
    check_keyed_audio(p, ids, at, "volume", ClipAudio::is_keyed)
}

pub fn check_keyed_pan(p: &Project, ids: &[String], at: Option<i64>) -> Result<()> {
    check_keyed_audio(p, ids, at, "pan", ClipAudio::is_pan_keyed)
}

pub fn put_value(keys: &mut Vec<Keyframe>, frame: i64, value: f64) {
    reshape(keys, |marked| {
        match marked.iter_mut().find(|(k, _)| k.frame == frame) {
            Some((k, _)) => k.value = value,
            None => marked.push((
                Keyframe {
                    frame,
                    value,
                    in_handle: None,
                    out_handle: None,
                    step: None,
                    repeat: None,
                },
                None,
            )),
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Number {
    Volume,
    Pan,
    Center(Axis),
    Effect(EffectParam),
    Title(EffectValue),
}

impl Number {
    fn of(param: KeyParam) -> Self {
        if let Some(v) = param.style_value() {
            return Self::Title(v);
        }
        match param {
            KeyParam::Pan => Self::Pan,
            KeyParam::CenterX => Self::Center(Axis::X),
            KeyParam::CenterY => Self::Center(Axis::Y),
            KeyParam::Effect(q) => Self::Effect(q),
            _ => Self::Volume,
        }
    }

    fn name(self) -> String {
        match self {
            Self::Volume => "volume".to_string(),
            Self::Pan => "pan".to_string(),
            Self::Center(Axis::X) => "center x".to_string(),
            Self::Center(Axis::Y) => "center y".to_string(),
            Self::Effect(q) => q.value.name().replace('_', " "),
            Self::Title(v) => v.name().replace('_', " "),
        }
    }

    fn takes(self, c: &Clip) -> bool {
        match self {
            Self::Volume | Self::Pan => c.audio.is_some(),
            Self::Center(_) => gradient(c).is_some(),
            Self::Effect(q) => effect_of(c, q).is_some_and(|e| e.takes(q.value)),
            Self::Title(v) => c.title.as_ref().is_some_and(|t| t.takes(v)),
        }
    }

    fn missing(self) -> &'static str {
        match self {
            Self::Volume | Self::Pan => "has no sound",
            Self::Center(_) => "is not a Four Color Gradient",
            Self::Effect(_) => "has no effect with that value",
            Self::Title(v) => match Title::part_of(v) {
                "shadow" => "is not a title with a shadow",
                "background" => "is not a title with a background",
                "text" => "is not a title",
                "spaced text" => "is not a title other than a scroll",
                _ => "is not a title with a background shape",
            },
        }
    }

    fn pair(self) -> bool {
        match self {
            Self::Effect(q) => q.value.pair(),
            Self::Title(v) => v.pair(),
            _ => false,
        }
    }

    fn ys(self, c: &Clip) -> &[f64] {
        match self {
            Self::Effect(q) => effect_of(c, q).map_or(&[], |e| e.y_of(q.value)),
            Self::Title(v) => c.title.as_ref().map_or(&[], |t| t.y_of(v)),
            _ => &[],
        }
    }

    fn point_at(self, c: &Clip, frame: f64) -> [f64; 2] {
        match self {
            Self::Effect(q) => effect_of(c, q).map_or([0.0; 2], |e| e.point_at(q.value, frame)),
            Self::Title(v) => c
                .title
                .as_ref()
                .map_or([0.0; 2], |t| t.stepped_at(v, frame)),
            _ => [self.value_at(c, frame), 0.0],
        }
    }

    fn checked_point(self, [x, y]: [f64; 2]) -> Result<[f64; 2]> {
        let y = if self.pair() { self.checked(y)? } else { y };
        Ok([self.checked(x)?, y])
    }

    fn keys(self, c: &Clip) -> &[Keyframe] {
        match self {
            Self::Volume => c.audio.as_ref().map_or(&[], |a| a.gain_keys.as_slice()),
            Self::Pan => c.audio.as_ref().map_or(&[], |a| a.pan_keys.as_slice()),
            Self::Center(axis) => gradient(c).map_or(&[], |g| g.keys(axis)),
            Self::Effect(q) => effect_of(c, q).map_or(&[], |e| e.keys_of(q.value)),
            Self::Title(v) => c.title.as_ref().map_or(&[], |t| Keyed::keys_of(t, v)),
        }
    }

    fn channel_mut(self, c: Inside<'_>) -> Option<Channel<'_>> {
        match self {
            Self::Volume => c.audio.as_mut().map(|a| (&mut a.gain_keys, None)),
            Self::Pan => c.audio.as_mut().map(|a| (&mut a.pan_keys, None)),
            Self::Center(axis) => match c.generator {
                Some(Generator::FourColorGradient(g)) => Some((g.keys_mut(axis), None)),
                _ => None,
            },
            Self::Effect(q) => c
                .picture
                .as_mut()?
                .effects
                .get_mut(q.effect)?
                .channel_mut(q.value),
            Self::Title(v) => c.title.as_mut()?.channel_mut(v),
        }
    }

    fn value_at(self, c: &Clip, frame: f64) -> f64 {
        match self {
            Self::Volume => c.audio.as_ref().map_or(0.0, |a| a.db_at(frame)),
            Self::Pan => c.audio.as_ref().map_or(0.0, |a| a.pan_at(frame)),
            Self::Center(axis) => gradient(c).map_or(0.0, |g| g.center_at(axis, frame)),
            Self::Effect(q) => effect_of(c, q).map_or(0.0, |e| e.value_at(q.value, frame)),
            Self::Title(v) => c.title.as_ref().map_or(0.0, |t| t.stepped_at(v, frame)[0]),
        }
    }

    fn checked(self, value: f64) -> Result<f64> {
        match self {
            Self::Volume => checked(value),
            Self::Pan => clamped_pan(value),
            Self::Center(_) => checked_center(value),
            Self::Effect(_) | Self::Title(_) if value.is_finite() => Ok(value),
            Self::Effect(_) | Self::Title(_) => {
                Err(Error::invalid("a keyframe's value is a finite number"))
            }
        }
    }

    fn limited(self, c: &Clip, value: f64) -> f64 {
        let (low, high) = match self {
            Self::Volume => (*GAIN.start(), *GAIN.end()),
            Self::Pan => (*PAN.start(), *PAN.end()),
            Self::Center(_) => (*CENTER.start(), *CENTER.end()),
            Self::Effect(q) => effect_of(c, q)
                .and_then(|e| e.range_of(q.value))
                .unwrap_or((value, value)),
            Self::Title(v) => c
                .title
                .as_ref()
                .and_then(|t| t.range_of(v))
                .unwrap_or((value, value)),
        };
        value.clamp(low, high)
    }
}

type Channel<'a> = (&'a mut Vec<Keyframe>, Option<&'a mut Vec<f64>>);

fn ys_after(keys: &[Keyframe], follow: &[(i64, f64)]) -> Vec<f64> {
    keys.iter()
        .map(|k| {
            follow
                .iter()
                .find(|(f, _)| *f == k.frame)
                .map_or(0.0, |(_, y)| *y)
        })
        .collect()
}

fn number_value(
    param: KeyParam,
    number: Number,
    value: Option<KeyValue>,
) -> Result<Option<[f64; 2]>> {
    match (number.pair(), value) {
        (_, None) => Ok(None),
        (true, Some(KeyValue::Pair(n))) => Ok(Some(n)),
        (false, Some(KeyValue::Scalar(n))) => Ok(Some([n, 0.0])),
        (true, Some(KeyValue::Scalar(_))) => {
            Err(Error::usage(format!("{} is x and y", param_name(param))))
        }
        (false, Some(KeyValue::Pair(_))) => Err(Error::usage(format!(
            "{} takes one number",
            param_name(param)
        ))),
    }
}

fn effect_of(c: &Clip, q: EffectParam) -> Option<&Effect> {
    c.picture.as_ref()?.effects.get(q.effect)
}

fn settled(p: &mut Project, ids: &[String], number: Number) -> Result<()> {
    if let Number::Title(_) = number {
        for id in ids {
            let (ti, ci) = locate(p, id)?;
            if let Some(t) = p.tracks.clip_mut(ti, ci).title.as_mut() {
                *t = super::titles::checked(t)?;
            }
        }
        return Ok(());
    }
    let Number::Effect(q) = number else {
        return Ok(());
    };
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        let picture = p.tracks.content_mut(ti, ci).picture.as_mut();
        if let Some(e) = picture.and_then(|x| x.effects.get_mut(q.effect)) {
            *e = super::picture::effect_checked(e)?;
        }
    }
    Ok(())
}

fn gradient(c: &Clip) -> Option<&Gradient> {
    match &c.generator {
        Some(Generator::FourColorGradient(g)) => Some(g),
        _ => None,
    }
}

fn number_mut<'a>(p: &'a mut Project, id: &str, number: Number) -> Result<(Channel<'a>, Clip)> {
    let (ti, ci) = locate(p, id)?;
    let shape = p.tracks.at(ti).clips[ci].clone();
    let channel = number
        .channel_mut(p.tracks.content_mut(ti, ci))
        .ok_or_else(|| Error::invalid(format!("{id} {}", number.missing())))?;
    Ok((channel, shape))
}

pub fn add(
    p: &mut Project,
    ids: &[String],
    param: KeyParam,
    at: i64,
    value: Option<KeyValue>,
    ease: Option<Ease>,
) -> Result<Vec<(String, i64)>> {
    picture_only(p, ids, param)?;
    if param.is_speed() {
        if value.is_some() || ease.is_some() {
            return Err(Error::usage(SPEED_ADD));
        }
        return super::speed::add_keyframe(p, ids, at);
    }
    if let Some(v) = picture_param(param) {
        return add_picture(p, ids, (v, param.on_text()), at, value, ease);
    }
    let number = Number::of(param);
    let value = number_value(param, number, value)?;
    let added = add_number(p, ids, number, at, value, ease)?;
    settled(p, ids, number)?;
    Ok(added)
}

fn add_number(
    p: &mut Project,
    ids: &[String],
    number: Number,
    at: i64,
    value: Option<[f64; 2]>,
    ease: Option<Ease>,
) -> Result<Vec<(String, i64)>> {
    let value = value.map(|v| number.checked_point(v)).transpose()?;
    let takes = |c: &Clip| number.takes(c);
    let targets: Vec<String> = ids
        .iter()
        .filter(|id| p.clip(id).is_some_and(takes))
        .cloned()
        .collect();
    if targets.is_empty() {
        for id in ids {
            locate(p, id)?;
        }
        return Err(Error::invalid(format!(
            "no clip of {} {}",
            ids.join(", "),
            match number {
                Number::Volume | Number::Pan => "has sound",
                Number::Center(_) => "is a Four Color Gradient",
                Number::Effect(_) => "has an effect with that value",
                Number::Title(v) => match Title::part_of(v) {
                    "shadow" => "is a title with a shadow",
                    "background" => "is a title with a background",
                    "text" => "is a title",
                    "spaced text" => "is a title other than a scroll",
                    _ => "is a title with a background shape",
                },
            }
        )));
    }
    if number == Number::Title(EffectValue::TextSize) {
        let height = p.height();
        for id in &targets {
            if let Some(t) = title_mut(p, id) {
                t.style.size = Some(t.text_fraction(height));
            }
        }
    }
    let mut added = Vec::new();
    for id in &targets {
        let ((keys, y), c) = number_mut(p, id, number)?;
        let frame = c.content_at(at);
        let point = value.unwrap_or_else(|| number.point_at(&c, frame as f64));
        if let Some(y) = y {
            put_pair(keys, y, frame, point);
            if let Some(e) = ease {
                ease_mark(keys, frame, e);
            }
            added.push((id.clone(), frame));
            continue;
        }
        let v = point[0];
        reshape(keys, |marked| {
            let i = match marked.iter().position(|(k, _)| k.frame == frame) {
                Some(i) => {
                    marked[i].0.value = v;
                    i
                }
                None => {
                    marked.push((
                        Keyframe {
                            frame,
                            value: v,
                            in_handle: None,
                            out_handle: None,
                            step: None,
                            repeat: None,
                        },
                        None,
                    ));
                    marked.len() - 1
                }
            };
            if let Some(e) = ease {
                eased(&mut marked[i], e);
            }
        });
        added.push((id.clone(), frame));
    }
    Ok(added)
}

fn eased((k, mark): &mut (Keyframe, Option<Ease>), e: Ease) {
    *mark = Some(e);
    if e.is_linear() {
        (k.in_handle, k.out_handle) = (None, None);
    }
}

pub(super) fn picked_as(
    c: &Clip,
    keys: &[Keyframe],
    pick: &Pick,
    name: &str,
) -> Result<HashSet<i64>> {
    let mut out = HashSet::new();
    if pick.frames.is_none() && pick.at.is_none() {
        out.extend(keys.iter().map(|k| k.frame));
        return Ok(out);
    }
    for &f in pick.frames.iter().flatten() {
        if !keys.iter().any(|k| k.frame == f) {
            return Err(Error::not_found(format!(
                "{} has no {name} keyframe on source frame {f}",
                c.id
            )));
        }
        out.insert(f);
    }
    for &t in pick.at.iter().flatten() {
        let k = keys
            .iter()
            .find(|k| c.key_time(k.frame).round() as i64 == t)
            .ok_or_else(|| {
                Error::not_found(format!("{} has no {name} keyframe at frame {t}", c.id))
            })?;
        out.insert(k.frame);
    }
    Ok(out)
}

fn keyed_number<'a>(p: &'a mut Project, id: &str, number: Number) -> Result<(Channel<'a>, Clip)> {
    let (channel, c) = number_mut(p, id, number)?;
    if channel.0.is_empty() {
        return Err(Error::invalid(format!(
            "{id} has no {} keyframes",
            number.name()
        )));
    }
    Ok((channel, c))
}

pub fn set(
    p: &mut Project,
    ids: &[String],
    param: KeyParam,
    pick: &Pick,
    change: &KeyChange,
) -> Result<()> {
    picture_only(p, ids, param)?;
    let position = matches!(
        picture_param(param),
        Some(PictureValue::Position | PictureValue::PositionX | PictureValue::PositionY)
    );
    if change.smooth && !position {
        return Err(Error::invalid(SMOOTH_POSITION));
    }
    if param.is_speed() {
        let shaped = change.value.is_some()
            || change.by.is_some()
            || change.in_handle.is_some()
            || change.out_handle.is_some();
        return match change.ease.filter(|_| !shaped) {
            Some(e) => super::speed::ease_keyframes(p, ids, pick, e),
            None => Err(Error::usage(SPEED_SET)),
        };
    }
    if let Some(v) = picture_param(param) {
        return set_picture(p, ids, (v, param.on_text()), pick, change);
    }
    let number = Number::of(param);
    let value = number_value(param, number, change.value)?
        .map(|v| number.checked_point(v))
        .transpose()?;
    let by = number_value(param, number, change.by)?;
    if by.is_some_and(|b| !b[0].is_finite() || !b[1].is_finite()) {
        return Err(Error::invalid(match number {
            Number::Volume => "`by` needs a number of dB",
            Number::Pan | Number::Center(_) | Number::Effect(_) | Number::Title(_) => {
                "`by` needs a number"
            }
        }));
    }
    if value.is_some() && by.is_some() {
        return Err(Error::usage("give `value` or `by`, not both"));
    }
    let handles = change.in_handle.is_some() || change.out_handle.is_some();
    if change.ease.is_some() && handles {
        return Err(Error::usage("give `ease` or handles, not both"));
    }
    let in_handle = change
        .in_handle
        .map(|h| h.map(|h| checked_handle(h, true)).transpose())
        .transpose()?;
    let out_handle = change
        .out_handle
        .map(|h| h.map(|h| checked_handle(h, false)).transpose())
        .transpose()?;
    for id in ids {
        let ((keys, y), c) = keyed_number(p, id, number)?;
        let chosen = picked_as(&c, keys, pick, &number.name())?;
        let tilted = change.tilt && y.is_none() && change.ease.is_some_and(|e| !e.is_linear());
        if let Some(y) = y {
            for (_, n) in keys
                .iter()
                .zip(y.iter_mut())
                .filter(|(k, _)| chosen.contains(&k.frame))
            {
                if let Some(v) = value {
                    *n = v[1];
                }
                if let Some(by) = by {
                    *n = number.limited(&c, *n + by[1]);
                }
            }
        }
        reshape(keys, |marked| {
            for entry in marked.iter_mut().filter(|(k, _)| chosen.contains(&k.frame)) {
                if let Some(v) = value {
                    entry.0.value = v[0];
                }
                if let Some(by) = by {
                    entry.0.value = number.limited(&c, entry.0.value + by[0]);
                }
                if let Some(e) = change.ease {
                    eased(entry, e);
                }
                if let Some(h) = in_handle {
                    (entry.0.in_handle, entry.1) = (h, None);
                }
                if let Some(h) = out_handle {
                    (entry.0.out_handle, entry.1) = (h, None);
                }
            }
        });
        if tilted {
            for i in 0..keys.len() {
                if chosen.contains(&keys[i].frame) {
                    tilt(keys, i);
                }
            }
        }
    }
    settled(p, ids, number)
}

pub fn shift(
    p: &mut Project,
    ids: &[String],
    param: KeyParam,
    pick: &Pick,
    by: Option<i64>,
    to: Option<i64>,
) -> Result<()> {
    picture_only(p, ids, param)?;
    if param.is_speed() {
        return Err(Error::invalid("speed keyframes don't move"));
    }
    if let Some(v) = picture_param(param) {
        return shift_picture(p, ids, (v, param.on_text()), pick, by, to);
    }
    let number = Number::of(param);
    shift_number(p, ids, number, pick, by, to)?;
    settled(p, ids, number)
}

fn shift_number(
    p: &mut Project,
    ids: &[String],
    number: Number,
    pick: &Pick,
    by: Option<i64>,
    to: Option<i64>,
) -> Result<()> {
    if by.is_some() == to.is_some() {
        return Err(Error::usage("give `by` or `to`"));
    }
    for id in ids {
        let ((keys, y), c) = keyed_number(p, id, number)?;
        let chosen = picked_as(&c, keys, pick, &number.name())?;
        if to.is_some() && chosen.len() != 1 {
            return Err(Error::usage(format!(
                "`to` moves one keyframe; {id} has {} chosen",
                chosen.len()
            )));
        }
        let moved = |f: i64| match (by, to) {
            (Some(k), _) => c.key_at(c.key_time(f) + k as f64).round() as i64,
            (_, Some(t)) => c.content_at(t),
            _ => f,
        };
        let mut taken: HashSet<i64> = keys
            .iter()
            .map(|k| k.frame)
            .filter(|f| !chosen.contains(f))
            .collect();
        for f in &chosen {
            if !taken.insert(moved(*f)) {
                return Err(Error::invalid(format!(
                    "{id} already has a {} keyframe on source frame {}",
                    number.name(),
                    moved(*f)
                )));
            }
        }
        let follow: Option<Vec<(i64, f64)>> = y.as_deref().map(|y| {
            keys.iter()
                .zip(y)
                .map(|(k, n)| match chosen.contains(&k.frame) {
                    true => (moved(k.frame), *n),
                    false => (k.frame, *n),
                })
                .collect()
        });
        let was = keys.clone();
        reshape(keys, |marked| {
            for (k, _) in marked.iter_mut().filter(|(k, _)| chosen.contains(&k.frame)) {
                k.frame = moved(k.frame);
            }
        });
        crate::keyframes::keep_repeats(&was, keys, |f| {
            Some(if chosen.contains(&f) { moved(f) } else { f })
        });
        if let (Some(y), Some(follow)) = (y, follow) {
            *y = ys_after(keys, &follow);
        }
    }
    Ok(())
}

pub fn remove(p: &mut Project, ids: &[String], param: KeyParam, pick: &Pick) -> Result<()> {
    picture_only(p, ids, param)?;
    if param.is_speed() {
        return super::speed::remove_keyframes(p, ids, pick);
    }
    if let Some(v) = picture_param(param) {
        return remove_picture(p, ids, (v, param.on_text()), pick);
    }
    let number = Number::of(param);
    remove_number(p, ids, number, pick)?;
    settled(p, ids, number)
}

fn remove_number(p: &mut Project, ids: &[String], number: Number, pick: &Pick) -> Result<()> {
    for id in ids {
        let ((keys, y), c) = keyed_number(p, id, number)?;
        let chosen = picked_as(&c, keys, pick, &number.name())?;
        let follow: Option<Vec<(i64, f64)>> = y.as_deref().map(|y| {
            keys.iter()
                .map(|k| k.frame)
                .zip(y.iter().copied())
                .collect()
        });
        let was = keys.clone();
        reshape(keys, |marked| {
            marked.retain(|(k, _)| !chosen.contains(&k.frame));
        });
        crate::keyframes::keep_repeats(&was, keys, |f| (!chosen.contains(&f)).then_some(f));
        if let (Some(y), Some(follow)) = (y, follow) {
            *y = ys_after(keys, &follow);
        }
    }
    Ok(())
}

pub fn list(p: &Project, ids: Option<&[String]>) -> Result<Value> {
    let mut clips = Vec::new();
    let named: Option<HashSet<&String>> = ids.map(|ids| ids.iter().collect());
    let wants = |id: &String| named.as_ref().is_none_or(|ids| ids.contains(id));
    for t in &p.tracks {
        for c in t.every_clip() {
            let wanted = wants(&c.id);
            if !wanted {
                continue;
            }
            let mut numbers = vec![
                (json!("volume"), Number::Volume),
                (json!("pan"), Number::Pan),
                (json!("center_x"), Number::Center(Axis::X)),
                (json!("center_y"), Number::Center(Axis::Y)),
            ];
            numbers.extend(effect_params(c).map(|q| (json!(q), Number::Effect(q))));
            numbers.extend(style_params(c).map(|(param, v)| (json!(param), Number::Title(v))));
            for (param, number) in numbers {
                let held = number.keys(c);
                if held.is_empty() {
                    continue;
                }
                let ys = number.ys(c);
                let keys: Vec<Value> = held
                    .iter()
                    .enumerate()
                    .map(|(i, k)| {
                        let at = c.key_time(k.frame).round() as i64;
                        let value = match number.pair() {
                            true => json!([k.value, ys.get(i).copied().unwrap_or(0.0)]),
                            false => json!(k.value),
                        };
                        let mut v = json!({
                            "frame": k.frame,
                            "at": at,
                            "at_tc": p.timecode(at),
                            "value": value,
                            "ease": ease_of(held, i),
                        });
                        if let Some(h) = k.in_handle {
                            v["in"] = json!(h);
                        }
                        if let Some(h) = k.out_handle {
                            v["out"] = json!(h);
                        }
                        shown_shape(&mut v, k);
                        v
                    })
                    .collect();
                clips.push(
                    json!({ "clip": c.id, "track": t.id, "param": param, "keyframes": keys }),
                );
            }
            if let Some(speed) = c.speed.as_ref().filter(|s| s.sections.len() > 1) {
                let keys: Vec<Value> = speed
                    .sections
                    .iter()
                    .skip(1)
                    .map(|s| {
                        let at = c.key_time(s.at).round() as i64;
                        let mut v = json!({
                            "frame": s.at,
                            "at": at,
                            "at_tc": p.timecode(at),
                            "value": s.speed,
                        });
                        if s.ease.is_some() {
                            v["ease"] = json!(Ease::EaseInOut);
                        }
                        v
                    })
                    .collect();
                clips.push(
                    json!({ "clip": c.id, "track": t.id, "param": "speed", "keyframes": keys }),
                );
            }
            if let Some(title) = &c.title {
                let lower = title.upper.is_some().then_some(LowerThirdLine::Lower);
                let text = (&PictureValue::ALL[..], text_names(lower));
                let rows = listed_values(p, c, &t.id, &title.as_picture(), text);
                clips.extend(rows);
                if title.upper.is_some() {
                    let picture = title.upper_view().as_picture();
                    let upper = (
                        &PictureValue::ALL[..],
                        text_names(Some(LowerThirdLine::Upper)),
                    );
                    clips.extend(listed_values(p, c, &t.id, &picture, upper));
                }
            }
            if let Some(picture) = &c.picture {
                let names = (&PictureValue::TRACKS[..], clip_names);
                clips.extend(listed_values(p, c, &t.id, picture, names));
            }
        }
    }
    for t in &p.subtitles {
        for q in &t.cues {
            if wants(&q.id)
                && let Some(picture) = &q.picture
            {
                let names = (&PictureValue::TRACKS[..], clip_names);
                clips.extend(listed_values(p, &q.as_clip(), &t.id, picture, names));
            }
        }
    }
    if let Some(ids) = ids {
        for id in ids {
            holder(p, id)?;
        }
    }
    Ok(json!({ "clips": clips }))
}

type Named = (Value, bool);

fn clip_names(v: PictureValue) -> Option<Named> {
    Some((json!(v.name()), false))
}

fn text_names(line: Option<LowerThirdLine>) -> impl Fn(PictureValue) -> Option<Named> {
    move |v| {
        let param = KeyParam::of_text(v)?;
        Some((json!(line.map_or(param, |l| param.for_line(l))), true))
    }
}

pub fn on_line<T>(
    p: &mut Project,
    ids: &[String],
    param: KeyParam,
    work: impl FnOnce(&mut Project, KeyParam) -> Result<T>,
) -> Result<T> {
    let (value, line) = param.on_line();
    super::titles::on_line(p, ids, line, |p| work(p, value))
}

fn of_line(c: &Clip, line: Option<LowerThirdLine>) -> Clip {
    let mut c = c.clone();
    if line == Some(LowerThirdLine::Upper)
        && let Some(t) = c.title.as_mut()
    {
        t.swap_lines();
    }
    c
}

fn listed_values(
    p: &Project,
    c: &Clip,
    track: &str,
    picture: &Picture,
    (values, named): (&[PictureValue], impl Fn(PictureValue) -> Option<Named>),
) -> Vec<Value> {
    values
        .iter()
        .copied()
        .filter(|v| picture.has_keys(*v))
        .filter_map(|v| Some((v, named(v)?)))
        .map(|(v, (param, text))| {
            json!({
                "clip": c.id,
                "track": track,
                "param": param,
                "keyframes": listed(p, c, picture, (v, text)),
            })
        })
        .collect()
}

fn holder(p: &Project, id: &str) -> Result<Clip> {
    p.key_holder(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))
}

fn picture_only(p: &Project, ids: &[String], param: KeyParam) -> Result<()> {
    match (
        picture_param(param),
        ids.iter().find(|id| p.cue(id).is_some()),
    ) {
        (None, Some(id)) => Err(Error::invalid(format!(
            "{id} is a subtitle, which has no {} keyframes",
            param_name(param)
        ))),
        _ => Ok(()),
    }
}

fn keys_of(c: &Clip, param: KeyParam) -> Cow<'_, [Keyframe]> {
    match (param, picture_param(param)) {
        (KeyParam::Speed | KeyParam::RetimeFrame, _) => Cow::Borrowed(&[]),
        (_, Some(v)) if param.on_text() => {
            Cow::Borrowed(c.title.as_ref().map_or(&[], |t| t.keys_of(v)))
        }
        (_, Some(v)) => (c.picture.as_ref()).map_or(Cow::Borrowed(&[]), |p| p.keys_of(v)),
        (_, None) => Cow::Borrowed(Number::of(param).keys(c)),
    }
}

fn param_name(param: KeyParam) -> String {
    match param {
        KeyParam::Pan => "pan".to_string(),
        KeyParam::Speed => "speed".to_string(),
        KeyParam::RetimeFrame => "retime_frame".to_string(),
        KeyParam::CenterX => "center_x".to_string(),
        KeyParam::CenterY => "center_y".to_string(),
        KeyParam::Effect(q) => q.value.name(),
        styled if styled.style_value().is_some() => styled
            .style_value()
            .map_or_else(String::new, EffectValue::name),
        text if text.on_text() => {
            picture_param(text).map_or(String::new(), |v| format!("text_{}", v.name()))
        }
        _ => picture_param(param)
            .map_or("volume", PictureValue::name)
            .to_string(),
    }
}

fn style_params(c: &Clip) -> impl Iterator<Item = (KeyParam, EffectValue)> + '_ {
    c.title
        .iter()
        .flat_map(|t| t.keys.iter().filter(|k| !k.keys.is_empty()))
        .filter_map(|k| Some((KeyParam::of_style(k.value)?, k.value)))
}

fn effect_params(c: &Clip) -> impl Iterator<Item = EffectParam> + '_ {
    c.picture
        .iter()
        .flat_map(|x| x.effects.iter().enumerate())
        .flat_map(|(effect, e)| {
            e.keys.iter().map(move |k| EffectParam {
                effect,
                value: k.value,
            })
        })
}

pub type ChosenKeys = (KeyParam, Vec<i64>);

fn listed_params(c: &Clip) -> Vec<KeyParam> {
    let apart = c.title.as_ref().is_some_and(|t| t.upper.is_some());
    let plain = KeyParam::ALL.into_iter().filter(move |&param| {
        if param.on_line().1.is_some() {
            return apart;
        }
        !apart || param.for_line(LowerThirdLine::Lower) == param
    });
    plain
        .chain(effect_params(c).map(KeyParam::Effect))
        .collect()
}

pub fn chosen(p: &Project, id: &str, picks: Option<&[KeyPicks]>) -> Result<Vec<ChosenKeys>> {
    let whole = &holder(p, id)?;
    let wanted: Vec<(KeyParam, Option<Vec<i64>>)> = match picks {
        Some(picks) => picks
            .iter()
            .map(|k| (k.param, k.frames.as_ref().map(|f| f.to_vec())))
            .collect(),
        None => listed_params(whole)
            .into_iter()
            .filter(|&param| {
                let (value, line) = param.on_line();
                !keys_of(&of_line(whole, line), value).is_empty()
            })
            .map(|param| (param, None))
            .collect(),
    };
    let mut out: Vec<ChosenKeys> = Vec::new();
    for (param, frames) in wanted {
        if param.is_speed() {
            return Err(Error::invalid("speed keyframes don't copy"));
        }
        let (value, line) = param.on_line();
        let c = &of_line(whole, line);
        let keys = keys_of(c, value);
        if keys.is_empty() {
            return Err(Error::invalid(format!(
                "{id} has no {} keyframes",
                param_name(value).replace('_', " ")
            )));
        }
        let pick = Pick { frames, at: None };
        let mut taken: Vec<i64> = match picture_param(value) {
            Some(v) => picked_name(c, &keys, &pick, (v, value.on_text()))?,
            None => picked_as(c, &keys, &pick, &Number::of(value).name())?,
        }
        .into_iter()
        .collect();
        taken.sort_unstable();
        match out.iter_mut().find(|(q, _)| *q == param) {
            Some((_, have)) => {
                have.extend(taken);
                have.sort_unstable();
                have.dedup();
            }
            None => out.push((param, taken)),
        }
    }
    if out.is_empty() {
        return Err(Error::invalid(format!("{id} has no keyframes")));
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Step(Option<KeyStep>),
    Repeat(Option<KeyRepeat>),
}

impl Shape {
    fn apply(self, keys: &mut [Keyframe], chosen: &HashSet<i64>) {
        match self {
            Self::Step(s) => crate::keyframes::step_keys(keys, chosen, s),
            Self::Repeat(r) => crate::keyframes::repeat_keys(keys, chosen, r),
        }
    }
}

pub fn takes_shape(param: KeyParam) -> bool {
    !matches!(
        param.on_line().0,
        KeyParam::Anchor | KeyParam::TextPosition | KeyParam::Speed | KeyParam::RetimeFrame
    )
}

pub fn shape(p: &mut Project, id: &str, picks: &[ChosenKeys], shape: Shape) -> Result<()> {
    let ids = [id.to_string()];
    for (param, frames) in picks {
        let chosen: HashSet<i64> = frames.iter().copied().collect();
        on_line(p, &ids, *param, |p, param| {
            shape_one(p, id, param, &chosen, shape)
        })?;
    }
    Ok(())
}

fn shape_one(
    p: &mut Project,
    id: &str,
    param: KeyParam,
    chosen: &HashSet<i64>,
    shape: Shape,
) -> Result<()> {
    if let Some(v) = picture_param(param) {
        let held = (v, param.on_text());
        if !takes_shape(param) {
            return Err(Error::invalid(format!(
                "{id}'s {} keyframes take no step or loop",
                named(held)
            )));
        }
        let (mut picture, _) = owned_picture(p, id, held)?;
        picture.shape_keys(v, |keys| shape.apply(keys, chosen));
        return save(p, id, held.1, &picture);
    }
    let number = Number::of(param);
    let ((keys, _), _) = keyed_number(p, id, number)?;
    shape.apply(keys, chosen);
    Ok(())
}

pub fn copy(p: &Project, id: &str, picks: &[ChosenKeys]) -> Result<Copied<Vec<CopiedKey>>> {
    Ok(Copied::new(taken(p, id, picks)?, p.fps()))
}

fn taken(p: &Project, id: &str, picks: &[ChosenKeys]) -> Result<Vec<CopiedKey>> {
    let whole = &holder(p, id)?;
    let mut rows = Vec::new();
    for (param, frames) in picks {
        let (plain, line) = param.on_line();
        let c = &of_line(whole, line);
        let held = picture_param(plain).and_then(|_| picture_of(c, plain.on_text()));
        let keys = keys_of(c, plain);
        for (i, k) in keys
            .iter()
            .enumerate()
            .filter(|(_, k)| frames.contains(&k.frame))
        {
            let value = match (picture_param(plain), &held) {
                (Some(v), Some(picture)) if v.pair() => {
                    KeyValue::Pair(picture.key_value(v, k.frame).unwrap_or([k.value, 0.0]))
                }
                (None, _) if Number::of(plain).pair() => KeyValue::Pair([
                    k.value,
                    Number::of(plain).ys(c).get(i).copied().unwrap_or(0.0),
                ]),
                _ => KeyValue::Scalar(k.value),
            };
            let at = c.key_time(k.frame).round() as i64;
            let bent = c
                .title
                .as_ref()
                .filter(|_| plain == KeyParam::TextPosition)
                .and_then(|t| t.handles_at(k.frame));
            rows.push((
                at,
                CopiedKey {
                    param: *param,
                    kind: match plain {
                        KeyParam::Effect(q) => effect_of(c, q).map(Effect::kind),
                        _ => None,
                    },
                    offset: 0,
                    value,
                    ease: ease_of(&keys, i).filter(|_| bent.is_none()),
                    in_handle: k.in_handle,
                    out_handle: k.out_handle,
                    in_point: bent.and_then(|h| h.in_handle),
                    out_point: bent.and_then(|h| h.out_handle),
                },
            ));
        }
    }
    let first = rows.iter().map(|(at, _)| *at).min().unwrap_or(0);
    rows.sort_by_key(|(at, k)| (*at, k.param));
    Ok(rows
        .into_iter()
        .map(|(at, k)| CopiedKey {
            offset: at - first,
            ..k
        })
        .collect())
}

pub fn reverse(p: &mut Project, id: &str, picks: &[ChosenKeys]) -> Result<Vec<Value>> {
    let whole = holder(p, id)?;
    let Some(at) = first_time(&whole, picks) else {
        return Err(Error::invalid(format!("{id} has no keyframes")));
    };
    let copied = taken(p, id, picks)?;
    let ids = [id.to_string()];
    for (param, frames) in picks {
        let pick = Pick {
            frames: Some(frames.clone()),
            at: None,
        };
        on_line(p, &ids, *param, |p, param| remove(p, &ids, param, &pick))?;
    }
    let span = copied.iter().map(|k| k.offset).max().unwrap_or(0);
    let flip = |h: Option<Handle>| {
        h.map(|h| Handle {
            frames: -h.frames,
            ..h
        })
    };
    let reversed: Vec<CopiedKey> = copied
        .iter()
        .map(|k| CopiedKey {
            offset: span - k.offset,
            ease: k.ease.map(Ease::backward),
            in_handle: flip(k.out_handle),
            out_handle: flip(k.in_handle),
            in_point: k.out_point,
            out_point: k.in_point,
            ..*k
        })
        .collect();
    put(p, &ids, at, &reversed)
}

fn first_time(whole: &Clip, picks: &[ChosenKeys]) -> Option<i64> {
    picks
        .iter()
        .flat_map(|(param, frames)| {
            let c = of_line(whole, param.on_line().1);
            frames
                .iter()
                .map(|f| c.key_time(*f).round() as i64)
                .collect::<Vec<_>>()
        })
        .min()
}

pub fn skew_point(skew: &KeySkew, t: f64, val: f64) -> [f64; 2] {
    let tw = skew.from_t[1] - skew.from_t[0];
    let vh = skew.from_v[1] - skew.from_v[0];
    let u = (t - skew.from_t[0]) / tw;
    let v = (val - skew.from_v[0]) / vh;
    let [tl, tr, bl, br] = skew.corners;
    let w_tl = (1.0 - u) * v;
    let w_tr = u * v;
    let w_bl = (1.0 - u) * (1.0 - v);
    let w_br = u * (1.0 - v);
    [
        w_tl * tl[0] + w_tr * tr[0] + w_bl * bl[0] + w_br * br[0],
        w_tl * tl[1] + w_tr * tr[1] + w_bl * bl[1] + w_br * br[1],
    ]
}

pub fn skew_handle(
    skew: &KeySkew,
    t: f64,
    val: f64,
    h: Handle,
    out: bool,
    keep_value: bool,
) -> Handle {
    let tw = skew.from_t[1] - skew.from_t[0];
    let vh = skew.from_v[1] - skew.from_v[0];
    let u = (t - skew.from_t[0]) / tw;
    let v = (val - skew.from_v[0]) / vh;
    let [tl, tr, bl, br] = skew.corners;
    let dpt_du = v * (tr[0] - tl[0]) + (1.0 - v) * (br[0] - bl[0]);
    let dpv_du = v * (tr[1] - tl[1]) + (1.0 - v) * (br[1] - bl[1]);
    let dpt_dv = (1.0 - u) * (tl[0] - bl[0]) + u * (tr[0] - br[0]);
    let dpv_dv = (1.0 - u) * (tl[1] - bl[1]) + u * (tr[1] - br[1]);
    let du = h.frames / tw;
    let dv = h.value / vh;
    let frames = dpt_du * du + dpt_dv * dv;
    Handle {
        frames: if out {
            frames.max(0.0)
        } else {
            frames.min(0.0)
        },
        value: if keep_value {
            h.value
        } else {
            dpv_du * du + dpv_dv * dv
        },
    }
}

fn valid_skew(skew: &KeySkew) -> Result<()> {
    let all = [
        skew.from_t[0],
        skew.from_t[1],
        skew.from_v[0],
        skew.from_v[1],
        skew.corners[0][0],
        skew.corners[0][1],
        skew.corners[1][0],
        skew.corners[1][1],
        skew.corners[2][0],
        skew.corners[2][1],
        skew.corners[3][0],
        skew.corners[3][1],
    ];
    if all.iter().any(|n| !n.is_finite()) {
        return Err(Error::invalid("a skew needs finite numbers"));
    }
    if skew.from_t[1] <= skew.from_t[0] || skew.from_v[1] <= skew.from_v[0] {
        return Err(Error::invalid(
            "a skew needs `from_t` and `from_v` with end more than start",
        ));
    }
    let plain = [
        [skew.from_t[0], skew.from_v[1]],
        [skew.from_t[1], skew.from_v[1]],
        [skew.from_t[0], skew.from_v[0]],
        [skew.from_t[1], skew.from_v[0]],
    ];
    if skew
        .corners
        .iter()
        .zip(&plain)
        .all(|(a, b)| (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12)
    {
        return Err(Error::usage("give `skew` corners different from the box"));
    }
    Ok(())
}

fn skew_keys(p: &mut Project, id: &str, picks: &[ChosenKeys], skew: KeySkew) -> Result<Vec<Value>> {
    valid_skew(&skew)?;
    let whole = holder(p, id)?;
    let Some(first) = first_time(&whole, picks) else {
        return Err(Error::invalid(format!("{id} has no keyframes")));
    };
    let copied = taken(p, id, picks)?;
    let far = (i64::MAX / 4) as f64;
    let mapped = copied
        .iter()
        .map(|k| {
            let t = (first + k.offset) as f64;
            let val = match k.value {
                KeyValue::Scalar(n) => n,
                KeyValue::Pair([x, _]) => x,
            };
            let [nt, nv] = skew_point(&skew, t, val);
            let rt = nt.round();
            match rt.abs() <= far {
                true => Ok((rt as i64, nv, t, val)),
                false => Err(Error::invalid("the skew moves a keyframe too far")),
            }
        })
        .collect::<Result<Vec<(i64, f64, f64, f64)>>>()?;
    for (i, k) in copied.iter().enumerate() {
        if copied[..i]
            .iter()
            .zip(&mapped)
            .any(|(o, (t, ..))| o.param == k.param && *t == mapped[i].0)
        {
            return Err(Error::invalid(
                "two keyframes of a value would land on one frame",
            ));
        }
    }
    let Some(low) = mapped.iter().map(|(t, ..)| *t).min() else {
        return Err(Error::invalid(format!("{id} has no keyframes")));
    };
    let mut skewed = Vec::new();
    for (k, &(t, nv, old_t, old_v)) in copied.iter().zip(&mapped) {
        let plain = k.param.on_line().0;
        let pair = matches!(k.value, KeyValue::Pair(_));
        let v = match k.value {
            KeyValue::Scalar(_) => KeyValue::Scalar(match picture_param(plain) {
                Some(pv) => {
                    let (low, high) = value_limits(pv);
                    nv.clamp(low, high)
                }
                None => Number::of(plain).limited(&of_line(&whole, k.param.on_line().1), nv),
            }),
            KeyValue::Pair(v) => KeyValue::Pair(v),
        };
        skewed.push(CopiedKey {
            offset: t - low,
            value: v,
            in_handle: k
                .in_handle
                .map(|h| skew_handle(&skew, old_t, old_v, h, false, pair)),
            out_handle: k
                .out_handle
                .map(|h| skew_handle(&skew, old_t, old_v, h, true, pair)),
            ..*k
        });
    }
    let ids = [id.to_string()];
    for (param, frames) in picks {
        let pick = Pick {
            frames: Some(frames.clone()),
            at: None,
        };
        on_line(p, &ids, *param, |p, param| remove(p, &ids, param, &pick))?;
    }
    put(p, &ids, low, &skewed)
}

pub fn scale(
    p: &mut Project,
    id: &str,
    picks: &[ChosenKeys],
    time: Option<KeyScale>,
    value: Option<KeyScale>,
    skew: Option<KeySkew>,
) -> Result<Vec<Value>> {
    if let Some(skew) = skew {
        if time.is_some() || value.is_some() {
            return Err(Error::usage("give `skew` without `time` or `value`"));
        }
        return skew_keys(p, id, picks, skew);
    }
    if [time, value]
        .into_iter()
        .flatten()
        .any(|s| !s.about.is_finite() || !s.by.is_finite() || s.by <= 0.0)
    {
        return Err(Error::invalid(
            "a scale needs a number `about` and a `by` more than 0",
        ));
    }
    if [time, value].into_iter().flatten().all(|s| s.by == 1.0) {
        return Err(Error::usage(
            "give `time` or `value` with a `by` other than 1",
        ));
    }
    let whole = holder(p, id)?;
    let Some(first) = first_time(&whole, picks) else {
        return Err(Error::invalid(format!("{id} has no keyframes")));
    };
    let copied = taken(p, id, picks)?;
    let far = (i64::MAX / 4) as f64;
    let moved = copied
        .iter()
        .map(|k| {
            let t = (first + k.offset) as f64;
            let t = time.map_or(t, |s| s.about + (t - s.about) * s.by).round();
            match t.abs() <= far {
                true => Ok(t as i64),
                false => Err(Error::invalid("the scale moves a keyframe too far")),
            }
        })
        .collect::<Result<Vec<i64>>>()?;
    for (i, k) in copied.iter().enumerate() {
        if copied[..i]
            .iter()
            .zip(&moved)
            .any(|(o, t)| o.param == k.param && *t == moved[i])
        {
            return Err(Error::invalid(
                "two keyframes of a value would land on one frame",
            ));
        }
    }
    let Some(low) = moved.iter().copied().min() else {
        return Err(Error::invalid(format!("{id} has no keyframes")));
    };
    let (tx, vx) = (time.map_or(1.0, |s| s.by), value.map_or(1.0, |s| s.by));
    let stretch = |h: Option<Handle>| {
        h.map(|h| Handle {
            frames: h.frames * tx,
            value: h.value * vx,
        })
    };
    let mut scaled = Vec::new();
    for (k, t) in copied.iter().zip(&moved) {
        let plain = k.param.on_line().0;
        let v = match (value, k.value) {
            (None, v) => v,
            (Some(s), KeyValue::Scalar(n)) => {
                let n = s.about + (n - s.about) * s.by;
                KeyValue::Scalar(match picture_param(plain) {
                    Some(pv) => {
                        let (low, high) = value_limits(pv);
                        n.clamp(low, high)
                    }
                    None => Number::of(plain).limited(&of_line(&whole, k.param.on_line().1), n),
                })
            }
            (Some(_), KeyValue::Pair(_)) => {
                return Err(Error::invalid(
                    "a value with two numbers takes no `value` scale",
                ));
            }
        };
        scaled.push(CopiedKey {
            offset: t - low,
            value: v,
            in_handle: stretch(k.in_handle),
            out_handle: stretch(k.out_handle),
            ..*k
        });
    }
    let ids = [id.to_string()];
    for (param, frames) in picks {
        let pick = Pick {
            frames: Some(frames.clone()),
            at: None,
        };
        on_line(p, &ids, *param, |p, param| remove(p, &ids, param, &pick))?;
    }
    put(p, &ids, low, &scaled)
}

fn pastes_on_its_kind(c: &Clip, id: &str, k: &CopiedKey) -> Result<()> {
    let (KeyParam::Effect(q), Some(kind)) = (k.param.on_line().0, k.kind) else {
        return Ok(());
    };
    match effect_of(c, q) {
        Some(e) if e.kind() != kind => Err(Error::invalid(format!(
            "{id}'s effect {} is not the kind of the copied keyframe",
            q.effect
        ))),
        _ => Ok(()),
    }
}

pub fn paste(
    p: &mut Project,
    ids: &[String],
    at: i64,
    copied: &Copied<Vec<CopiedKey>>,
) -> Result<Vec<Value>> {
    let keys = copied.onto(p, None);
    put(p, ids, at, &keys)
}

fn put(p: &mut Project, ids: &[String], at: i64, keys: &[CopiedKey]) -> Result<Vec<Value>> {
    let Some(first) = keys.iter().map(|k| k.offset).min() else {
        return Err(Error::usage("keyframes.paste needs keyframes"));
    };
    let mut starts = Vec::new();
    for id in ids {
        starts.push(holder(p, id)?.start);
    }
    let Some(earliest) = starts.iter().copied().min() else {
        return Err(Error::usage("keyframes.paste needs clips"));
    };
    for (id, k) in ids.iter().flat_map(|id| keys.iter().map(move |k| (id, k))) {
        pastes_on_its_kind(&holder(p, id)?, id, k)?;
    }
    let mut out = Vec::new();
    for (id, start) in ids.iter().zip(starts) {
        let one = std::slice::from_ref(id);
        let mut placed = Vec::new();
        let thirds = title_mut(p, id).is_some_and(|t| t.kind == TitleKind::LowerThird);
        for k in keys {
            let t = start + at - earliest + k.offset - first;
            let param = if thirds { k.param } else { k.param.on_line().0 };
            let added = on_line(p, one, param, |p, param| {
                add(p, one, param, t, Some(k.value), None)
            })?;
            for (_, frame) in added {
                placed.push((*k, frame));
            }
        }
        for (k, frame) in placed {
            let pick = Pick {
                frames: Some(vec![frame]),
                at: None,
            };
            let change = match k.ease {
                Some(e) => KeyChange {
                    ease: Some(e),
                    ..KeyChange::default()
                },
                None => KeyChange {
                    in_handle: Some(k.in_handle),
                    out_handle: Some(k.out_handle),
                    ..KeyChange::default()
                },
            };
            let param = if thirds { k.param } else { k.param.on_line().0 };
            on_line(p, one, param, |p, param| {
                set(p, one, param, &pick, &change)?;
                if param == KeyParam::TextPosition
                    && let Some(t) = title_mut(p, id).filter(|t| !t.moves())
                {
                    t.put_handles(frame, k.in_point, k.out_point);
                }
                Ok(())
            })?;
            out.push(json!({ "clip": id, "param": k.param, "value": k.value, "frame": frame }));
        }
    }
    Ok(out)
}

fn picture_param(param: KeyParam) -> Option<PictureValue> {
    match param {
        KeyParam::Volume | KeyParam::Pan | KeyParam::CenterX | KeyParam::CenterY => None,
        KeyParam::Position
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition => Some(PictureValue::Position),
        KeyParam::Zoom | KeyParam::TextZoom | KeyParam::UpperZoom | KeyParam::LowerZoom => {
            Some(PictureValue::Zoom)
        }
        KeyParam::PositionX => Some(PictureValue::PositionX),
        KeyParam::PositionY => Some(PictureValue::PositionY),
        KeyParam::ZoomX => Some(PictureValue::ZoomX),
        KeyParam::ZoomY => Some(PictureValue::ZoomY),
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation => Some(PictureValue::Rotation),
        KeyParam::Anchor => Some(PictureValue::Anchor),
        KeyParam::Pitch => Some(PictureValue::Pitch),
        KeyParam::Yaw => Some(PictureValue::Yaw),
        KeyParam::CropLeft => Some(PictureValue::CropLeft),
        KeyParam::CropRight => Some(PictureValue::CropRight),
        KeyParam::CropTop => Some(PictureValue::CropTop),
        KeyParam::CropBottom => Some(PictureValue::CropBottom),
        KeyParam::CropSoftness => Some(PictureValue::CropSoftness),
        KeyParam::Distortion => Some(PictureValue::Distortion),
        KeyParam::Opacity => Some(PictureValue::Opacity),
        KeyParam::Speed
        | KeyParam::RetimeFrame
        | KeyParam::Effect(_)
        | KeyParam::ShadowOffset
        | KeyParam::ShadowBlur
        | KeyParam::ShadowOpacity
        | KeyParam::BackgroundOutlineWidth
        | KeyParam::BackgroundWidth
        | KeyParam::BackgroundHeight
        | KeyParam::BackgroundCornerRadius
        | KeyParam::BackgroundCenter
        | KeyParam::BackgroundOpacity
        | KeyParam::TextSize
        | KeyParam::TextTracking
        | KeyParam::TextLineSpacing
        | KeyParam::TextOutlineSize => None,
    }
}

fn numbers(v: PictureValue, value: KeyValue) -> Result<[f64; 2]> {
    match (v.pair(), value) {
        (true, KeyValue::Pair(n)) => Ok(n),
        (true, KeyValue::Scalar(n)) if v == PictureValue::Zoom => Ok([n, n]),
        (false, KeyValue::Scalar(n)) => Ok([n, 0.0]),
        (true, KeyValue::Scalar(_)) => Err(Error::usage(format!("{} is x and y", v.name()))),
        (false, KeyValue::Pair(_)) => Err(Error::usage(format!("{} is one number", v.name()))),
    }
}

type Held = (PictureValue, bool);

fn named((v, text): Held) -> String {
    match text {
        true => format!("text {}", v.name()),
        false => v.name().replace('_', " "),
    }
}

fn holds(p: &Project, id: &str, text: bool) -> bool {
    match text {
        true => p.clip(id).is_some_and(|c| c.title.is_some()),
        false => p.cue(id).is_some() || p.clip(id).is_some_and(super::picture::has_picture),
    }
}

fn picture_of(c: &Clip, text: bool) -> Option<Picture> {
    match text {
        true => c.title.as_ref().map(Title::as_picture),
        false => c.picture.as_deref().cloned(),
    }
}

fn owned_picture(p: &Project, id: &str, (v, text): Held) -> Result<(Picture, Clip)> {
    if let Some(q) = p.cue(id) {
        if v == PictureValue::Anchor || text {
            return Err(Error::invalid(format!(
                "{id} is a subtitle, which has no {} keyframes",
                named((v, text))
            )));
        }
        return Ok((
            q.picture.as_deref().cloned().unwrap_or_default(),
            q.as_clip(),
        ));
    }
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    if text {
        let Some(t) = c.title.as_ref() else {
            return Err(Error::invalid(format!("{id} is not a title")));
        };
        if !t.takes_keys(v) {
            return Err(Error::invalid(format!(
                "{id} ({}) has no {} keyframes",
                if t.moves() { "scroll" } else { "title" },
                named((v, text))
            )));
        }
        return Ok((t.as_picture(), c.clone()));
    }
    if !super::picture::has_picture(c) {
        return Err(Error::invalid(format!("{id} has no picture")));
    }
    Ok((
        c.picture.as_deref().cloned().unwrap_or_default(),
        Clip {
            picture: None,
            ..c.clone()
        },
    ))
}

fn title_mut<'a>(p: &'a mut Project, id: &str) -> Option<&'a mut Title> {
    let (ti, ci) = p.find_clip(id)?;
    p.tracks.content_mut(ti, ci).title.as_mut()
}

fn bends(c: &Clip, (v, text): Held) -> bool {
    text && v == PictureValue::Position && c.title.as_ref().is_some_and(|t| !t.moves())
}

fn ease_path(p: &mut Project, id: &str, frames: impl IntoIterator<Item = i64>, ease: Ease) {
    if let Some(t) = title_mut(p, id) {
        for frame in frames {
            t.ease_position(frame, ease);
        }
    }
}

fn save(p: &mut Project, id: &str, text: bool, picture: &Picture) -> Result<()> {
    let at = locate(p, id);
    if at.is_err()
        && let Some((ti, ci)) = p.find_cue(id)
    {
        super::subtitles::unlocked(p, ti)?;
        p.subtitles[ti].cues[ci].picture = super::picture::checked(picture)?;
        return Ok(());
    }
    let (ti, ci) = at?;
    let mut c = p.tracks.clip_mut(ti, ci);
    let Some(mut t) = c.title.clone().filter(|_| text) else {
        c.picture = super::picture::checked(picture)?;
        return Ok(());
    };
    t.take_picture(picture);
    c.title = Some(super::titles::checked(&t)?);
    Ok(())
}

fn add_picture(
    p: &mut Project,
    ids: &[String],
    (v, text): Held,
    at: i64,
    value: Option<KeyValue>,
    ease: Option<Ease>,
) -> Result<Vec<(String, i64)>> {
    if v == PictureValue::Anchor && ease.is_some_and(|e| !e.is_linear()) {
        return Err(Error::invalid(ANCHOR_LINEAR));
    }
    let value = value.map(|n| numbers(v, n)).transpose()?;
    let targets: Vec<String> = ids
        .iter()
        .filter(|id| holds(p, id, text))
        .cloned()
        .collect();
    if targets.is_empty() {
        for id in ids {
            locate(p, id)?;
        }
        return Err(Error::invalid(format!(
            "no clip of {} {}",
            ids.join(", "),
            if text { "is a title" } else { "has a picture" }
        )));
    }
    let mut added = Vec::new();
    for id in &targets {
        let (mut picture, c) = owned_picture(p, id, (v, text))?;
        let frame = c.content_at(at);
        let n = value.unwrap_or_else(|| match (v, c.title.as_ref().filter(|_| text)) {
            (PictureValue::Position, Some(t)) => t.place_at(frame as f64),
            _ => picture.channel_at(v, frame as f64),
        });
        picture.put_channel(v, frame, n);
        let path = bends(&c, (v, text));
        if let Some(e) = ease.filter(|_| !path) {
            picture.mark_ease(v, frame, e);
        }
        save(p, id, text, &picture)?;
        if let Some(e) = ease.filter(|_| path) {
            ease_path(p, id, [frame], e);
        }
        added.push((id.clone(), frame));
    }
    Ok(added)
}

fn set_picture(
    p: &mut Project,
    ids: &[String],
    (v, text): Held,
    pick: &Pick,
    change: &KeyChange,
) -> Result<()> {
    let value = change.value.map(|n| numbers(v, n)).transpose()?;
    let by = change.by.map(|n| numbers(v, n)).transpose()?;
    if by
        .as_ref()
        .is_some_and(|b| b.iter().any(|n| !n.is_finite()))
    {
        return Err(Error::invalid("`by` needs finite numbers"));
    }
    if value.is_some() && by.is_some() {
        return Err(Error::usage("give `value` or `by`, not both"));
    }
    let handles = change.in_handle.is_some() || change.out_handle.is_some();
    if change.ease.is_some() && handles {
        return Err(Error::usage("give `ease` or handles, not both"));
    }
    if change.smooth && (change.ease.is_some() || handles) {
        return Err(Error::usage("give `smooth`, `ease` or handles, only one"));
    }
    if change.smooth && text {
        return Err(Error::invalid(SMOOTH_POSITION));
    }
    let curved = change.ease.is_some_and(|e| !e.is_linear())
        || change.in_handle.flatten().is_some()
        || change.out_handle.flatten().is_some();
    if v == PictureValue::Anchor && curved {
        return Err(Error::invalid(ANCHOR_LINEAR));
    }
    let in_handle = change
        .in_handle
        .map(|h| h.map(|h| checked_handle(h, true)).transpose())
        .transpose()?;
    let out_handle = change
        .out_handle
        .map(|h| h.map(|h| checked_handle(h, false)).transpose())
        .transpose()?;
    for id in ids {
        let (mut picture, c) = owned_picture(p, id, (v, text))?;
        if !picture.has_keys(v) {
            return Err(Error::invalid(format!(
                "{id} has no {} keyframes",
                named((v, text))
            )));
        }
        let chosen = picked_name(&c, &picture.keys_of(v), pick, (v, text))?;
        let path = bends(&c, (v, text));
        for frame in &chosen {
            let mut next =
                value.unwrap_or_else(|| picture.key_value(v, *frame).unwrap_or([0.0, 0.0]));
            if let Some(by) = by {
                next = [next[0] + by[0], next[1] + by[1]];
            }
            if value.is_some() || by.is_some() {
                picture.put_channel(v, *frame, next);
            }
            if let Some(e) = change.ease.filter(|_| !path) {
                picture.mark_ease(v, *frame, e);
                if change.tilt && !e.is_linear() {
                    picture.tilt_ease(v, *frame);
                }
            }
            if let Some(h) = in_handle {
                picture.set_handle(v, *frame, true, h);
            }
            if let Some(h) = out_handle {
                picture.set_handle(v, *frame, false, h);
            }
            if change.smooth {
                picture.smooth_mark(v, *frame);
            }
        }
        save(p, id, text, &picture)?;
        if let Some(e) = change.ease.filter(|_| path) {
            ease_path(p, id, chosen, e);
        }
    }
    Ok(())
}

fn shift_picture(
    p: &mut Project,
    ids: &[String],
    (v, text): Held,
    pick: &Pick,
    by: Option<i64>,
    to: Option<i64>,
) -> Result<()> {
    if by.is_some() == to.is_some() {
        return Err(Error::usage("give `by` or `to`"));
    }
    for id in ids {
        let (mut picture, c) = owned_picture(p, id, (v, text))?;
        if !picture.has_keys(v) {
            return Err(Error::invalid(format!(
                "{id} has no {} keyframes",
                named((v, text))
            )));
        }
        let chosen = picked_name(&c, &picture.keys_of(v), pick, (v, text))?;
        if to.is_some() && chosen.len() != 1 {
            return Err(Error::usage(format!(
                "`to` moves one keyframe; {id} has {} chosen",
                chosen.len()
            )));
        }
        let moved = |f: i64| match (by, to) {
            (Some(k), _) => c.key_at(c.key_time(f) + k as f64).round() as i64,
            (_, Some(t)) => c.content_at(t),
            _ => f,
        };
        let mut taken: HashSet<i64> = picture
            .keys_of(v)
            .iter()
            .map(|k| k.frame)
            .filter(|f| !chosen.contains(f))
            .collect();
        for f in &chosen {
            if !taken.insert(moved(*f)) {
                return Err(Error::invalid(format!(
                    "{id} already has a {} keyframe on source frame {}",
                    named((v, text)),
                    moved(*f)
                )));
            }
        }
        picture.move_chosen(v, &chosen, moved);
        if text
            && v == PictureValue::Position
            && let Some(t) = title_mut(p, id)
        {
            t.move_handles(|f| if chosen.contains(&f) { moved(f) } else { f });
        }
        save(p, id, text, &picture)?;
    }
    Ok(())
}

fn remove_picture(p: &mut Project, ids: &[String], (v, text): Held, pick: &Pick) -> Result<()> {
    for id in ids {
        let (mut picture, c) = owned_picture(p, id, (v, text))?;
        if !picture.has_keys(v) {
            return Err(Error::invalid(format!(
                "{id} has no {} keyframes",
                named((v, text))
            )));
        }
        let chosen = picked_name(&c, &picture.keys_of(v), pick, (v, text))?;
        picture.drop_chosen(v, &chosen);
        save(p, id, text, &picture)?;
    }
    Ok(())
}

fn picked_name(c: &Clip, keys: &[Keyframe], pick: &Pick, held: Held) -> Result<HashSet<i64>> {
    picked_as(c, keys, pick, &named(held))
}

fn shown_shape(row: &mut Value, k: &Keyframe) {
    if let Some(s) = k.step {
        row["step"] = json!(s);
    }
    if let Some(r) = k.repeat {
        row["repeat"] = json!(r);
    }
}

fn listed(p: &Project, c: &Clip, picture: &Picture, (v, text): Held) -> Vec<Value> {
    let keys = picture.keys_of(v);
    keys.iter()
        .enumerate()
        .map(|(i, k)| {
            let at = c.key_time(k.frame).round() as i64;
            let value = picture.key_value(v, k.frame).unwrap_or([k.value, 0.0]);
            let mut row = json!({
                "frame": k.frame,
                "at": at,
                "at_tc": p.timecode(at),
                "value": if v.pair() { json!(value) } else { json!(value[0]) },
                "ease": ease_of(&keys, i),
            });
            if let Some(h) = k.in_handle {
                row["in"] = json!(h);
            }
            if let Some(h) = k.out_handle {
                row["out"] = json!(h);
            }
            shown_shape(&mut row, k);
            let path = c
                .title
                .as_ref()
                .filter(|_| text && v == PictureValue::Position);
            if let Some(t) = path
                && let Some(h) = t.handles_at(k.frame)
            {
                row["ease"] = json!(t.position_ease(k.frame));
                row["in"] = json!(h.in_handle);
                row["out"] = json!(h.out_handle);
            }
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::effect_keys::Keyed;
    use crate::keyframes::PictureValue;
    use crate::model::{Effect, EffectValue};
    use crate::test_support::Fixture;
    use serde_json::json;

    fn req(method: &str, params: serde_json::Value) -> serde_json::Value {
        json!({ "method": method, "params": params })
    }

    #[test]
    fn linear_zoom_through_keyframes_add_is_a_quarter_at_frame_15() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": "zoom", "at": 0, "value": 0.1}),
        ));
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": "zoom", "at": 30, "value": 0.4}),
        ));
        let picture = f
            .editor
            .project()
            .clip("c1")
            .and_then(|c| c.picture.clone())
            .unwrap_or_default();
        assert_eq!(picture.scale_at(15.0), [0.25, 0.25]);
        assert!(picture.has_keys(PictureValue::Zoom));
    }

    fn blurred() -> Fixture {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "effects.add",
            json!({"clips": "c1", "kind": "gaussian_blur"}),
        ));
        f
    }

    fn strength() -> serde_json::Value {
        json!({"effect": 0, "value": "strength"})
    }

    fn effect(f: &Fixture) -> Effect {
        f.editor
            .project()
            .clip("c1")
            .and_then(|c| c.picture.clone())
            .map(|p| p.effects[0].clone())
            .expect("an effect")
    }

    #[test]
    fn keyframes_add_keys_an_effect_value() {
        let mut f = blurred();
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": strength(), "at": 10, "value": 0.7}),
        ));
        assert_eq!(effect(&f).value_at(EffectValue::Strength, 10.0), 0.7);
    }

    #[test]
    fn a_keyframe_out_of_range_is_refused() {
        let mut f = blurred();
        let got = f.err(req(
            "keyframes.add",
            json!({"clips": "c1", "param": strength(), "at": 10, "value": 7.0}),
        ));
        assert!(got.message.contains("from 0 to 1"), "{}", got.message);
    }

    #[test]
    fn keyframes_add_refuses_a_value_of_another_kind() {
        let mut f = blurred();
        let got = f.err(req(
            "keyframes.add",
            json!({"clips": "c1", "param": {"effect": 0, "value": "gamma"}, "at": 10}),
        ));
        assert!(got.message.contains("that value"), "{}", got.message);
    }

    #[test]
    fn removing_the_last_key_leaves_no_list() {
        let mut f = blurred();
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": strength(), "at": 10}),
        ));
        f.ok(req(
            "keyframes.remove",
            json!({"clips": "c1", "param": strength()}),
        ));
        assert_eq!(effect(&f).keys, vec![]);
    }

    #[test]
    fn effects_set_at_puts_a_key_and_keeps_the_plain_value() {
        let mut f = blurred();
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": strength(), "at": 10, "value": 0.2}),
        ));
        f.ok(req(
            "effects.set",
            json!({"clip": "c1", "effect": 0, "at": 20, "strength": 0.9}),
        ));
        let e = effect(&f);
        assert_eq!(
            (
                e.value_at(EffectValue::Strength, 20.0),
                e.plain(EffectValue::Strength)
            ),
            (0.9, 0.4)
        );
    }

    #[test]
    fn effects_set_of_a_keyed_value_needs_at() {
        let mut f = blurred();
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": strength(), "at": 10}),
        ));
        let got = f.err(req(
            "effects.set",
            json!({"clip": "c1", "effect": 0, "strength": 0.9}),
        ));
        assert!(got.message.contains("give `at`"), "{}", got.message);
    }

    #[test]
    fn effects_key_keys_each_value_of_the_effect() {
        let mut f = blurred();
        f.ok(req(
            "effects.key",
            json!({"clip": "c1", "effect": 0, "at": 10}),
        ));
        assert_eq!(effect(&f).keys.len(), 11);
    }

    #[test]
    fn effects_set_keys_only_the_number_that_changes() {
        let mut f = blurred();
        f.ok(req(
            "effects.key",
            json!({"clip": "c1", "effect": 0, "at": 0}),
        ));
        f.ok(req(
            "effects.set",
            json!({"clip": "c1", "effect": 0, "at": 10, "horizontal_channels": [0.5, 1.0, 1.0, 1.0]}),
        ));
        assert_eq!(effect(&f).keys_of(EffectValue::HorizontalGreen).len(), 1);
    }

    #[test]
    fn a_retime_keeps_an_effect_key_at_its_place_in_the_clip() {
        let mut f = blurred();
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": strength(), "at": 10}),
        ));
        let old = f.editor.project().clip("c1").expect("a clip").clone();
        let mut new = old.clone();
        new.source_in = 30;
        let mut e = effect(&f);
        e.renumber(&crate::renumber::Moved::between(&old, &new));
        assert_eq!(e.keys_of(EffectValue::Strength)[0].frame, 40);
    }

    #[test]
    fn keyframes_paste_refuses_an_effect_of_another_kind() {
        let mut f = blurred();
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": {"effect": 0, "value": "blend"}, "at": 10}),
        ));
        let copied = f.ok(req("keyframes.copy", json!({"clip": "c1"}))).result;
        f.ok(req("effects.add", json!({"clips": "c1", "kind": "glow"})));
        f.ok(req(
            "effects.move",
            json!({"clip": "c1", "effect": 1, "to": 0}),
        ));
        let got = f.err(req(
            "keyframes.paste",
            json!({"clips": "c1", "at": 40, "keyframes": copied["keyframes"]}),
        ));
        assert!(got.message.contains("kind"), "{}", got.message);
    }

    #[test]
    fn effects_key_on_a_keyed_frame_removes_its_keys() {
        let mut f = blurred();
        let key = json!({"clip": "c1", "effect": 0, "at": 10});
        f.ok(req("effects.key", key.clone()));
        f.ok(req("effects.key", key));
        assert_eq!(effect(&f).keys, vec![]);
    }

    #[test]
    fn effects_key_with_an_ease_needs_a_key_there() {
        let mut f = blurred();
        let got = f.err(req(
            "effects.key",
            json!({"clip": "c1", "effect": 0, "at": 10, "ease": "ease_in"}),
        ));
        assert!(got.message.contains("no keyframes"), "{}", got.message);
    }

    #[test]
    fn a_list_names_the_effect_and_its_value() {
        let mut f = blurred();
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": strength(), "at": 10}),
        ));
        let got = f.ok(req("keyframes.list", json!({"clips": "c1"}))).result;
        assert_eq!(got["clips"][0]["param"], strength());
    }

    #[test]
    fn a_copied_effect_key_pastes_later() {
        let mut f = blurred();
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": strength(), "at": 10, "value": 0.7}),
        ));
        let copied = f.ok(req("keyframes.copy", json!({"clip": "c1"}))).result;
        f.ok(req(
            "keyframes.paste",
            json!({"clips": "c1", "at": 40, "keyframes": copied["keyframes"]}),
        ));
        assert_eq!(effect(&f).value_at(EffectValue::Strength, 40.0), 0.7);
    }

    #[test]
    fn a_reset_removes_the_keys() {
        let mut f = blurred();
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": strength(), "at": 10}),
        ));
        f.ok(req("effects.reset", json!({"clip": "c1", "effect": 0})));
        assert_eq!(effect(&f).keys, vec![]);
    }

    #[test]
    fn pan_keyframes_add_and_interpolate() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c2", "param": "pan", "at": 0, "value": -50.0}),
        ));
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c2", "param": "pan", "at": 20, "value": 50.0}),
        ));
        let clip = f.editor.project().clip("c2").expect("a clip");
        assert_eq!(clip.pan_at(10.0), Some(0.0));
    }

    #[test]
    fn pan_keyframes_set_changes_value() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c2", "param": "pan", "at": 20, "value": 50.0}),
        ));
        f.ok(req(
            "keyframes.set",
            json!({"clips": "c2", "param": "pan", "at": 20, "by": 25.0}),
        ));
        let listed = f.ok(req("keyframes.list", json!({"clips": "c2"}))).result;
        assert_eq!(listed["clips"][0]["param"], "pan");
        assert_eq!(listed["clips"][0]["keyframes"][0]["value"], 75.0);
    }

    #[test]
    fn pan_keyframes_move_shifts_frame() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c2", "param": "pan", "at": 20, "value": 50.0}),
        ));
        f.ok(req(
            "keyframes.move",
            json!({"clips": "c2", "param": "pan", "frames": 20, "to": 30}),
        ));
        let listed = f.ok(req("keyframes.list", json!({"clips": "c2"}))).result;
        assert_eq!(listed["clips"][0]["keyframes"][0]["at"], 30);
    }

    #[test]
    fn pan_keyframes_copy_and_paste() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c2", "param": "pan", "at": 0, "value": -50.0}),
        ));
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c2", "param": "pan", "at": 20, "value": 50.0}),
        ));
        let copied = f.ok(req("keyframes.copy", json!({"clip": "c2"}))).result;
        f.ok(req(
            "keyframes.paste",
            json!({"clips": "c2", "at": 40, "keyframes": copied["keyframes"]}),
        ));
        let clip = f.editor.project().clip("c2").expect("a clip");
        assert_eq!(
            (clip.pan_at(40.0), clip.pan_at(60.0)),
            (Some(-50.0), Some(50.0))
        );
    }

    #[test]
    fn pan_keyframes_set_adds_ease_handle() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": "pan", "at": 0, "value": -50.0}),
        ));
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": "pan", "at": 20, "value": 50.0}),
        ));
        f.ok(req(
            "keyframes.set",
            json!({"clips": "c1", "param": "pan", "at": 0, "ease": "ease_out"}),
        ));
        let a = f
            .editor
            .project()
            .clip("c2")
            .unwrap()
            .audio
            .as_ref()
            .unwrap();
        assert!(a.pan_keys[0].out_handle.is_some());
    }

    #[test]
    fn pan_keyframes_remove_clears_all_keys() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": "pan", "at": 0, "value": -50.0}),
        ));
        f.ok(req(
            "keyframes.remove",
            json!({"clips": "c1", "param": "pan"}),
        ));
        assert!(
            f.editor
                .project()
                .clip("c2")
                .and_then(|c| c.audio.as_ref())
                .is_some_and(|a| a.pan_keys.is_empty())
        );
    }

    #[test]
    fn a_pan_keyframe_past_the_edge_goes_to_the_edge() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c2", "param": "pan", "at": 0, "value": 120.0}),
        ));
        let clip = f.editor.project().clip("c2").expect("a clip");
        assert_eq!(clip.pan_at(0.0), Some(100.0));
    }

    #[test]
    fn clip_set_pan_on_keyed_clip_needs_at() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
        ));
        let err = f.err(req("clip.set", json!({"clips": "c1", "pan": 50.0})));
        assert!(err.message.contains("give `at`"), "{}", err.message);
    }

    #[test]
    fn clip_set_pan_with_at_adds_keyframe_without_overwriting_pan() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req("clip.set", json!({"clips": "c1", "pan": -20.0})));
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "param": "pan", "at": 0, "value": -100.0}),
        ));
        f.ok(req(
            "clip.set",
            json!({"clips": "c1", "pan": 100.0, "at": 20}),
        ));
        let c = f.editor.project().clip("c2").expect("a clip");
        let a = c.audio.as_ref().expect("audio");
        assert_eq!((a.pan, c.pan_at(10.0)), (-20.0, Some(0.0)));
    }

    #[test]
    fn clip_set_gain_db_with_at_places_keyframe_on_content_frame() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        f.ok(req(
            "edit.change_speed",
            json!({"clips": "c1", "speed": 2.0}),
        ));
        f.ok(req(
            "keyframes.add",
            json!({"clips": "c1", "at": 0, "value": 0.0}),
        ));
        f.ok(req(
            "clip.set",
            json!({"clips": "c1", "gain_db": -6.0, "at": 10}),
        ));
        let keys = &f
            .editor
            .project()
            .clip("c2")
            .unwrap()
            .audio
            .as_ref()
            .unwrap()
            .gain_keys;
        assert_eq!((keys[1].frame, keys[1].value), (10, -6.0));
    }

    #[test]
    fn scale_skew_bilinearly_maps_keys_and_handles_and_rejects_collisions() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 100);
        for (at, value) in [(10, 0.0), (20, 0.5), (30, 1.0)] {
            f.ok(req(
                "keyframes.add",
                json!({"clips": "c1", "param": "opacity", "at": at, "value": value}),
            ));
        }
        f.ok(req(
            "keyframes.set",
            json!({"clips": "c1", "param": "opacity", "at": 20, "out": {"frames": 4.0, "value": 0.2}}),
        ));
        f.ok(req(
            "keyframes.scale",
            json!({
                "clip": "c1",
                "keys": [{"param": "opacity", "frames": [10, 20, 30]}],
                "skew": {
                    "from_t": [10.0, 30.0],
                    "from_v": [0.0, 1.0],
                    "corners": [[10.0, 1.0], [50.0, 0.6], [10.0, 0.0], [30.0, 0.0]]
                }
            }),
        ));
        let keys = &f
            .editor
            .project()
            .clip("c1")
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .opacity_keys;
        assert_eq!(keys.len(), 3);
        assert_eq!((keys[0].frame, keys[1].frame, keys[2].frame), (10, 25, 50));
        assert!((keys[0].value - 0.0).abs() < 1e-6);
        assert!((keys[1].value - 0.4).abs() < 1e-6);
        assert!((keys[2].value - 0.6).abs() < 1e-6);
        let out = keys[1].out_handle.unwrap();
        assert!((out.frames - 8.0).abs() < 1e-6);
        assert!((out.value - 0.12).abs() < 1e-6);
        let err = f.err(req(
            "keyframes.scale",
            json!({
                "clip": "c1",
                "keys": [{"param": "opacity", "frames": [10, 25, 50]}],
                "skew": {
                    "from_t": [10.0, 50.0],
                    "from_v": [0.0, 1.0],
                    "corners": [[10.0, 1.0], [10.0, 1.0], [10.0, 0.0], [10.0, 0.0]]
                }
            }),
        ));
        assert!(err.message.contains("one frame"), "{}", err.message);
    }
}
