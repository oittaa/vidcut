use vidcut_base::error::{Error, Result};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::keyframes::{PictureValue, plain_channel};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    ClipId, ClipSource, EffectKeys, KeyHolder, LowerThirdLine, Picture, Project, Title, TitleAlign,
    TitleAnchor, TitleAnimation, TitleKind, TitleStyle, TrackKind, TrackSlot, TrackView,
    block_clip,
};
use vidcut_settings::looks::TitleLook;

use super::{clear_range, is_main, place, tracks};
use vidcut_project::lookup::picture::checked as picture_checked;
use vidcut_project::lookup::titles::checked;
use vidcut_project::lookup::{locate, unlocked};

pub(crate) fn faded(
    opacity: Option<f64>,
) -> Result<Option<vidcut_project::shared::Shared<Picture>>> {
    picture_checked(&Picture {
        opacity,
        ..Picture::default()
    })
}

#[allow(clippy::too_many_arguments)]
pub fn add(
    p: &mut Project,
    sheet_id: &SheetId,
    track: Option<TrackSlot>,
    start: i64,
    duration: i64,
    title: &Title,
    opacity: Option<f64>,
    gap: bool,
) -> Result<(ClipId, String)> {
    let title = checked(title)?;
    let picture = faded(opacity)?;
    let (id, track) = add_block(
        p,
        sheet_id,
        "a title",
        track,
        (start, duration, gap),
        ClipSource::Title(Box::new(title)),
    )?;
    let (ti, ci) = locate(p, sheet_id, id)?;
    p.tracks_mut(sheet_id).clip_mut(ti, ci).picture = picture;
    Ok((id, track))
}

pub(crate) fn add_adjustment(
    p: &mut Project,
    sheet_id: &SheetId,
    track: Option<TrackSlot>,
    start: i64,
    duration: i64,
    gap: bool,
) -> Result<(ClipId, String)> {
    add_block(
        p,
        sheet_id,
        "an adjustment clip",
        track,
        (start, duration, gap),
        ClipSource::Adjustment,
    )
}

pub(super) fn add_block(
    p: &mut Project,
    sheet_id: &SheetId,
    what: &str,
    track: Option<TrackSlot>,
    (start, duration, gap): (i64, i64, bool),
    source: ClipSource,
) -> Result<(ClipId, String)> {
    if start < 0 {
        return Err(Error::invalid(format!("{what} can't start before 0")));
    }
    if duration < 1 {
        return Err(Error::invalid(format!("{what} lasts at least one frame")));
    }
    let end = start + duration;
    let ti = match track {
        Some(slot) => {
            let ti = tracks::resolve(p, sheet_id, slot)?;
            if p.tracks(sheet_id).at(ti).kind != TrackKind::Video {
                return Err(Error::invalid(format!(
                    "{what} goes on a video track, not {slot}"
                )));
            }
            ti
        }
        None => {
            let busy = |t: TrackView<'_>| t.clips.any_within(start, end);
            let video = p.tracks_of(sheet_id, TrackKind::Video);
            let top = video.iter().rposition(|&i| busy(p.tracks(sheet_id).at(i)));
            tracks::nth(p, sheet_id, TrackKind::Video, top.map_or(0, |k| k + 1))
        }
    };
    unlocked(p, sheet_id, ti)?;
    let start = if is_main(p, sheet_id, ti) && p.settings.ripple_on && !gap {
        start.min(p.tracks(sheet_id).at(ti).end())
    } else {
        start
    };
    clear_range(p, sheet_id, ti, start, start + duration);
    let id = p.alloc_clip_id();
    place(p, sheet_id, ti, block_clip(id, (start, duration), source));
    Ok((id, p.tracks(sheet_id).at(ti).place()))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TitleChange {
    pub text: Option<String>,
    pub kind: Option<TitleKind>,
    pub align: Option<TitleAlign>,
    pub anchor: Option<TitleAnchor>,
    pub style: Option<TitleStyle>,
    pub position: Option<Option<[f64; 2]>>,
    pub zoom: Option<[f64; 2]>,
    pub zoom_link: Option<bool>,
    pub rotation: Option<f64>,
    pub look: Option<TitleLook>,
    pub line: Option<LowerThirdLine>,
    pub animation_in: Option<Option<TitleAnimation>>,
    pub animation_out: Option<Option<TitleAnimation>>,
}

pub fn changed(old: &Title, change: &TitleChange) -> Title {
    let mut t = match &change.look {
        Some(l) => Title {
            position_keys: old.position_keys.clone(),
            position_y: old.position_y.clone(),
            position_handles: old.position_handles.clone(),
            zoom_keys: old.zoom_keys.clone(),
            zoom_y: old.zoom_y.clone(),
            zoom_link: old.zoom_link,
            rotation_keys: old.rotation_keys.clone(),
            upper: old.upper.clone(),
            keys: old.keys.clone(),
            ..l.on(&old.text)
        },
        None => old.clone(),
    };
    if let Some(k) = change.kind {
        if k != t.kind {
            t.anchor = None;
        }
        if k != t.kind && (k == TitleKind::Text || t.kind == TitleKind::Text) {
            t.align = None;
        }
        t.kind = k;
    }
    if t.kind != TitleKind::LowerThird {
        t.upper = None;
    }
    if t.kind == TitleKind::Scroll {
        t.style.line_spacing = None;
        t.style.tracking = None;
        t.style.case = None;
        t.position_handles.clear();
        t.zoom_keys.clear();
        t.zoom_y.clear();
        t.zoom_link = None;
        t.rotation_keys.clear();
        (t.animation_in, t.animation_out) = (None, None);
    } else {
        t.style.size_in_points = false;
    }
    if let Some(a) = change.align {
        t.align = Some(a);
    }
    if let Some(a) = change.anchor {
        t.anchor = Some(a);
    }
    if let Some(text) = &change.text {
        t.text.clone_from(text);
    }
    if let Some(s) = &change.style {
        t.style = s.clone();
    }
    if let Some(at) = change.position {
        t.position = at;
    }
    if let Some(z) = change.zoom {
        t.zoom = Some(z);
    }
    if let Some(on) = change.zoom_link {
        t.zoom_link = (!on).then_some(false);
    }
    if let Some(r) = change.rotation {
        t.rotation = Some(r);
    }
    if let Some(a) = change.animation_in {
        t.animation_in = a;
    }
    if let Some(a) = change.animation_out {
        t.animation_out = a;
    }
    let held: Vec<EffectKeys> = t
        .keys
        .iter()
        .filter(|k| t.takes(k.value))
        .cloned()
        .collect();
    t.keys = held;
    t
}

impl TitleChange {
    fn names(&self, v: PictureValue) -> bool {
        match v {
            PictureValue::Position => self.position.is_some(),
            PictureValue::Zoom => self.zoom.is_some(),
            PictureValue::Rotation => self.rotation.is_some(),
            _ => false,
        }
    }
}

fn line_of<'a>(p: &'a mut Project, sheet_id: &SheetId, id: &KeyHolder) -> Result<&'a mut Title> {
    let not_one = || Error::invalid(format!("{id} is not a lower third"));
    let KeyHolder::Clip(id) = id else {
        return Err(not_one());
    };
    let (ti, ci) = p.find_clip(sheet_id, *id).ok_or_else(not_one)?;
    match p.tracks_mut(sheet_id).content_mut(ti, ci).source {
        ClipSource::Title(t) if t.kind == TitleKind::LowerThird => Ok(&mut **t),
        _ => Err(not_one()),
    }
}

pub(crate) fn on_line<T>(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[KeyHolder],
    line: Option<LowerThirdLine>,
    work: impl FnOnce(&mut Project) -> Result<T>,
) -> Result<T> {
    let Some(line) = line else {
        return work(p);
    };
    for id in ids {
        line_of(p, sheet_id, id)?.part_lines();
    }
    let swap = |p: &mut Project| -> Result<()> {
        if line == LowerThirdLine::Upper {
            for id in ids {
                line_of(p, sheet_id, id)?.swap_lines();
            }
        }
        Ok(())
    };
    swap(p)?;
    let out = work(p);
    swap(p)?;
    out
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    change: &TitleChange,
    at: Option<i64>,
) -> Result<()> {
    if change.line.is_some() && (change.kind.is_some() || change.look.is_some()) {
        return Err(Error::invalid("`line` does not go with `kind` or `look`"));
    }
    let one = [KeyHolder::Clip(id)];
    on_line(p, sheet_id, &one, change.line, |p| {
        set_values(p, sheet_id, id, change, at)
    })
}

fn set_values(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    change: &TitleChange,
    at: Option<i64>,
) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    let Some(old) = c.title() else {
        return Err(Error::invalid(format!("{id} is not a title")));
    };
    let frame = at.map(|t| c.content_at(t));
    let mut next = changed(old, change);
    if next.is_keyed() {
        let mut picture = next.as_picture();
        for v in PictureValue::ALL {
            if change.names(v) && !next.keys_of(v).is_empty() {
                let Some(f) = frame else {
                    return Err(Error::invalid(
                        "a value with keyframes needs `at` or a playhead",
                    ));
                };
                let now = plain_channel(&picture, v);
                picture.put_channel(v, f, now);
            }
        }
        next.take_picture(&picture);
    }
    if change.style.is_some() && next.has_keys() {
        restyled_keys(old, &mut next, frame)?;
    }
    let t = checked(&next)?;
    let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
    if let Some(l) = &change.look {
        let picture = Picture {
            opacity: l.opacity,
            ..c.picture.as_deref().cloned().unwrap_or_default()
        };
        c.picture = picture_checked(&picture)?;
    }
    c.source = ClipSource::Title(Box::new(t));
    Ok(())
}

fn restyled_keys(old: &Title, next: &mut Title, frame: Option<i64>) -> Result<()> {
    let was = frame.map_or_else(|| old.clone(), |f| old.adopted(f as f64));
    let keyed: Vec<_> = next.keys.iter().map(|k| k.value).collect();
    for v in keyed {
        let now = next.point(v);
        if !next.takes(v) || now == was.point(v) {
            continue;
        }
        let Some(f) = frame else {
            return Err(Error::invalid(
                "a value with keyframes needs `at` or a playhead",
            ));
        };
        next.put_point(v, f, now);
    }
    Ok(())
}

pub fn position(raw: &[f64]) -> Result<Option<[f64; 2]>> {
    match raw {
        [] => Ok(None),
        [x, y] => Ok(Some([*x, *y])),
        _ => Err(Error::usage(
            "a title's position is two fractions, x and y, or none for the usual place",
        )),
    }
}
