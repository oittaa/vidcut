use vidcut_project::effect_keys::Keyed;
use vidcut_project::error::{Error, Result};
use vidcut_project::keyframes::{PictureValue, plain_channel, title_keys_problem};
use vidcut_project::looks::TitleLook;
use vidcut_project::model::{
    EffectKeys, Generator, Keyframe, LowerThirdLine, Picture, PositionHandles, Project,
    SubtitleBackground, Title, TitleAlign, TitleAnchor, TitleCase, TitleKind, TitleShadow,
    TitleShape, TitleStyle, TrackKind,
};
use vidcut_project::model::{TrackView, block_clip};

use super::subtitles::{checked_background, checked_color, checked_font, checked_outline};
use super::{clear_range, is_main, locate, place, tracks, unlocked};

pub const DEFAULT_SECS: f64 = 5.0;

const PLACE: &str =
    "a title's position is two fractions of the picture, from -4 to 4 across and -3 to 5 down";
const ZOOMED: &str = "a title's zoom is from 1/4 to 4";
const TURNED: &str = "a title's rotation is degrees, from -100000 to 100000";
const SPACED: &str = "a title's line spacing is from -4096 to 4096";
const TRACKED: &str = "a title's tracking is from -4096 to 4096";
const SHAPED: &str = "a background shape needs a background";
const SHAPE_SIZE: &str = "a background's width and height are from 0 to 2";
const SHAPE_CENTER: &str = "a background's center is from -4 to 4";
const SHAPE_CORNER: &str = "a background's corner is from 0 to 1";
const SHAPE_OUTLINE: &str = "a background's outline width is whole pixels, from 0 to 30";
const BOX_OPACITY: &str = "a title's background opacity is in steps of 0.01, from 0 to 1";
const SHADOW_OPACITY: &str = "a title's shadow opacity is in steps of 0.01, from 0 to 1";
const SHADOW_BLUR: &str = "a title's shadow blur is a whole number, from 1 to 100";
const SCROLL_SPACED: &str = "a scroll has no line spacing, tracking or case";
const POSITION_HANDLED: &str =
    "a title's position keyframes take `ease`, not `in` or `out`: their handles are points";
const SCROLL_HANDLES: &str = "a scroll's position keyframes have no handles";
const LOOSE_HANDLES: &str = "a title's position handles need finite numbers and their keyframe";

fn across(v: f64) -> bool {
    (Title::ACROSS.0..=Title::ACROSS.1).contains(&v)
}

fn down(v: f64) -> bool {
    (Title::DOWN.0..=Title::DOWN.1).contains(&v)
}

fn zooms(z: f64) -> bool {
    z.is_finite() && (Title::ZOOM.0..=Title::ZOOM.1).contains(&z)
}

fn flat(z: [f64; 2]) -> bool {
    z == [1.0, 1.0]
}

fn turns(r: f64) -> bool {
    r.abs() <= Picture::TURNS
}

fn all_in(keys: &[Keyframe], ok: fn(f64) -> bool, why: &str) -> Result<()> {
    if keys.iter().all(|k| ok(k.value)) {
        Ok(())
    } else {
        Err(Error::invalid(why))
    }
}

fn checked_keys(t: &Title) -> Result<()> {
    if let Some(why) = title_keys_problem(&t.as_picture()) {
        return Err(Error::invalid(why));
    }
    if t.kind == TitleKind::Scroll && (!t.zoom_keys.is_empty() || !t.rotation_keys.is_empty()) {
        return Err(Error::invalid("a scroll has no zoom or rotation"));
    }
    if t.position_keys
        .iter()
        .any(|k| k.in_handle.is_some() || k.out_handle.is_some())
    {
        return Err(Error::invalid(match t.kind {
            TitleKind::Scroll => SCROLL_HANDLES,
            TitleKind::Text | TitleKind::LowerThird => POSITION_HANDLED,
        }));
    }
    if t.kind == TitleKind::Scroll && !t.position_handles.is_empty() {
        return Err(Error::invalid(SCROLL_HANDLES));
    }
    let keyed = |h: &PositionHandles| t.position_keys.iter().any(|k| k.frame == h.frame);
    let whole = |h: &PositionHandles| {
        [h.in_handle, h.out_handle]
            .into_iter()
            .flatten()
            .flatten()
            .all(f64::is_finite)
    };
    if !t.position_handles.iter().all(|h| keyed(h) && whole(h)) {
        return Err(Error::invalid(LOOSE_HANDLES));
    }
    all_in(&t.position_keys, across, PLACE)?;
    if !t.position_y.iter().copied().all(down) {
        return Err(Error::invalid(PLACE));
    }
    all_in(&t.zoom_keys, zooms, ZOOMED)?;
    if !t.zoom_y.iter().copied().all(zooms) {
        return Err(Error::invalid(ZOOMED));
    }
    all_in(&t.rotation_keys, turns, TURNED)
}

fn checked_style_keys(t: &Title) -> Result<Vec<EffectKeys>> {
    for k in t.keys.iter().filter(|k| !k.keys.is_empty()) {
        let name = k.value.name().replace('_', " ");
        if !Title::KEYED.contains(&k.value) {
            return Err(Error::invalid(format!("a title has no {name} keyframes")));
        }
        let Some((low, high)) = t.range_of(k.value) else {
            return Err(Error::invalid(format!(
                "a title's {name} keyframes need its {}",
                Title::part_of(k.value)
            )));
        };
        let steps = Title::steps_of(k.value);
        let whole = |v: f64| steps.is_none_or(|n| (v * n - (v * n).round()).abs() < 1e-9);
        let ys = k.y.iter().copied();
        if !k
            .keys
            .iter()
            .map(|key| key.value)
            .chain(ys)
            .all(|v| v.is_finite() && (low..=high).contains(&v) && whole(v))
        {
            return Err(Error::invalid(match steps {
                Some(1.0) => format!("a title's {name} is a whole number, from {low} to {high}"),
                Some(_) => format!("a title's {name} is in steps of 0.01, from {low} to {high}"),
                None => format!("a title's {name} is from {low} to {high}"),
            }));
        }
    }
    super::picture::keys_checked(t, "title", checked)
}

pub fn checked(t: &Title) -> Result<Title> {
    let text = t.text.replace("\r\n", "\n").replace('\r', "\n");
    if t.kind == TitleKind::LowerThird && text.lines().count() > 2 {
        return Err(Error::invalid("a lower third has two lines at the most"));
    }
    if t.kind == TitleKind::Scroll
        && (t.zoom.is_some_and(|z| !flat(z))
            || t.zoom_link == Some(false)
            || t.rotation.is_some_and(|r| r != 0.0))
    {
        return Err(Error::invalid("a scroll has no zoom or rotation"));
    }
    if let Some(at) = t.position
        && !Title::places(at)
    {
        return Err(Error::invalid(PLACE));
    }
    let zoom = match t.zoom {
        Some(z) if z.iter().copied().all(zooms) => (!flat(z)).then_some(z),
        Some(_) => return Err(Error::invalid(ZOOMED)),
        None => None,
    };
    let rotation = match t.rotation {
        Some(r) if turns(r) => (r != 0.0).then_some(r),
        Some(_) => return Err(Error::invalid(TURNED)),
        None => None,
    };
    checked_keys(t)?;
    let upper = match &t.upper {
        Some(_) if t.kind != TitleKind::LowerThird => {
            return Err(Error::invalid("only a lower third has lines apart"));
        }
        Some(_) => {
            let mut high = t.clone();
            high.swap_lines();
            high.upper = None;
            Some(checked(&high)?.line())
        }
        None => None,
    };
    let spaced = vidcut_project::rich::lines(&text).iter().any(|l| {
        vidcut_project::rich::spacing(l).is_some()
            || l.iter()
                .any(|s| s.look.tracking.is_some() || s.look.case.is_some())
    });
    let styled =
        t.style.line_spacing.is_some() || t.style.tracking.is_some() || t.style.case.is_some();
    if t.kind == TitleKind::Scroll && (spaced || styled) {
        return Err(Error::invalid(SCROLL_SPACED));
    }
    if t.kind != TitleKind::Scroll && t.style.size_in_points {
        return Err(Error::invalid("only a scroll takes size_in_points"));
    }
    let s = &t.style;
    let style = TitleStyle {
        font: checked_font(s.font.as_deref(), "title")?,
        size: super::subtitles::checked_size(s.size, "title", Title::MOST_SIZE)?,
        size_in_points: s.size_in_points,
        line_spacing: match s.line_spacing {
            Some(v) if Title::spacing_fits(v) => (v != 0.0).then_some(v),
            Some(_) => return Err(Error::invalid(SPACED)),
            None => None,
        },
        tracking: match s.tracking {
            Some(v) if Title::spacing_fits(v) => {
                (v != 0.0 || t.kind == TitleKind::LowerThird).then_some(v)
            }
            Some(_) => return Err(Error::invalid(TRACKED)),
            None => None,
        },
        case: s.case.filter(|c| *c != TitleCase::Mixed),
        color: checked_color(s.color.as_deref(), "title")?,
        outline: checked_outline(s.outline.as_ref())?,
        background: checked_box(s.background.as_ref())?,
        shape: checked_shape(s)?,
        shadow: s.shadow.as_ref().map(checked_title_shadow).transpose()?,
    };
    Ok(Title {
        kind: t.kind,
        align: t.align,
        anchor: t.anchor,
        text,
        style,
        position: t.position,
        position_keys: t.position_keys.clone(),
        position_y: t.position_y.clone(),
        position_handles: t.position_handles.clone(),
        zoom,
        zoom_keys: t.zoom_keys.clone(),
        zoom_y: t.zoom_y.clone(),
        zoom_link: t.zoom_link.filter(|on| !on),
        rotation,
        rotation_keys: t.rotation_keys.clone(),
        upper,
        keys: checked_style_keys(t)?,
    })
}

fn hundredths(o: f64) -> bool {
    (o * 100.0 - (o * 100.0).round()).abs() < 1e-9
}

fn checked_box(b: Option<&SubtitleBackground>) -> Result<Option<SubtitleBackground>> {
    let b = checked_background(b)?;
    if b.as_ref()
        .and_then(|b| b.opacity)
        .is_some_and(|o| !hundredths(o))
    {
        return Err(Error::invalid(BOX_OPACITY));
    }
    Ok(b)
}

fn checked_title_shadow(s: &TitleShadow) -> Result<TitleShadow> {
    let s = checked_shadow(s)?;
    if s.opacity.is_some_and(|o| !hundredths(o)) {
        return Err(Error::invalid(SHADOW_OPACITY));
    }
    if s.blur.is_some_and(|b| b.fract() != 0.0) {
        return Err(Error::invalid(SHADOW_BLUR));
    }
    Ok(s)
}

fn checked_shape(s: &TitleStyle) -> Result<Option<TitleShape>> {
    let Some(shape) = s.shape.as_ref() else {
        return Ok(None);
    };
    if s.background.is_none() {
        return Err(Error::invalid(SHAPED));
    }
    let within = |v: f64, from: f64, to: f64| v.is_finite() && (from..=to).contains(&v);
    if !shape.size.iter().all(|v| within(*v, 0.0, Title::BOX_MOST)) {
        return Err(Error::invalid(SHAPE_SIZE));
    }
    let center = shape.center.unwrap_or([0.0, 0.0]);
    if !center
        .iter()
        .all(|v| within(*v, -Picture::REACH, Picture::REACH))
    {
        return Err(Error::invalid(SHAPE_CENTER));
    }
    if !shape.corner.is_none_or(|v| within(v, 0.0, 1.0)) {
        return Err(Error::invalid(SHAPE_CORNER));
    }
    if shape
        .outline_width
        .is_some_and(|v| v > Title::BOX_MOST_OUTLINE)
    {
        return Err(Error::invalid(SHAPE_OUTLINE));
    }
    Ok(Some(TitleShape {
        size: shape.size,
        center: shape.center.filter(|c| *c != [0.0, 0.0]),
        corner: shape.corner,
        outline_color: checked_color(shape.outline_color.as_deref(), "background outline")?,
        outline_width: shape.outline_width.filter(|v| *v > 0),
    }))
}

pub(crate) fn checked_shadow(s: &TitleShadow) -> Result<TitleShadow> {
    let opacity = match s.opacity {
        Some(o) if o.is_finite() && (0.0..=1.0).contains(&o) => Some(o),
        Some(_) => return Err(Error::invalid("a shadow's opacity is from 0 to 1")),
        None => None,
    };
    let offset = match s.offset {
        Some(at) if at.iter().all(|v| v.abs() <= Picture::REACH) => Some(at),
        Some(_) => {
            return Err(Error::invalid(
                "a shadow's offset is two fractions of the picture, each from -4 to 4",
            ));
        }
        None => None,
    };
    let blur = match s.blur {
        Some(b) if (1.0..=100.0).contains(&b) => Some(b),
        Some(_) => return Err(Error::invalid("a shadow's blur is from 1 to 100")),
        None => None,
    };
    Ok(TitleShadow {
        color: checked_color(s.color.as_deref(), "shadow")?,
        opacity,
        offset,
        blur,
        off: s.off.filter(|&o| o),
    })
}

pub fn default_length(p: &Project) -> i64 {
    p.fps().secs_to_frames(DEFAULT_SECS).max(1)
}

pub fn faded(opacity: Option<f64>) -> Result<Option<vidcut_project::shared::Shared<Picture>>> {
    super::picture::checked(&Picture {
        opacity,
        ..Picture::default()
    })
}

pub fn add(
    p: &mut Project,
    track: Option<&str>,
    start: i64,
    duration: i64,
    title: &Title,
    opacity: Option<f64>,
    gap: bool,
) -> Result<(String, String)> {
    let title = checked(title)?;
    let picture = faded(opacity)?;
    let (id, track) = add_block(
        p,
        "a title",
        track,
        (start, duration, gap),
        Some(title),
        None,
        false,
    )?;
    let (ti, ci) = locate(p, &id)?;
    p.tracks.clip_mut(ti, ci).picture = picture;
    Ok((id, track))
}

pub fn add_adjustment(
    p: &mut Project,
    track: Option<&str>,
    start: i64,
    duration: i64,
    gap: bool,
) -> Result<(String, String)> {
    add_block(
        p,
        "an adjustment clip",
        track,
        (start, duration, gap),
        None,
        None,
        true,
    )
}

pub(super) fn add_block(
    p: &mut Project,
    what: &str,
    track: Option<&str>,
    (start, duration, gap): (i64, i64, bool),
    title: Option<Title>,
    generator: Option<Generator>,
    adjustment: bool,
) -> Result<(String, String)> {
    if start < 0 {
        return Err(Error::invalid(format!("{what} can't start before 0")));
    }
    if duration < 1 {
        return Err(Error::invalid(format!("{what} lasts at least one frame")));
    }
    let end = start + duration;
    let ti = match track {
        Some(id) => {
            let ti = tracks::resolve(p, id)?;
            if p.tracks.at(ti).kind != TrackKind::Video {
                return Err(Error::invalid(format!(
                    "{what} goes on a video track, not {id}"
                )));
            }
            ti
        }
        None => {
            let busy = |t: TrackView<'_>| t.clips.any_within(start, end);
            let video = p.tracks_of(TrackKind::Video);
            let top = video.iter().rposition(|&i| busy(p.tracks.at(i)));
            tracks::nth(p, TrackKind::Video, top.map_or(0, |k| k + 1))
        }
    };
    unlocked(p, ti)?;
    let start = if is_main(p, ti) && p.settings.ripple_on && !gap {
        start.min(p.tracks.at(ti).end())
    } else {
        start
    };
    clear_range(p, ti, start, start + duration);
    let id = p.alloc_clip_id();
    place(
        p,
        ti,
        block_clip(id.clone(), (start, duration), title, generator, adjustment),
    );
    Ok((id, p.tracks.at(ti).id.clone()))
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

fn line_of<'a>(p: &'a mut Project, id: &str) -> Result<&'a mut Title> {
    let not_one = || Error::invalid(format!("{id} is not a lower third"));
    let (ti, ci) = p.find_clip(id).ok_or_else(not_one)?;
    p.tracks
        .content_mut(ti, ci)
        .title
        .as_mut()
        .filter(|t| t.kind == TitleKind::LowerThird)
        .ok_or_else(not_one)
}

pub fn on_line<T>(
    p: &mut Project,
    ids: &[String],
    line: Option<LowerThirdLine>,
    work: impl FnOnce(&mut Project) -> Result<T>,
) -> Result<T> {
    let Some(line) = line else {
        return work(p);
    };
    for id in ids {
        line_of(p, id)?.part_lines();
    }
    let swap = |p: &mut Project| -> Result<()> {
        if line == LowerThirdLine::Upper {
            for id in ids {
                line_of(p, id)?.swap_lines();
            }
        }
        Ok(())
    };
    swap(p)?;
    let out = work(p);
    swap(p)?;
    out
}

pub fn set(p: &mut Project, id: &str, change: &TitleChange, at: Option<i64>) -> Result<()> {
    if change.line.is_some() && (change.kind.is_some() || change.look.is_some()) {
        return Err(Error::invalid("`line` does not go with `kind` or `look`"));
    }
    let one = [id.to_string()];
    on_line(p, &one, change.line, |p| set_values(p, id, change, at))
}

fn set_values(p: &mut Project, id: &str, change: &TitleChange, at: Option<i64>) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    let Some(old) = c.title.as_ref() else {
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
    let mut c = p.tracks.clip_mut(ti, ci);
    if let Some(l) = &change.look {
        let picture = Picture {
            opacity: l.opacity,
            ..c.picture.as_deref().cloned().unwrap_or_default()
        };
        c.picture = super::picture::checked(&picture)?;
    }
    c.title = Some(t);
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
