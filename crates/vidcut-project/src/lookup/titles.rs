use crate::effect_keys::Keyed;
use crate::keyframes::title_keys_problem;
use crate::lookup::subtitles::{
    checked_background, checked_color, checked_font, checked_outline, checked_size,
};
use crate::model::{
    EffectKeys, Keyframe, Picture, PositionHandles, Project, SubtitleBackground, Title,
    TitleAnimation, TitleCase, TitleKind, TitleShadow, TitleShape, TitleStyle,
};
use vidcut_base::error::{Error, Result};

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
const SCROLL_ANIMATED: &str = "a scroll has no animations";
const ANIMATION_LENGTH: &str = "a title's animation lasts from 0.01 to 60 seconds";
const LOOSE_HANDLES: &str = "a title's position handles need finite numbers and their keyframe";

const DEFAULT_SECS: f64 = 5.0;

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
    if t.kind == TitleKind::Scroll && t.is_animated() {
        return Err(Error::invalid(SCROLL_ANIMATED));
    }
    let lasts = |a: TitleAnimation| {
        (TitleAnimation::SECONDS.0..=TitleAnimation::SECONDS.1).contains(&a.seconds)
    };
    if ![t.animation_in, t.animation_out]
        .into_iter()
        .flatten()
        .all(lasts)
    {
        return Err(Error::invalid(ANIMATION_LENGTH));
    }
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
    let spaced = crate::rich::lines(&text).iter().any(|l| {
        crate::rich::spacing(l).is_some()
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
        size: checked_size(s.size, "title", Title::MOST_SIZE)?,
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
        animation_in: t.animation_in,
        animation_out: t.animation_out,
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
