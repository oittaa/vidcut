use std::borrow::Cow;
use std::collections::HashSet;
use vidcut_project::model::{AnyTrackId, SheetId};

use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    KeyHandleJson, KeyPicks, KeyScale, KeyframesClipRow, KeyframesListAnswer, ListedKeyframe,
    PlacedKeyframe, TrackNames,
};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::fader::{GAIN, PAN};
use vidcut_project::generators::{Axis, CENTER, checked_center};
use vidcut_project::keyframes::{
    PictureValue, checked, checked_handle, clamped_pan, ease_mark, ease_of, put_pair, reshape,
    tilt, value_limits,
};
use vidcut_project::lookup;
use vidcut_project::lookup::keyframes::{skew_handle, skew_point, takes_shape};
use vidcut_project::lookup::locate;
use vidcut_project::model::{
    Clip, ClipAudio, ClipId, ClipSource, Copied, CopiedKey, CueId, Ease, Effect, EffectParam,
    EffectValue, Generator, Gradient, Handle, Inside, KeyHolder, KeyOwner, KeyParam, KeyRepeat,
    KeySkew, KeyStep, KeyValue, Keyframe, LowerThirdLine, Picture, Project, SubtitleTrack, Timed,
    Title, TitleKind,
};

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
    sheet_id: &SheetId,
    ids: &[ClipId],
    at: Option<i64>,
    name: &str,
    has: impl Fn(&ClipAudio) -> bool,
) -> Result<()> {
    let clips: Vec<Timed<&Clip>> = ids.iter().filter_map(|&id| p.clip(sheet_id, id)).collect();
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

pub(crate) fn check_keyed_gain(
    p: &Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    at: Option<i64>,
) -> Result<()> {
    check_keyed_audio(p, sheet_id, ids, at, "volume", ClipAudio::is_keyed)
}

pub(crate) fn check_keyed_pan(
    p: &Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    at: Option<i64>,
) -> Result<()> {
    check_keyed_audio(p, sheet_id, ids, at, "pan", ClipAudio::is_pan_keyed)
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

    fn takes(self, c: KeyOwner<'_>) -> bool {
        match self {
            Self::Volume | Self::Pan => c.audio().is_some(),
            Self::Center(_) => gradient(c).is_some(),
            Self::Effect(q) => effect_of(c, q).is_some_and(|e| e.takes(q.value)),
            Self::Title(v) => c.title().is_some_and(|t| t.takes(v)),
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

    fn ys(self, c: KeyOwner<'_>) -> &[f64] {
        match self {
            Self::Effect(q) => effect_of(c, q).map_or(&[], |e| e.y_of(q.value)),
            Self::Title(v) => c.title().map_or(&[], |t| t.y_of(v)),
            _ => &[],
        }
    }

    fn point_at(self, c: KeyOwner<'_>, frame: f64) -> [f64; 2] {
        match self {
            Self::Effect(q) => effect_of(c, q).map_or([0.0; 2], |e| e.point_at(q.value, frame)),
            Self::Title(v) => c.title().map_or([0.0; 2], |t| t.stepped_at(v, frame)),
            _ => [self.value_at(c, frame), 0.0],
        }
    }

    fn checked_point(self, [x, y]: [f64; 2]) -> Result<[f64; 2]> {
        let y = if self.pair() { self.checked(y)? } else { y };
        Ok([self.checked(x)?, y])
    }

    fn keys(self, c: KeyOwner<'_>) -> &[Keyframe] {
        match self {
            Self::Volume => c.audio().map_or(&[], |a| a.gain_keys.as_slice()),
            Self::Pan => c.audio().map_or(&[], |a| a.pan_keys.as_slice()),
            Self::Center(axis) => gradient(c).map_or(&[], |g| g.keys(axis)),
            Self::Effect(q) => effect_of(c, q).map_or(&[], |e| e.keys_of(q.value)),
            Self::Title(v) => c.title().map_or(&[], |t| Keyed::keys_of(t, v)),
        }
    }

    fn channel_mut(self, c: Inside<'_>) -> Option<Channel<'_>> {
        match self {
            Self::Volume => c.audio.as_mut().map(|a| (&mut a.gain_keys, None)),
            Self::Pan => c.audio.as_mut().map(|a| (&mut a.pan_keys, None)),
            Self::Center(axis) => match c.source {
                ClipSource::Generator(Generator::FourColorGradient(g)) => {
                    Some((g.keys_mut(axis), None))
                }
                _ => None,
            },
            Self::Effect(q) => c
                .picture
                .as_mut()?
                .effects
                .get_mut(q.effect)?
                .channel_mut(q.value),
            Self::Title(v) => match c.source {
                ClipSource::Title(t) => t.channel_mut(v),
                _ => None,
            },
        }
    }

    fn value_at(self, c: KeyOwner<'_>, frame: f64) -> f64 {
        match self {
            Self::Volume => c.audio().map_or(0.0, |a| a.db_at(frame)),
            Self::Pan => c.audio().map_or(0.0, |a| a.pan_at(frame)),
            Self::Center(axis) => gradient(c).map_or(0.0, |g| g.center_at(axis, frame)),
            Self::Effect(q) => effect_of(c, q).map_or(0.0, |e| e.value_at(q.value, frame)),
            Self::Title(v) => c.title().map_or(0.0, |t| t.stepped_at(v, frame)[0]),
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

    fn limited(self, c: KeyOwner<'_>, value: f64) -> f64 {
        let (low, high) = match self {
            Self::Volume => (*GAIN.start(), *GAIN.end()),
            Self::Pan => (*PAN.start(), *PAN.end()),
            Self::Center(_) => (*CENTER.start(), *CENTER.end()),
            Self::Effect(q) => effect_of(c, q)
                .and_then(|e| e.range_of(q.value))
                .unwrap_or((value, value)),
            Self::Title(v) => c
                .title()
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

fn effect_of(c: KeyOwner<'_>, q: EffectParam) -> Option<&Effect> {
    c.picture()?.effects.get(q.effect)
}

fn settled(p: &mut Project, sheet_id: &SheetId, ids: &[KeyHolder], number: Number) -> Result<()> {
    if let Number::Title(_) = number {
        for id in ids {
            let (ti, ci) = located(p, sheet_id, id)?;
            if let Some(t) = p.tracks_mut(sheet_id).clip_mut(ti, ci).title_mut() {
                *t = vidcut_project::lookup::titles::checked(t)?;
            }
        }
        return Ok(());
    }
    let Number::Effect(q) = number else {
        return Ok(());
    };
    for id in ids {
        let (ti, ci) = located(p, sheet_id, id)?;
        let picture = p.tracks_mut(sheet_id).content_mut(ti, ci).picture.as_mut();
        if let Some(e) = picture.and_then(|x| x.effects.get_mut(q.effect)) {
            *e = vidcut_project::lookup::picture::effect_checked(e)?;
        }
    }
    Ok(())
}

fn gradient(c: KeyOwner<'_>) -> Option<&Gradient> {
    match c.generator() {
        Some(Generator::FourColorGradient(g)) => Some(g),
        _ => None,
    }
}

fn number_mut<'a>(
    p: &'a mut Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    number: Number,
) -> Result<(Channel<'a>, Timed)> {
    let (ti, ci) = located(p, sheet_id, id)?;
    let shape = p.tracks(sheet_id).at(ti).clips.at(ci).cloned();
    let channel = number
        .channel_mut(p.tracks_mut(sheet_id).content_mut(ti, ci))
        .ok_or_else(|| Error::invalid(format!("{id} {}", number.missing())))?;
    Ok((channel, shape))
}

pub fn add(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    param: KeyParam,
    at: i64,
    value: Option<KeyValue>,
    ease: Option<Ease>,
) -> Result<Vec<(KeyHolder, i64)>> {
    picture_only(p, sheet_id, ids, param)?;
    if param.is_speed() {
        if value.is_some() || ease.is_some() {
            return Err(Error::usage(SPEED_ADD));
        }
        let added = super::speed::add_keyframe(p, sheet_id, &clips(ids), at)?;
        return Ok(added
            .into_iter()
            .map(|(id, f)| (KeyHolder::Clip(id), f))
            .collect());
    }
    if let Some(v) = picture_param(param) {
        return add_picture(p, sheet_id, ids, (v, param.on_text()), at, value, ease);
    }
    let number = Number::of(param);
    let value = number_value(param, number, value)?;
    let added = add_number(p, sheet_id, ids, number, at, value, ease)?;
    settled(p, sheet_id, ids, number)?;
    Ok(added)
}

fn add_number(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    number: Number,
    at: i64,
    value: Option<[f64; 2]>,
    ease: Option<Ease>,
) -> Result<Vec<(KeyHolder, i64)>> {
    let value = value.map(|v| number.checked_point(v)).transpose()?;
    let takes = |c: Timed<&Clip>| number.takes(c.into());
    let targets: Vec<KeyHolder> = ids
        .iter()
        .filter(|id| {
            clip_id(id)
                .and_then(|id| p.clip(sheet_id, id))
                .is_some_and(takes)
        })
        .cloned()
        .collect();
    if targets.is_empty() {
        for id in ids {
            located(p, sheet_id, id)?;
        }
        return Err(Error::invalid(format!(
            "no clip of {} {}",
            ids.iter()
                .map(|id| format!("{id}"))
                .collect::<Vec<_>>()
                .join(", "),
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
            if let Some(t) = title_mut(p, sheet_id, id) {
                t.style.size = Some(t.text_fraction(height));
            }
        }
    }
    let mut added = Vec::new();
    for id in &targets {
        let ((keys, y), c) = number_mut(p, sheet_id, id, number)?;
        let frame = c.content_at(at);
        let point =
            value.unwrap_or_else(|| number.point_at(KeyOwner::Clip(c.view()), frame as f64));
        if let Some(y) = y {
            put_pair(keys, y, frame, point);
            if let Some(e) = ease {
                ease_mark(keys, frame, e);
            }
            added.push((*id, frame));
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
                            ..Keyframe::default()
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
        added.push((*id, frame));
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
    id: impl std::fmt::Display,
    c: KeyOwner<'_>,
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
                "{id} has no {name} keyframe on source frame {f}"
            )));
        }
        out.insert(f);
    }
    for &t in pick.at.iter().flatten() {
        let k = keys
            .iter()
            .find(|k| c.key_time(k.frame).round() as i64 == t)
            .ok_or_else(|| Error::not_found(format!("{id} has no {name} keyframe at frame {t}")))?;
        out.insert(k.frame);
    }
    Ok(out)
}

fn keyed_number<'a>(
    p: &'a mut Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    number: Number,
) -> Result<(Channel<'a>, Timed)> {
    let (channel, c) = number_mut(p, sheet_id, id, number)?;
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
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    param: KeyParam,
    pick: &Pick,
    change: &KeyChange,
) -> Result<()> {
    picture_only(p, sheet_id, ids, param)?;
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
            Some(e) => super::speed::ease_keyframes(p, sheet_id, &clips(ids), pick, e),
            None => Err(Error::usage(SPEED_SET)),
        };
    }
    if let Some(v) = picture_param(param) {
        return set_picture(p, sheet_id, ids, (v, param.on_text()), pick, change);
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
        let ((keys, y), c) = keyed_number(p, sheet_id, id, number)?;
        let chosen = picked_as(id, KeyOwner::Clip(c.view()), keys, pick, &number.name())?;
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
                    *n = number.limited(KeyOwner::Clip(c.view()), *n + by[1]);
                }
            }
        }
        reshape(keys, |marked| {
            for entry in marked.iter_mut().filter(|(k, _)| chosen.contains(&k.frame)) {
                if let Some(v) = value {
                    entry.0.value = v[0];
                }
                if let Some(by) = by {
                    entry.0.value = number.limited(KeyOwner::Clip(c.view()), entry.0.value + by[0]);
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
    settled(p, sheet_id, ids, number)
}

pub fn shift(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    param: KeyParam,
    pick: &Pick,
    by: Option<i64>,
    to: Option<i64>,
) -> Result<()> {
    picture_only(p, sheet_id, ids, param)?;
    if param.is_speed() {
        return Err(Error::invalid("speed keyframes don't move"));
    }
    if let Some(v) = picture_param(param) {
        return shift_picture(p, sheet_id, ids, (v, param.on_text()), pick, by, to);
    }
    let number = Number::of(param);
    shift_number(p, sheet_id, ids, number, pick, by, to)?;
    settled(p, sheet_id, ids, number)
}

fn shift_number(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    number: Number,
    pick: &Pick,
    by: Option<i64>,
    to: Option<i64>,
) -> Result<()> {
    if by.is_some() == to.is_some() {
        return Err(Error::usage("give `by` or `to`"));
    }
    for id in ids {
        let ((keys, y), c) = keyed_number(p, sheet_id, id, number)?;
        let chosen = picked_as(id, KeyOwner::Clip(c.view()), keys, pick, &number.name())?;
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
        vidcut_project::keyframes::keep_repeats(&was, keys, |f| {
            Some(if chosen.contains(&f) { moved(f) } else { f })
        });
        if let (Some(y), Some(follow)) = (y, follow) {
            *y = ys_after(keys, &follow);
        }
    }
    Ok(())
}

pub fn remove(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    param: KeyParam,
    pick: &Pick,
) -> Result<()> {
    picture_only(p, sheet_id, ids, param)?;
    if param.is_speed() {
        return super::speed::remove_keyframes(p, sheet_id, &clips(ids), pick);
    }
    if let Some(v) = picture_param(param) {
        return remove_picture(p, sheet_id, ids, (v, param.on_text()), pick);
    }
    let number = Number::of(param);
    remove_number(p, sheet_id, ids, number, pick)?;
    settled(p, sheet_id, ids, number)
}

fn remove_number(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    number: Number,
    pick: &Pick,
) -> Result<()> {
    for id in ids {
        let ((keys, y), c) = keyed_number(p, sheet_id, id, number)?;
        let chosen = picked_as(id, KeyOwner::Clip(c.view()), keys, pick, &number.name())?;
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
        vidcut_project::keyframes::keep_repeats(&was, keys, |f| {
            (!chosen.contains(&f)).then_some(f)
        });
        if let (Some(y), Some(follow)) = (y, follow) {
            *y = ys_after(keys, &follow);
        }
    }
    Ok(())
}

pub fn list(
    p: &Project,
    sheet_id: &SheetId,
    ids: Option<&[KeyHolder]>,
) -> Result<(KeyframesListAnswer, TrackNames)> {
    let mut clips = Vec::new();
    let mut names = TrackNames::default();
    let named: Option<HashSet<&KeyHolder>> = ids.map(|ids| ids.iter().collect());
    let wants = |id: &KeyHolder| named.as_ref().is_none_or(|ids| ids.contains(id));
    for t in p.tracks(sheet_id) {
        for c in t.every_clip() {
            let id = KeyHolder::Clip(c.id);
            let wanted = wants(&id);
            if !wanted {
                continue;
            }
            let mut numbers = vec![
                (KeyParam::Volume, Number::Volume),
                (KeyParam::Pan, Number::Pan),
                (KeyParam::CenterX, Number::Center(Axis::X)),
                (KeyParam::CenterY, Number::Center(Axis::Y)),
            ];
            numbers
                .extend(effect_params(c.into()).map(|q| (KeyParam::Effect(q), Number::Effect(q))));
            numbers.extend(style_params(c.into()).map(|(param, v)| (param, Number::Title(v))));
            for (param, number) in numbers {
                let held = number.keys(c.into());
                if held.is_empty() {
                    continue;
                }
                let ys = number.ys(c.into());
                let keys: Vec<ListedKeyframe> = held
                    .iter()
                    .enumerate()
                    .map(|(i, k)| {
                        let at = c.key_time(k.frame).round() as i64;
                        let value = match number.pair() {
                            true => KeyValue::Pair([k.value, ys.get(i).copied().unwrap_or(0.0)]),
                            false => KeyValue::Scalar(k.value),
                        };
                        ListedKeyframe {
                            frame: k.frame,
                            at,
                            at_tc: p.timecode(at),
                            value,
                            ease: Some(ease_of(held, i)),
                            in_handle: k.in_handle.map(|h| Some(KeyHandleJson::Curve(h))),
                            out_handle: k.out_handle.map(|h| Some(KeyHandleJson::Curve(h))),
                            step: k.step,
                            repeat: k.repeat,
                        }
                    })
                    .collect();
                names.tracks.insert(t.id, t.place());
                clips.push(KeyframesClipRow {
                    clip: id,
                    track: AnyTrackId::Track(t.id),
                    param,
                    keyframes: keys,
                });
            }
            if let Some(speed) = c.speed.as_ref().filter(|s| s.sections.len() > 1) {
                let keys: Vec<ListedKeyframe> = speed
                    .sections
                    .iter()
                    .skip(1)
                    .map(|s| {
                        let at = c.key_time(s.at).round() as i64;
                        ListedKeyframe {
                            frame: s.at,
                            at,
                            at_tc: p.timecode(at),
                            value: KeyValue::Scalar(s.speed),
                            ease: s.ease.map(|_| Some(Ease::EaseInOut)),
                            in_handle: None,
                            out_handle: None,
                            step: None,
                            repeat: None,
                        }
                    })
                    .collect();
                names.tracks.insert(t.id, t.place());
                clips.push(KeyframesClipRow {
                    clip: id,
                    track: AnyTrackId::Track(t.id),
                    param: KeyParam::Speed,
                    keyframes: keys,
                });
            }
            if let Some(title) = c.title() {
                let lower = title.upper.is_some().then_some(LowerThirdLine::Lower);
                let text = (&PictureValue::ALL[..], text_names(lower));
                let rows = listed_values(
                    p,
                    &id,
                    c.into(),
                    AnyTrackId::Track(t.id),
                    &title.as_picture(),
                    text,
                );
                if !rows.is_empty() {
                    names.tracks.insert(t.id, t.place());
                }
                clips.extend(rows);
                if title.upper.is_some() {
                    let picture = title.upper_view().as_picture();
                    let upper = (
                        &PictureValue::ALL[..],
                        text_names(Some(LowerThirdLine::Upper)),
                    );
                    let rows =
                        listed_values(p, &id, c.into(), AnyTrackId::Track(t.id), &picture, upper);
                    if !rows.is_empty() {
                        names.tracks.insert(t.id, t.place());
                    }
                    clips.extend(rows);
                }
            }
            if let Some(picture) = &c.picture {
                let names_fn = (&PictureValue::TRACKS[..], clip_names);
                let rows =
                    listed_values(p, &id, c.into(), AnyTrackId::Track(t.id), picture, names_fn);
                if !rows.is_empty() {
                    names.tracks.insert(t.id, t.place());
                }
                clips.extend(rows);
            }
        }
    }
    for (at, t) in p.subtitles(sheet_id).iter().enumerate() {
        for q in &t.cues {
            let id = KeyHolder::Cue(q.id);
            if wants(&id)
                && let Some(picture) = &q.picture
            {
                let names_fn = (&PictureValue::TRACKS[..], clip_names);
                let rows = listed_values(
                    p,
                    &id,
                    KeyOwner::Cue(q),
                    AnyTrackId::Subtitle(t.id),
                    picture,
                    names_fn,
                );
                if !rows.is_empty() {
                    names.subtitles.insert(t.id, SubtitleTrack::place(at));
                }
                clips.extend(rows);
            }
        }
    }
    if let Some(ids) = ids {
        for id in ids {
            holder(p, sheet_id, id)?;
        }
    }
    Ok((KeyframesListAnswer { clips }, names))
}

type Named = (KeyParam, bool);

fn clip_names(v: PictureValue) -> Option<Named> {
    let param = match v {
        PictureValue::Position => KeyParam::Position,
        PictureValue::Zoom => KeyParam::Zoom,
        PictureValue::PositionX => KeyParam::PositionX,
        PictureValue::PositionY => KeyParam::PositionY,
        PictureValue::ZoomX => KeyParam::ZoomX,
        PictureValue::ZoomY => KeyParam::ZoomY,
        PictureValue::Rotation => KeyParam::Rotation,
        PictureValue::Anchor => KeyParam::Anchor,
        PictureValue::Pitch => KeyParam::Pitch,
        PictureValue::Yaw => KeyParam::Yaw,
        PictureValue::CropLeft => KeyParam::CropLeft,
        PictureValue::CropRight => KeyParam::CropRight,
        PictureValue::CropTop => KeyParam::CropTop,
        PictureValue::CropBottom => KeyParam::CropBottom,
        PictureValue::CropSoftness => KeyParam::CropSoftness,
        PictureValue::Distortion => KeyParam::Distortion,
        PictureValue::Opacity => KeyParam::Opacity,
    };
    Some((param, false))
}

fn text_names(line: Option<LowerThirdLine>) -> impl Fn(PictureValue) -> Option<Named> {
    move |v| {
        let param = KeyParam::of_text(v)?;
        Some((line.map_or(param, |l| param.for_line(l)), true))
    }
}

pub fn on_line<T>(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    param: KeyParam,
    work: impl FnOnce(&mut Project, KeyParam) -> Result<T>,
) -> Result<T> {
    let (value, line) = param.on_line();
    super::titles::on_line(p, sheet_id, ids, line, |p| work(p, value))
}

struct OnLine<'a> {
    whole: KeyOwner<'a>,
    swapped: Option<Timed>,
}

impl OnLine<'_> {
    fn owner(&self) -> KeyOwner<'_> {
        (self.swapped.as_ref()).map_or(self.whole, |c| KeyOwner::Clip(c.view()))
    }
}

fn of_line(whole: KeyOwner<'_>, line: Option<LowerThirdLine>) -> OnLine<'_> {
    let swapped = whole
        .clip()
        .filter(|c| line == Some(LowerThirdLine::Upper) && c.title().is_some())
        .map(|c| {
            let mut c = Timed {
                start: whole.start(),
                clip: c.clone(),
            };
            if let Some(t) = c.title_mut() {
                t.swap_lines();
            }
            c
        });
    OnLine { whole, swapped }
}

fn listed_values(
    p: &Project,
    id: &KeyHolder,
    c: KeyOwner<'_>,
    track: AnyTrackId,
    picture: &Picture,
    (values, named): (&[PictureValue], impl Fn(PictureValue) -> Option<Named>),
) -> Vec<KeyframesClipRow> {
    values
        .iter()
        .copied()
        .filter(|v| picture.has_keys(*v))
        .filter_map(|v| Some((v, named(v)?)))
        .map(|(v, (param, text))| KeyframesClipRow {
            clip: *id,
            track,
            param,
            keyframes: listed(p, c, picture, (v, text)),
        })
        .collect()
}

fn holder<'a>(p: &'a Project, sheet_id: &SheetId, id: &KeyHolder) -> Result<KeyOwner<'a>> {
    p.key_holder(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))
}

fn clip_id(id: &KeyHolder) -> Option<ClipId> {
    match id {
        KeyHolder::Clip(id) => Some(*id),
        KeyHolder::Cue(_) => None,
    }
}

fn cue_id(id: &KeyHolder) -> Option<CueId> {
    match id {
        KeyHolder::Cue(id) => Some(*id),
        KeyHolder::Clip(_) => None,
    }
}

fn clips(ids: &[KeyHolder]) -> Vec<ClipId> {
    ids.iter().filter_map(clip_id).collect()
}

fn located(p: &Project, sheet_id: &SheetId, id: &KeyHolder) -> Result<(usize, usize)> {
    match clip_id(id) {
        Some(clip) => locate(p, sheet_id, clip),
        None => Err(Error::not_found(format!("no clip {id}"))),
    }
}

fn picture_only(p: &Project, sheet_id: &SheetId, ids: &[KeyHolder], param: KeyParam) -> Result<()> {
    match (
        picture_param(param),
        ids.iter()
            .find(|id| cue_id(id).is_some_and(|q| p.cue(sheet_id, q).is_some())),
    ) {
        (None, Some(id)) => Err(Error::invalid(format!(
            "{id} is a subtitle, which has no {} keyframes",
            param_name(param)
        ))),
        _ => Ok(()),
    }
}

fn keys_of(c: KeyOwner<'_>, param: KeyParam) -> Cow<'_, [Keyframe]> {
    match (param, picture_param(param)) {
        (KeyParam::Speed | KeyParam::RetimeFrame, _) => Cow::Borrowed(&[]),
        (_, Some(v)) if param.on_text() => Cow::Borrowed(c.title().map_or(&[], |t| t.keys_of(v))),
        (_, Some(v)) => c.picture().map_or(Cow::Borrowed(&[]), |p| p.keys_of(v)),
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

fn style_params(c: KeyOwner<'_>) -> impl Iterator<Item = (KeyParam, EffectValue)> + '_ {
    c.title()
        .into_iter()
        .flat_map(|t| t.keys.iter().filter(|k| !k.keys.is_empty()))
        .filter_map(|k| Some((KeyParam::of_style(k.value)?, k.value)))
}

fn effect_params(c: KeyOwner<'_>) -> impl Iterator<Item = EffectParam> + '_ {
    c.picture()
        .into_iter()
        .flat_map(|x| x.effects.iter().enumerate())
        .flat_map(|(effect, e)| {
            e.keys.iter().map(move |k| EffectParam {
                effect,
                value: k.value,
            })
        })
}

type ChosenKeys = (KeyParam, Vec<i64>);

fn listed_params(c: KeyOwner<'_>) -> Vec<KeyParam> {
    let apart = c.title().is_some_and(|t| t.upper.is_some());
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

pub fn chosen(
    p: &Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    picks: Option<&[KeyPicks]>,
) -> Result<Vec<ChosenKeys>> {
    let whole = holder(p, sheet_id, id)?;
    let wanted: Vec<(KeyParam, Option<Vec<i64>>)> = match picks {
        Some(picks) => picks
            .iter()
            .map(|k| (k.param, k.frames.as_ref().map(|f| f.to_vec())))
            .collect(),
        None => listed_params(whole)
            .into_iter()
            .filter(|&param| {
                let (value, line) = param.on_line();
                !keys_of(of_line(whole, line).owner(), value).is_empty()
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
        let lined = of_line(whole, line);
        let c = lined.owner();
        let keys = keys_of(c, value);
        if keys.is_empty() {
            return Err(Error::invalid(format!(
                "{id} has no {} keyframes",
                param_name(value).replace('_', " ")
            )));
        }
        let pick = Pick { frames, at: None };
        let mut taken: Vec<i64> = match picture_param(value) {
            Some(v) => picked_name(id, c, &keys, &pick, (v, value.on_text()))?,
            None => picked_as(id, c, &keys, &pick, &Number::of(value).name())?,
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
            Self::Step(s) => vidcut_project::keyframes::step_keys(keys, chosen, s),
            Self::Repeat(r) => vidcut_project::keyframes::repeat_keys(keys, chosen, r),
        }
    }
}

pub fn shape(
    p: &mut Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    picks: &[ChosenKeys],
    shape: Shape,
) -> Result<()> {
    let ids = std::slice::from_ref(id);
    for (param, frames) in picks {
        let chosen: HashSet<i64> = frames.iter().copied().collect();
        on_line(p, sheet_id, ids, *param, |p, param| {
            shape_one(p, sheet_id, id, param, &chosen, shape)
        })?;
    }
    Ok(())
}

fn shape_one(
    p: &mut Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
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
        let (mut picture, _) = owned_picture(p, sheet_id, id, held)?;
        picture.shape_keys(v, |keys| shape.apply(keys, chosen));
        return save(p, sheet_id, id, held.1, &picture);
    }
    let number = Number::of(param);
    let ((keys, _), _) = keyed_number(p, sheet_id, id, number)?;
    shape.apply(keys, chosen);
    Ok(())
}

pub fn copy(
    p: &Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    picks: &[ChosenKeys],
) -> Result<Copied<Vec<CopiedKey>>> {
    Ok(Copied::new(taken(p, sheet_id, id, picks)?, p.fps()))
}

fn taken(
    p: &Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    picks: &[ChosenKeys],
) -> Result<Vec<CopiedKey>> {
    let whole = holder(p, sheet_id, id)?;
    let mut rows = Vec::new();
    for (param, frames) in picks {
        let (plain, line) = param.on_line();
        let lined = of_line(whole, line);
        let c = lined.owner();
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
                .title()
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

pub fn reverse(
    p: &mut Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    picks: &[ChosenKeys],
) -> Result<Vec<PlacedKeyframe>> {
    let whole = holder(p, sheet_id, id)?;
    let Some(at) = first_time(whole, picks) else {
        return Err(Error::invalid(format!("{id} has no keyframes")));
    };
    let copied = taken(p, sheet_id, id, picks)?;
    let ids = std::slice::from_ref(id);
    for (param, frames) in picks {
        let pick = Pick {
            frames: Some(frames.clone()),
            at: None,
        };
        on_line(p, sheet_id, ids, *param, |p, param| {
            remove(p, sheet_id, ids, param, &pick)
        })?;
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
    put(p, sheet_id, ids, at, &reversed)
}

fn first_time(whole: KeyOwner<'_>, picks: &[ChosenKeys]) -> Option<i64> {
    picks
        .iter()
        .flat_map(|(param, frames)| {
            let lined = of_line(whole, param.on_line().1);
            let c = lined.owner();
            frames
                .iter()
                .map(|f| c.key_time(*f).round() as i64)
                .collect::<Vec<_>>()
        })
        .min()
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

fn skew_keys(
    p: &mut Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    picks: &[ChosenKeys],
    skew: KeySkew,
) -> Result<Vec<PlacedKeyframe>> {
    valid_skew(&skew)?;
    let whole = holder(p, sheet_id, id)?;
    let Some(first) = first_time(whole, picks) else {
        return Err(Error::invalid(format!("{id} has no keyframes")));
    };
    let copied = taken(p, sheet_id, id, picks)?;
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
                None => Number::of(plain).limited(of_line(whole, k.param.on_line().1).owner(), nv),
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
    let ids = std::slice::from_ref(id);
    for (param, frames) in picks {
        let pick = Pick {
            frames: Some(frames.clone()),
            at: None,
        };
        on_line(p, sheet_id, ids, *param, |p, param| {
            remove(p, sheet_id, ids, param, &pick)
        })?;
    }
    put(p, sheet_id, ids, low, &skewed)
}

pub fn scale(
    p: &mut Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    picks: &[ChosenKeys],
    time: Option<KeyScale>,
    value: Option<KeyScale>,
    skew: Option<KeySkew>,
) -> Result<Vec<PlacedKeyframe>> {
    if let Some(skew) = skew {
        if time.is_some() || value.is_some() {
            return Err(Error::usage("give `skew` without `time` or `value`"));
        }
        return skew_keys(p, sheet_id, id, picks, skew);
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
    let whole = holder(p, sheet_id, id)?;
    let Some(first) = first_time(whole, picks) else {
        return Err(Error::invalid(format!("{id} has no keyframes")));
    };
    let copied = taken(p, sheet_id, id, picks)?;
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
                    None => {
                        Number::of(plain).limited(of_line(whole, k.param.on_line().1).owner(), n)
                    }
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
    let ids = std::slice::from_ref(id);
    for (param, frames) in picks {
        let pick = Pick {
            frames: Some(frames.clone()),
            at: None,
        };
        on_line(p, sheet_id, ids, *param, |p, param| {
            remove(p, sheet_id, ids, param, &pick)
        })?;
    }
    put(p, sheet_id, ids, low, &scaled)
}

fn pastes_on_its_kind(c: KeyOwner<'_>, id: &KeyHolder, k: &CopiedKey) -> Result<()> {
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
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    at: i64,
    copied: &Copied<Vec<CopiedKey>>,
) -> Result<Vec<PlacedKeyframe>> {
    let keys = copied.onto(p, None);
    put(p, sheet_id, ids, at, &keys)
}

fn put(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    at: i64,
    keys: &[CopiedKey],
) -> Result<Vec<PlacedKeyframe>> {
    let Some(first) = keys.iter().map(|k| k.offset).min() else {
        return Err(Error::usage("keyframes.paste needs keyframes"));
    };
    let mut starts = Vec::new();
    for id in ids {
        starts.push(holder(p, sheet_id, id)?.start());
    }
    let Some(earliest) = starts.iter().copied().min() else {
        return Err(Error::usage("keyframes.paste needs clips"));
    };
    for (id, k) in ids.iter().flat_map(|id| keys.iter().map(move |k| (id, k))) {
        pastes_on_its_kind(holder(p, sheet_id, id)?, id, k)?;
    }
    let mut out = Vec::new();
    for (id, start) in ids.iter().zip(starts) {
        let one = std::slice::from_ref(id);
        let mut placed = Vec::new();
        let thirds = title_mut(p, sheet_id, id).is_some_and(|t| t.kind == TitleKind::LowerThird);
        for k in keys {
            let t = start + at - earliest + k.offset - first;
            let param = if thirds { k.param } else { k.param.on_line().0 };
            let added = on_line(p, sheet_id, one, param, |p, param| {
                add(p, sheet_id, one, param, t, Some(k.value), None)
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
            on_line(p, sheet_id, one, param, |p, param| {
                set(p, sheet_id, one, param, &pick, &change)?;
                if param == KeyParam::TextPosition
                    && let Some(t) = title_mut(p, sheet_id, id).filter(|t| !t.moves())
                {
                    t.put_handles(frame, k.in_point, k.out_point);
                }
                Ok(())
            })?;
            out.push(PlacedKeyframe {
                clip: *id,
                param: k.param,
                value: k.value,
                frame,
            });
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

fn holds(p: &Project, sheet_id: &SheetId, id: &KeyHolder, text: bool) -> bool {
    let clip = clip_id(id).and_then(|id| p.clip(sheet_id, id));
    match text {
        true => clip.is_some_and(|c| c.title().is_some()),
        false => {
            cue_id(id).is_some_and(|q| p.cue(sheet_id, q).is_some())
                || clip.is_some_and(|c| lookup::picture::has_picture(&c))
        }
    }
}

fn picture_of(c: KeyOwner<'_>, text: bool) -> Option<Picture> {
    match text {
        true => c.title().map(Title::as_picture),
        false => c.picture().cloned(),
    }
}

fn owned_picture<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    (v, text): Held,
) -> Result<(Picture, KeyOwner<'a>)> {
    if let Some(q) = cue_id(id).and_then(|q| p.cue(sheet_id, q)) {
        if v == PictureValue::Anchor || text {
            return Err(Error::invalid(format!(
                "{id} is a subtitle, which has no {} keyframes",
                named((v, text))
            )));
        }
        return Ok((
            q.picture.as_deref().cloned().unwrap_or_default(),
            KeyOwner::Cue(q),
        ));
    }
    let (ti, ci) = located(p, sheet_id, id)?;
    let Some(c) = p.tracks(sheet_id).at(ti).clips.get(ci) else {
        return Err(Error::not_found(format!("no clip {id}")));
    };
    if text {
        let Some(t) = c.title() else {
            return Err(Error::invalid(format!("{id} is not a title")));
        };
        if !t.takes_keys(v) {
            return Err(Error::invalid(format!(
                "{id} ({}) has no {} keyframes",
                if t.moves() { "scroll" } else { "title" },
                named((v, text))
            )));
        }
        return Ok((t.as_picture(), KeyOwner::Clip(c)));
    }
    if !lookup::picture::has_picture(&c) {
        return Err(Error::invalid(format!("{id} has no picture")));
    }
    Ok((
        c.picture.as_deref().cloned().unwrap_or_default(),
        KeyOwner::Clip(c),
    ))
}

fn title_mut<'a>(p: &'a mut Project, sheet_id: &SheetId, id: &KeyHolder) -> Option<&'a mut Title> {
    let (ti, ci) = p.find_clip(sheet_id, clip_id(id)?)?;
    match p.tracks_mut(sheet_id).content_mut(ti, ci).source {
        ClipSource::Title(t) => Some(&mut **t),
        _ => None,
    }
}

fn bends(c: KeyOwner<'_>, (v, text): Held) -> bool {
    text && v == PictureValue::Position && c.title().is_some_and(|t| !t.moves())
}

fn ease_path(
    p: &mut Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    frames: impl IntoIterator<Item = i64>,
    ease: Ease,
) {
    if let Some(t) = title_mut(p, sheet_id, id) {
        for frame in frames {
            t.ease_position(frame, ease);
        }
    }
}

fn save(
    p: &mut Project,
    sheet_id: &SheetId,
    id: &KeyHolder,
    text: bool,
    picture: &Picture,
) -> Result<()> {
    let at = located(p, sheet_id, id);
    if at.is_err()
        && let Some((ti, ci)) = cue_id(id).and_then(|q| p.find_cue(sheet_id, q))
    {
        super::subtitles::unlocked(p, sheet_id, ti)?;
        p.subtitles_mut(sheet_id)?[ti].cues[ci].picture =
            vidcut_project::lookup::picture::checked(picture)?;
        return Ok(());
    }
    let (ti, ci) = at?;
    let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
    let Some(mut t) = c.title().cloned().filter(|_| text) else {
        c.picture = vidcut_project::lookup::picture::checked(picture)?;
        return Ok(());
    };
    t.take_picture(picture);
    c.source = ClipSource::Title(Box::new(vidcut_project::lookup::titles::checked(&t)?));
    Ok(())
}

fn add_picture(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    (v, text): Held,
    at: i64,
    value: Option<KeyValue>,
    ease: Option<Ease>,
) -> Result<Vec<(KeyHolder, i64)>> {
    if v == PictureValue::Anchor && ease.is_some_and(|e| !e.is_linear()) {
        return Err(Error::invalid(ANCHOR_LINEAR));
    }
    let value = value.map(|n| numbers(v, n)).transpose()?;
    let targets: Vec<KeyHolder> = ids
        .iter()
        .filter(|id| holds(p, sheet_id, id, text))
        .cloned()
        .collect();
    if targets.is_empty() {
        for id in ids {
            located(p, sheet_id, id)?;
        }
        return Err(Error::invalid(format!(
            "no clip of {} {}",
            ids.iter()
                .map(|id| format!("{id}"))
                .collect::<Vec<_>>()
                .join(", "),
            if text { "is a title" } else { "has a picture" }
        )));
    }
    let mut added = Vec::new();
    for id in &targets {
        let (mut picture, c) = owned_picture(p, sheet_id, id, (v, text))?;
        let frame = c.content_at(at);
        let n = value.unwrap_or_else(|| match (v, c.title().filter(|_| text)) {
            (PictureValue::Position, Some(t)) => t.place_at(frame as f64),
            _ => picture.channel_at(v, frame as f64),
        });
        picture.put_channel(v, frame, n);
        let path = bends(c, (v, text));
        if let Some(e) = ease.filter(|_| !path) {
            picture.mark_ease(v, frame, e);
        }
        save(p, sheet_id, id, text, &picture)?;
        if let Some(e) = ease.filter(|_| path) {
            ease_path(p, sheet_id, id, [frame], e);
        }
        added.push((*id, frame));
    }
    Ok(added)
}

fn set_picture(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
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
        let (mut picture, c) = owned_picture(p, sheet_id, id, (v, text))?;
        if !picture.has_keys(v) {
            return Err(Error::invalid(format!(
                "{id} has no {} keyframes",
                named((v, text))
            )));
        }
        let chosen = picked_name(id, c, &picture.keys_of(v), pick, (v, text))?;
        let path = bends(c, (v, text));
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
        save(p, sheet_id, id, text, &picture)?;
        if let Some(e) = change.ease.filter(|_| path) {
            ease_path(p, sheet_id, id, chosen, e);
        }
    }
    Ok(())
}

fn shift_picture(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    (v, text): Held,
    pick: &Pick,
    by: Option<i64>,
    to: Option<i64>,
) -> Result<()> {
    if by.is_some() == to.is_some() {
        return Err(Error::usage("give `by` or `to`"));
    }
    for id in ids {
        let (mut picture, c) = owned_picture(p, sheet_id, id, (v, text))?;
        if !picture.has_keys(v) {
            return Err(Error::invalid(format!(
                "{id} has no {} keyframes",
                named((v, text))
            )));
        }
        let chosen = picked_name(id, c, &picture.keys_of(v), pick, (v, text))?;
        if to.is_some() && chosen.len() != 1 {
            return Err(Error::usage(format!(
                "`to` moves one keyframe; {id} has {} chosen",
                chosen.len()
            )));
        }
        let times = c.times();
        let moved = |f: i64| match (by, to) {
            (Some(k), _) => times.key_at(times.key_time(f) + k as f64).round() as i64,
            (_, Some(t)) => times.content_at(t),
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
            && let Some(t) = title_mut(p, sheet_id, id)
        {
            t.move_handles(|f| if chosen.contains(&f) { moved(f) } else { f });
        }
        save(p, sheet_id, id, text, &picture)?;
    }
    Ok(())
}

fn remove_picture(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    (v, text): Held,
    pick: &Pick,
) -> Result<()> {
    for id in ids {
        let (mut picture, c) = owned_picture(p, sheet_id, id, (v, text))?;
        if !picture.has_keys(v) {
            return Err(Error::invalid(format!(
                "{id} has no {} keyframes",
                named((v, text))
            )));
        }
        let chosen = picked_name(id, c, &picture.keys_of(v), pick, (v, text))?;
        picture.drop_chosen(v, &chosen);
        save(p, sheet_id, id, text, &picture)?;
    }
    Ok(())
}

fn picked_name(
    id: &KeyHolder,
    c: KeyOwner<'_>,
    keys: &[Keyframe],
    pick: &Pick,
    held: Held,
) -> Result<HashSet<i64>> {
    picked_as(id, c, keys, pick, &named(held))
}

fn listed(p: &Project, c: KeyOwner<'_>, picture: &Picture, (v, text): Held) -> Vec<ListedKeyframe> {
    let keys = picture.keys_of(v);
    keys.iter()
        .enumerate()
        .map(|(i, k)| {
            let at = c.key_time(k.frame).round() as i64;
            let value = picture.key_value(v, k.frame).unwrap_or([k.value, 0.0]);
            let mut row = ListedKeyframe {
                frame: k.frame,
                at,
                at_tc: p.timecode(at),
                value: match v.pair() {
                    true => KeyValue::Pair(value),
                    false => KeyValue::Scalar(value[0]),
                },
                ease: Some(ease_of(&keys, i)),
                in_handle: k.in_handle.map(|h| Some(KeyHandleJson::Curve(h))),
                out_handle: k.out_handle.map(|h| Some(KeyHandleJson::Curve(h))),
                step: k.step,
                repeat: k.repeat,
            };
            let path = c.title().filter(|_| text && v == PictureValue::Position);
            if let Some(t) = path
                && let Some(h) = t.handles_at(k.frame)
            {
                row.ease = Some(Some(t.position_ease(k.frame)));
                row.in_handle = Some(h.in_handle.map(KeyHandleJson::Point));
                row.out_handle = Some(h.out_handle.map(KeyHandleJson::Point));
            }
            row
        })
        .collect()
}
