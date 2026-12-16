use crate::model::SheetId;
use std::collections::{HashMap, HashSet};

use crate::error::{Error, Result};
use crate::model::{
    Copied, CueWord, Project, SubtitleBackground, SubtitleOutline, SubtitleStyle, SubtitleWords,
    TextStroke, Title, TrackCue, size_fits,
};
use crate::subtitles;

const DEFAULT_SECS: f64 = 3.0;

pub fn places<'a>(
    p: &Project,
    sheet_id: &SheetId,
    ids: &'a [String],
) -> HashMap<&'a str, (usize, usize)> {
    let wanted: HashSet<&'a str> = ids.iter().map(String::as_str).collect();
    let mut at = HashMap::new();
    for (ti, t) in p.subtitles(sheet_id).iter().enumerate() {
        for (ci, c) in t.cues.iter().enumerate() {
            if let Some(&id) = wanted.get(c.id.as_str()) {
                at.entry(id).or_insert((ti, ci));
            }
        }
    }
    at
}

pub fn find_in(places: &HashMap<&str, (usize, usize)>, id: &str) -> Result<(usize, usize)> {
    let at = places.get(id).copied();
    at.ok_or_else(|| Error::not_found(format!("no cue {id}")))
}

fn fraction(value: f64, low: f64, high: f64, closed: bool) -> bool {
    value.is_finite() && value >= low && (if closed { value <= high } else { value < high })
}

pub fn paint(value: &str, what: &str) -> Result<String> {
    let v = value.trim().to_ascii_lowercase();
    let digits = v.strip_prefix('#').unwrap_or(&v);
    let alpha = v.starts_with("rgba(")
        || (matches!(digits.len(), 4 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit()));
    subtitles::color(&v)
        .filter(|_| !alpha)
        .ok_or_else(|| Error::invalid(format!("{what} is #rrggbb, #rgb or a name such as yellow")))
}

pub fn checked_font(font: Option<&str>, what: &str) -> Result<Option<String>> {
    let Some(s) = font else {
        return Ok(None);
    };
    let t = s.trim();
    if t.is_empty() {
        Ok(None)
    } else if t
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | '&' | '"' | '\'' | ','))
    {
        Err(Error::invalid(format!("a {what} font is a family name")))
    } else {
        Ok(Some(t.to_string()))
    }
}

pub fn checked_size(size: Option<f64>, what: &str, most: u32) -> Result<Option<f64>> {
    match size {
        None => Ok(None),
        Some(s) if size_fits(s, most) => Ok(Some(s)),
        Some(_) => Err(Error::invalid(format!(
            "a {what} size is a fraction of the picture height, from 1/1080 to {most}/1080"
        ))),
    }
}

pub fn checked_color(color: Option<&str>, what: &str) -> Result<Option<String>> {
    color
        .map(|c| paint(c, &format!("a {what} color")))
        .transpose()
}

pub fn checked_outline(outline: Option<&SubtitleOutline>) -> Result<Option<SubtitleOutline>> {
    let Some(o) = outline else {
        return Ok(None);
    };
    let color = match &o.color {
        None => None,
        Some(c) => Some(paint(c, "an outline color")?),
    };
    let size = match o.size {
        None => None,
        Some(s) if s.is_finite() && (0.0..=TextStroke::MOST).contains(&s) => Some(s),
        Some(_) => {
            return Err(Error::invalid(
                "an outline's width is in pixels of the timeline, from 0 to 16",
            ));
        }
    };
    let outside = o.outside;
    Ok(
        (color.is_some() || size.is_some() || outside.is_some()).then_some(SubtitleOutline {
            color,
            size,
            outside,
        }),
    )
}

pub fn checked_background(
    background: Option<&SubtitleBackground>,
) -> Result<Option<SubtitleBackground>> {
    let Some(b) = background else {
        return Ok(None);
    };
    let color = paint(&b.color, "a background color")?;
    let opacity = match b.opacity {
        None => None,
        Some(o) if fraction(o, 0.0, 1.0, true) => Some(o),
        Some(_) => {
            return Err(Error::invalid("a background opacity is from 0 to 1"));
        }
    };
    Ok(Some(SubtitleBackground {
        color,
        opacity,
        off: b.off.filter(|&o| o),
    }))
}

pub fn checked_style(style: &SubtitleStyle) -> Result<SubtitleStyle> {
    let font = checked_font(style.font.as_deref(), "subtitle")?;
    let size = checked_size(style.size, "subtitle", SubtitleStyle::MOST_SIZE)?;
    let color = checked_color(style.color.as_deref(), "subtitle")?;
    let outline = checked_outline(style.outline.as_ref())?;
    let background = checked_background(style.background.as_ref())?;
    let margin = match style.margin {
        None => None,
        Some(m) if fraction(m, 0.0, 0.5, false) => Some(m),
        Some(_) => {
            return Err(Error::invalid(
                "a subtitle margin is a fraction of the picture, from 0 up to but not including 1/2",
            ));
        }
    };
    let shadow = style
        .shadow
        .as_ref()
        .map(super::titles::checked_shadow)
        .transpose()?;
    let words = style.words.as_ref().map(checked_words_style).transpose()?;
    let position = checked_position(style.position)?;
    Ok(SubtitleStyle {
        font,
        size,
        color,
        outline,
        background,
        margin,
        bold: style.bold.filter(|&b| b),
        case: style.case,
        shadow,
        words,
        speaker_color: style.speaker_color,
        align: style.align,
        position,
        anchor: style.anchor,
    })
}

fn checked_position(at: Option<[f64; 2]>) -> Result<Option<[f64; 2]>> {
    let Some(at) = at else {
        return Ok(None);
    };
    if Title::places(at) {
        Ok(Some(at))
    } else {
        Err(Error::invalid(
            "a subtitle position is two fractions of the picture, from -4 to 4 across and -3 to 5 down",
        ))
    }
}

fn checked_words_style(w: &SubtitleWords) -> Result<SubtitleWords> {
    let pop = match w.pop {
        None => None,
        Some(p) if fraction(p, 1.0, 2.0, true) => (p > 1.0).then_some(p),
        Some(_) => {
            return Err(Error::invalid(
                "a spoken word's pop is a multiple of the text's size, from 1 to 2",
            ));
        }
    };
    Ok(SubtitleWords {
        show: w.show,
        color: checked_color(w.color.as_deref(), "spoken word")?,
        pop,
    })
}

pub fn shown(p: &Project, sheet_id: &SheetId) -> Result<usize> {
    p.subtitles(sheet_id)
        .iter()
        .position(|t| t.shown)
        .or_else(|| (p.subtitles(sheet_id).len() == 1).then_some(0))
        .ok_or_else(|| {
            Error::usage(if p.subtitles(sheet_id).is_empty() {
                "the project has no subtitle track".to_string()
            } else {
                "no subtitle track is shown; name one with track".to_string()
            })
        })
}

pub fn store_times(times: &[i64], previous: &[CueWord]) -> Vec<CueWord> {
    if times.is_empty() {
        let last = previous.iter().rposition(|w| w.style.is_some());
        return match last {
            None => Vec::new(),
            Some(n) => (0..=n)
                .map(|i| CueWord {
                    at: None,
                    style: previous.get(i).and_then(|w| w.style.clone()),
                })
                .collect(),
        };
    }
    times
        .iter()
        .enumerate()
        .map(|(i, &at)| CueWord {
            at: Some(at),
            style: previous.get(i).and_then(|w| w.style.clone()),
        })
        .collect()
}

pub fn clamped(words: &[i64], shift: i64, duration: i64) -> Vec<i64> {
    let mut last = 0;
    words
        .iter()
        .map(|w| {
            last = (w - shift).clamp(0, duration - 1).max(last);
            last
        })
        .collect()
}

pub fn copy_cues(p: &Project, sheet_id: &SheetId, ids: &[String]) -> Result<Copied<Vec<TrackCue>>> {
    if ids.is_empty() {
        return Err(Error::usage("no cues to copy"));
    }
    let at = places(p, sheet_id, ids);
    let cues = (ids.iter())
        .map(|id| {
            let (ti, ci) = find_in(&at, id)?;
            let t = &p.subtitles(sheet_id)[ti];
            Ok(TrackCue {
                track: t.id.clone(),
                cue: t.cues[ci].clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Copied::new(cues, p.fps()))
}

pub fn usual_track(p: &Project, sheet_id: &SheetId) -> Option<usize> {
    p.subtitles(sheet_id)
        .iter()
        .position(|t| t.shown)
        .or((!p.subtitles(sheet_id).is_empty()).then_some(0))
}

pub fn default_length(p: &Project) -> i64 {
    p.fps().secs_to_frames(DEFAULT_SECS).max(1)
}
