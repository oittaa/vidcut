use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::error::{Error, Result};
use crate::model::{
    Copied, Cue, CueWord, Place, Project, SubtitleBackground, SubtitleOutline, SubtitleStyle,
    SubtitleTrack, SubtitleWords, TextStroke, Title, TrackCue, size_fits,
};
use crate::request::SubtitleTimeBase;
use crate::shared::SharedVec;
use crate::subtitles::{self, Read, Timed};

pub const DEFAULT_SECS: f64 = 3.0;

fn renumber(p: &mut Project) {
    for (i, t) in p.subtitles.iter_mut().enumerate() {
        t.id = format!("S{}", i + 1);
    }
}

pub fn add_track(p: &mut Project, name: Option<String>) -> String {
    let id = format!("S{}", p.subtitles.len() + 1);
    let mut t = SubtitleTrack::new(id.clone());
    t.name = name;
    t.shown = p.subtitles.is_empty();
    p.subtitles.push(t);
    id
}

pub fn add_shown_track(p: &mut Project, name: Option<String>) -> usize {
    add_track(p, name);
    let ti = p.subtitles.len() - 1;
    show_only(p, ti);
    ti
}

fn show_only(p: &mut Project, ti: usize) {
    for (i, t) in p.subtitles.iter_mut().enumerate() {
        t.shown = i == ti;
    }
}

fn index(p: &Project, id: &str) -> Result<usize> {
    p.subtitle_index(id)
        .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))
}

pub fn unlocked(p: &Project, ti: usize) -> Result<()> {
    let t = &p.subtitles[ti];
    if t.locked {
        return Err(Error::invalid(format!("subtitle track {} is locked", t.id)));
    }
    Ok(())
}

fn find(p: &Project, id: &str) -> Result<(usize, usize)> {
    p.find_cue(id)
        .ok_or_else(|| Error::not_found(format!("no cue {id}")))
}

pub(crate) fn places<'a>(p: &Project, ids: &'a [String]) -> HashMap<&'a str, (usize, usize)> {
    let wanted: HashSet<&'a str> = ids.iter().map(String::as_str).collect();
    let mut at = HashMap::new();
    for (ti, t) in p.subtitles.iter().enumerate() {
        for (ci, c) in t.cues.iter().enumerate() {
            if let Some(&id) = wanted.get(c.id.as_str()) {
                at.entry(id).or_insert((ti, ci));
            }
        }
    }
    at
}

fn find_in(places: &HashMap<&str, (usize, usize)>, id: &str) -> Result<(usize, usize)> {
    let at = places.get(id).copied();
    at.ok_or_else(|| Error::not_found(format!("no cue {id}")))
}

pub(crate) fn insert_track_at(p: &mut Project, at: usize, track: SubtitleTrack) -> usize {
    let at = at.min(p.subtitles.len());
    p.subtitles.insert(at, track);
    renumber(p);
    at
}

pub(crate) fn place_cue(t: &mut SubtitleTrack, cue: Cue) {
    let key = (cue.start, cue.end());
    let at = t.cues.partition_point(|c| (c.start, c.end()) <= key);
    t.cues.insert(at, cue);
}

pub(crate) fn place_cues(t: &mut SubtitleTrack, cues: Vec<Cue>) {
    if !cues.is_empty() {
        t.cues.extend(cues);
        t.sort();
    }
}

struct Row {
    cues: BTreeMap<(i64, i64, i64), Cue>,
    longest: i64,
    before: i64,
    after: i64,
}

impl Row {
    fn take(t: &mut SubtitleTrack) -> Self {
        let mut row = Self {
            cues: BTreeMap::new(),
            longest: 0,
            before: 0,
            after: 0,
        };
        for c in std::mem::take(&mut t.cues) {
            row.put(c);
        }
        row
    }

    fn back(self, t: &mut SubtitleTrack) {
        t.cues = self.cues.into_values().collect::<Vec<_>>().into();
    }

    fn put(&mut self, c: Cue) {
        self.after += 1;
        self.longest = self.longest.max(c.duration);
        self.cues.insert((c.start, c.end(), self.after), c);
    }

    fn put_first(&mut self, c: Cue) {
        self.before -= 1;
        self.cues.insert((c.start, c.end(), self.before), c);
    }

    fn clear(&mut self, p: &mut Project, from: i64, to: i64) {
        let least = (from - self.longest).min(to);
        let near = self
            .cues
            .range((least, i64::MIN, i64::MIN)..(to, i64::MIN, i64::MIN));
        let hit: Vec<_> = near.map(|(&at, _)| at).filter(|at| at.1 > from).collect();
        for at in hit {
            let Some(mut c) = self.cues.remove(&at) else {
                continue;
            };
            match (at.0 < from, at.1 > to) {
                (false, false) => {}
                (false, true) => {
                    let end = c.end();
                    retime(&mut c, to, end);
                    self.put_first(c);
                }
                (true, on) => {
                    if on {
                        let right = halve(p, &mut c, to);
                        self.put(right);
                    }
                    let start = c.start;
                    retime(&mut c, start, from);
                    self.put(c);
                }
            }
        }
    }
}

pub fn remove_track(p: &mut Project, id: &str, force: bool) -> Result<()> {
    let ti = index(p, id)?;
    unlocked(p, ti)?;
    let n = p.subtitles[ti].cues.len();
    if n > 0 && !force {
        return Err(Error::invalid(format!(
            "{id} has {n} cue(s); pass force to delete them too"
        )));
    }
    p.subtitles.remove(ti);
    renumber(p);
    Ok(())
}

pub fn move_track(p: &mut Project, from: &str, to: &str) -> Result<()> {
    let fi = index(p, from)?;
    let ti = index(p, to)?;
    if fi == ti {
        return Ok(());
    }
    let track = p.subtitles.remove(fi);
    p.subtitles.insert(ti, track);
    renumber(p);
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackProps {
    pub locked: Option<bool>,
    pub name: Option<Option<String>>,
    pub shown: Option<bool>,
    pub destination: Option<bool>,
    pub language: Option<Option<String>>,
    pub style: Option<SubtitleStyle>,
}

fn fraction(value: f64, low: f64, high: f64, closed: bool) -> bool {
    value.is_finite() && value >= low && (if closed { value <= high } else { value < high })
}

fn paint(value: &str, what: &str) -> Result<String> {
    let v = value.trim().to_ascii_lowercase();
    let digits = v.strip_prefix('#').unwrap_or(&v);
    let alpha = v.starts_with("rgba(")
        || (matches!(digits.len(), 4 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit()));
    subtitles::color(&v)
        .filter(|_| !alpha)
        .ok_or_else(|| Error::invalid(format!("{what} is #rrggbb, #rgb or a name such as yellow")))
}

pub(crate) fn checked_font(font: Option<&str>, what: &str) -> Result<Option<String>> {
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

pub(crate) fn checked_size(size: Option<f64>, what: &str, most: u32) -> Result<Option<f64>> {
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

pub(crate) fn checked_outline(
    outline: Option<&SubtitleOutline>,
) -> Result<Option<SubtitleOutline>> {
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

pub(crate) fn checked_background(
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

pub fn set_style(p: &mut Project, id: &str, style: SubtitleStyle) -> Result<()> {
    let (ti, ci) = find(p, id)?;
    unlocked(p, ti)?;
    let bold = style.bold;
    let mut style = checked_style(&style)?;
    style.bold = bold;
    p.subtitles[ti].cues[ci].style = (!style.is_empty()).then_some(style);
    Ok(())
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

pub fn set_track(p: &mut Project, id: &str, props: &TrackProps) -> Result<()> {
    let ti = index(p, id)?;
    match props.shown {
        Some(true) => show_only(p, ti),
        Some(false) => p.subtitles[ti].shown = false,
        None => {}
    }
    let t = &mut p.subtitles[ti];
    if let Some(d) = props.destination {
        t.destination = d;
    }
    if let Some(l) = props.locked {
        t.locked = l;
    }
    if let Some(n) = &props.name {
        t.name = n.clone();
    }
    if let Some(l) = &props.language {
        t.language = l.clone();
    }
    if let Some(s) = &props.style {
        t.style = s.clone();
    }
    Ok(())
}

pub fn target(p: &mut Project, track: Option<&str>) -> Result<usize> {
    if let Some(id) = track {
        if let Some(i) = p.subtitle_index(id) {
            return Ok(i);
        }
        if id == format!("S{}", p.subtitles.len() + 1) {
            return Ok(add_shown_track(p, None));
        }
        return Err(Error::not_found(format!(
            "no subtitle track {id} (the next new one is S{})",
            p.subtitles.len() + 1
        )));
    }
    if let Some(i) = usual_track(p) {
        return Ok(i);
    }
    Ok(add_shown_track(p, None))
}

pub fn usual_track(p: &Project) -> Option<usize> {
    p.subtitles
        .iter()
        .position(|t| t.shown)
        .or((!p.subtitles.is_empty()).then_some(0))
}

pub fn shown(p: &Project) -> Result<usize> {
    p.subtitles
        .iter()
        .position(|t| t.shown)
        .or_else(|| (p.subtitles.len() == 1).then_some(0))
        .ok_or_else(|| {
            Error::usage(if p.subtitles.is_empty() {
                "the project has no subtitle track".to_string()
            } else {
                "no subtitle track is shown; name one with track".to_string()
            })
        })
}

pub fn cue_at(t: &SubtitleTrack, frame: i64) -> Option<usize> {
    t.cues
        .iter()
        .rposition(|c| c.start <= frame && frame < c.end())
}

pub fn default_length(p: &Project) -> i64 {
    p.fps().secs_to_frames(DEFAULT_SECS).max(1)
}

pub fn checked_words(text: &str, duration: i64, words: &[i64]) -> Result<()> {
    if words.is_empty() {
        return Ok(());
    }
    let n = subtitles::words(text).len();
    if words.len() != n {
        return Err(Error::invalid(format!(
            "the text has {n} word(s) and {} word time(s)",
            words.len()
        )));
    }
    if words.iter().any(|&w| w < 0 || w >= duration) || words.windows(2).any(|w| w[1] < w[0]) {
        return Err(Error::invalid(
            "word times are frames from the cue's start, in order and inside the cue",
        ));
    }
    Ok(())
}

pub(crate) fn store_times(times: &[i64], previous: &[CueWord]) -> Vec<CueWord> {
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

pub(crate) fn clamped(words: &[i64], shift: i64, duration: i64) -> Vec<i64> {
    let mut last = 0;
    words
        .iter()
        .map(|w| {
            last = (w - shift).clamp(0, duration - 1).max(last);
            last
        })
        .collect()
}

fn fitted(text: &str, duration: i64, words: Vec<i64>) -> Vec<i64> {
    if words.is_empty() || words.len() == subtitles::words(text).len() {
        clamped(&words, 0, duration)
    } else {
        subtitles::spread_words(text, duration)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn add_cue(
    p: &mut Project,
    ti: usize,
    start: i64,
    end: Option<i64>,
    duration: Option<i64>,
    text: &str,
    place: Option<Place>,
    words: Vec<i64>,
) -> Result<String> {
    unlocked(p, ti)?;
    if start < 0 {
        return Err(Error::invalid("a cue can't start before 0"));
    }
    let duration = match (end, duration) {
        (Some(e), _) => e - start,
        (None, Some(d)) => d,
        (None, None) => default_length(p),
    };
    if duration < 1 {
        return Err(Error::invalid("a cue lasts at least one frame"));
    }
    let text = subtitles::normalize(text);
    let words = fitted(&text, duration, words);
    let id = p.alloc_cue_id();
    place_cue(
        &mut p.subtitles[ti],
        Cue {
            id: id.clone(),
            start,
            duration,
            text,
            place: place.unwrap_or_default(),
            words: store_times(&words, &[]),
            speaker: None,
            color: None,
            style: None,
            picture: None,
        },
    );
    Ok(id)
}

pub fn set_who(
    p: &mut Project,
    id: &str,
    speaker: Option<&str>,
    color: Option<&str>,
) -> Result<()> {
    let (ti, ci) = find(p, id)?;
    unlocked(p, ti)?;
    let color = match color.map(str::trim) {
        None => None,
        Some("") => Some(None),
        Some(c) => Some(Some(paint(c, "a cue color")?)),
    };
    let speaker = speaker
        .map(str::trim)
        .map(|s| (!s.is_empty()).then(|| p.speakers.key_for(s)));
    let c = &mut p.subtitles[ti].cues[ci];
    if let Some(s) = speaker {
        c.speaker = s;
    }
    if let Some(col) = color {
        c.color = col;
    }
    Ok(())
}

pub fn match_speaker(p: &mut Project, id: &str) -> Result<Vec<String>> {
    let (ti, ci) = find(p, id)?;
    unlocked(p, ti)?;
    let like = p.subtitles[ti].cues[ci].clone();
    let Some(who) = like.speaker.clone() else {
        return Err(Error::invalid(format!("{id} has no speaker")));
    };
    if let Some(color) = &like.color {
        p.speakers.colors.insert(who.clone(), color.clone());
    }
    let mut changed = Vec::new();
    for c in &mut p.subtitles[ti].cues {
        if c.speaker.as_deref() == Some(who.as_str())
            && (c.place != like.place || c.color.is_some())
        {
            c.place = like.place;
            c.color = None;
            changed.push(c.id.clone());
        }
    }
    Ok(changed)
}

pub fn scaled_words(words: &[i64], from: i64, to: i64) -> Vec<i64> {
    let scaled: Vec<i64> = words
        .iter()
        .map(|&w| (w as f64 * to as f64 / from.max(1) as f64).round() as i64)
        .collect();
    clamped(&scaled, 0, to)
}

pub fn set_words(p: &mut Project, ti: usize, ci: usize, words: Vec<i64>) {
    let c = &mut p.subtitles[ti].cues[ci];
    let next = fitted(&c.text, c.duration, words);
    let keep = if c.has_times() && c.times().len() != next.len() {
        Vec::new()
    } else {
        std::mem::take(&mut c.words)
    };
    c.words = store_times(&next, &keep);
}

pub fn set_word_style(p: &mut Project, id: &str, index: usize, style: SubtitleStyle) -> Result<()> {
    let (ti, ci) = find(p, id)?;
    unlocked(p, ti)?;
    let bold = style.bold;
    let mut style = checked_style(&style)?;
    style.bold = bold;
    let style = (!style.is_empty()).then_some(style);
    let c = &mut p.subtitles[ti].cues[ci];
    let n = subtitles::words(&c.text).len();
    if index >= n {
        return Err(Error::invalid(format!("{id} has {n} word(s)")));
    }
    if c.has_times() {
        if index >= c.words.len() {
            return Err(Error::invalid(format!("{id} has {n} word(s)")));
        }
        c.words[index].style = style;
    } else {
        if c.words.len() <= index {
            c.words.resize(index + 1, CueWord::default());
        }
        c.words[index].style = style;
        while c
            .words
            .last()
            .is_some_and(|w| w.at.is_none() && w.style.is_none())
        {
            c.words.pop();
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Words {
    Kept,
    Spread,
}

pub fn set_cue(
    p: &mut Project,
    id: &str,
    text: Option<&str>,
    start: Option<i64>,
    end: Option<i64>,
    place: Option<Place>,
    words: Option<Vec<i64>>,
) -> Result<Words> {
    let (ti, ci) = find(p, id)?;
    unlocked(p, ti)?;
    let c = &mut p.subtitles[ti].cues[ci];
    let (s, e) = (start.unwrap_or(c.start), end.unwrap_or(c.end()));
    if s < 0 {
        return Err(Error::invalid("a cue can't start before 0"));
    }
    if e <= s {
        return Err(Error::invalid(format!(
            "{id} would end at frame {e}, before it starts at {s}"
        )));
    }
    let mut how = Words::Kept;
    let was = subtitles::words(&c.text).len();
    if let Some(t) = text {
        c.text = subtitles::normalize(t);
    }
    let count = subtitles::words(&c.text).len();
    match words {
        Some(w) => {
            checked_words(&c.text, e - s, &w)?;
            let previous = c.words.clone();
            c.words = store_times(&w, &previous);
        }
        None if count != was => {
            if c.has_times() {
                c.words = store_times(&subtitles::spread_words(&c.text, e - s), &[]);
                how = Words::Spread;
            } else {
                c.words.clear();
            }
        }
        None => retime_words(c, s, e),
    }
    moved(c, s, e);
    if let Some(pl) = place {
        c.place = pl;
    }
    p.subtitles[ti].sort();
    Ok(how)
}

fn retime_words(c: &mut Cue, s: i64, e: i64) {
    if c.has_times() {
        let shifted = clamped(&c.times(), s - c.start, e - s);
        c.words = store_times(&shifted, &c.words);
    }
}

fn moved(c: &mut Cue, s: i64, e: i64) {
    c.move_keys(c.start - s);
    c.start = s;
    c.duration = e - s;
}

fn retime(c: &mut Cue, s: i64, e: i64) {
    retime_words(c, s, e);
    moved(c, s, e);
}

fn take(p: &mut Project, ids: &[String]) -> Result<Vec<(usize, Cue)>> {
    let at = places(p, ids);
    for id in ids {
        unlocked(p, find_in(&at, id)?.0)?;
    }
    let doomed: HashSet<&str> = at.into_keys().collect();
    let mut taken = Vec::new();
    for (ti, t) in p.subtitles.iter_mut().enumerate() {
        let (out, keep): (Vec<Cue>, Vec<Cue>) = std::mem::take(&mut t.cues)
            .into_iter()
            .partition(|c| doomed.contains(c.id.as_str()));
        t.cues = keep.into();
        taken.extend(out.into_iter().map(|c| (ti, c)));
    }
    Ok(taken)
}

pub fn move_cues(
    p: &mut Project,
    ids: &[String],
    by: Option<i64>,
    to: Option<i64>,
    track: Option<&str>,
) -> Result<()> {
    if ids.is_empty() {
        return Err(Error::usage("no cues to move"));
    }
    let dest = match track {
        Some(id) => {
            let i = index(p, id)?;
            unlocked(p, i)?;
            Some(i)
        }
        None => None,
    };
    let mut first = i64::MAX;
    let at = places(p, ids);
    for id in ids {
        let (ti, ci) = find_in(&at, id)?;
        first = first.min(p.subtitles[ti].cues[ci].start);
    }
    let delta = match (by, to) {
        (Some(b), None) => b,
        (None, Some(t)) => t - first,
        (None, None) if dest.is_some() => 0,
        _ => return Err(Error::usage("give by or to")),
    };
    if first + delta < 0 {
        return Err(Error::invalid("the cues would start before 0"));
    }
    let mut landing: BTreeMap<usize, Vec<Cue>> = BTreeMap::new();
    for (ti, mut c) in take(p, ids)? {
        c.start += delta;
        landing.entry(dest.unwrap_or(ti)).or_default().push(c);
    }
    for (ti, cues) in landing {
        place_cues(&mut p.subtitles[ti], cues);
    }
    Ok(())
}

pub fn copy_cues(p: &Project, ids: &[String]) -> Result<Copied<Vec<TrackCue>>> {
    if ids.is_empty() {
        return Err(Error::usage("no cues to copy"));
    }
    let at = places(p, ids);
    let cues = (ids.iter())
        .map(|id| {
            let (ti, ci) = find_in(&at, id)?;
            let t = &p.subtitles[ti];
            Ok(TrackCue {
                track: t.id.clone(),
                cue: t.cues[ci].clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Copied::new(cues, p.fps()))
}

fn paste_track(p: &mut Project, from: &str) -> usize {
    if let Some(i) = p
        .subtitle_index(from)
        .filter(|&i| p.subtitles[i].destination)
    {
        return i;
    }
    if let Some(i) = p.subtitles.iter().position(|t| t.destination) {
        return i;
    }
    add_shown_track(p, None)
}

pub(crate) fn overwrite(p: &mut Project, ti: usize, parts: impl IntoIterator<Item = (i64, i64)>) {
    let mut row = Row::take(&mut p.subtitles[ti]);
    for (from, to) in parts {
        row.clear(p, from, to);
    }
    row.back(&mut p.subtitles[ti]);
}

pub fn paste_cues(p: &mut Project, copied: &Copied<Vec<TrackCue>>, at: i64) -> Result<Vec<String>> {
    let cues = copied.onto(p, None);
    let Some(first) = cues.iter().map(|c| c.cue.start).min() else {
        return Err(Error::usage("no cues to paste"));
    };
    if at < 0 {
        return Err(Error::invalid("a cue can't start before 0"));
    }
    let mut ids = Vec::new();
    let mut rows: HashMap<usize, Row> = HashMap::new();
    for c in cues.iter() {
        let ti = paste_track(p, &c.track);
        unlocked(p, ti)?;
        let start = at + c.cue.start - first;
        let row = (rows.entry(ti)).or_insert_with(|| Row::take(&mut p.subtitles[ti]));
        row.clear(p, start, start + c.cue.duration);
        let id = p.alloc_cue_id();
        let mut cue = c.cue.clone();
        cue.id = id.clone();
        cue.start = start;
        row.put(cue);
        ids.push(id);
    }
    for (ti, row) in rows {
        row.back(&mut p.subtitles[ti]);
    }
    Ok(ids)
}

pub fn remove_cues(p: &mut Project, ids: &[String]) -> Result<()> {
    if ids.is_empty() {
        return Err(Error::usage("no cues to remove"));
    }
    take(p, ids).map(drop)
}

pub fn cut_all(p: &mut Project, at: i64) {
    for ti in 0..p.subtitles.len() {
        let t = &p.subtitles[ti];
        if t.locked {
            continue;
        }
        let across: Vec<usize> = (t.cues.iter().enumerate())
            .filter(|(_, c)| c.start < at && at < c.end())
            .map(|(ci, _)| ci)
            .collect();
        let mut rights = Vec::new();
        for ci in across {
            let mut left = p.subtitles[ti].cues[ci].clone();
            rights.push(halve(p, &mut left, at));
            p.subtitles[ti].cues[ci] = left;
        }
        place_cues(&mut p.subtitles[ti], rights);
    }
}

pub fn split_cue(p: &mut Project, id: &str, at: i64) -> Result<String> {
    let (ti, ci) = find(p, id)?;
    unlocked(p, ti)?;
    let c = &p.subtitles[ti].cues[ci];
    if !(c.start < at && at < c.end()) {
        return Err(Error::invalid(format!(
            "{id} runs from frame {} to {}; it can't be split at {at}",
            c.start,
            c.end()
        )));
    }
    let mut left = c.clone();
    let right = halve(p, &mut left, at);
    let id = right.id.clone();
    let t = &mut p.subtitles[ti];
    t.cues[ci] = left;
    place_cue(t, right);
    Ok(id)
}

fn halve(p: &mut Project, left: &mut Cue, at: i64) -> Cue {
    let mut right = left.clone();
    right.id = p.alloc_cue_id();
    right.duration = right.end() - at;
    let times = clamped(&left.times(), at - left.start, right.duration);
    right.words = store_times(&times, &left.words);
    right.move_keys(left.start - at);
    right.start = at;
    left.duration = at - left.start;
    let shifted = clamped(&left.times(), 0, left.duration);
    left.words = store_times(&shifted, &left.words);
    right
}

pub fn join_cues(p: &mut Project, ids: &[String]) -> Result<String> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let all = places(p, ids);
    for id in ids {
        let at = find_in(&all, id)?;
        if seen.insert(at) {
            found.push(at);
        }
    }
    if found.len() < 2 {
        return Err(Error::usage("join takes two cues or more"));
    }
    let ti = found[0].0;
    if found.iter().any(|(t, _)| *t != ti) {
        return Err(Error::invalid("the cues to join are on different tracks"));
    }
    unlocked(p, ti)?;
    let mut cues: Vec<Cue> = found
        .iter()
        .map(|(_, ci)| p.subtitles[ti].cues[*ci].clone())
        .collect();
    cues.sort_by_key(|c| (c.start, c.end()));
    if cues.windows(2).any(|w| w[0].end() != w[1].start) {
        return Err(Error::invalid(
            "the cues to join share no edit point: each must start where the one before it ends",
        ));
    }
    let end = cues.iter().map(Cue::end).max().expect("two cues");
    let mut joined = cues[0].clone();
    joined.duration = end - joined.start;
    let ids: Vec<String> = cues.iter().map(|c| c.id.clone()).collect();
    take(p, &ids)?;
    let id = joined.id.clone();
    place_cue(&mut p.subtitles[ti], joined);
    Ok(id)
}

pub struct Imported {
    pub track: Option<String>,
    pub cues: usize,
    pub placed: &'static str,
    pub offset: i64,
    pub before_start: usize,
    pub end: Option<i64>,
    pub time_base: SubtitleTimeBase,
    pub why: Option<String>,
}

const GRID_SLACK: f64 = 0.0015;

fn label_frames(p: &Project, t: f64) -> i64 {
    let fps = p.fps();
    let base = fps.timecode_base();
    let mut whole = t.max(0.0).floor() as i64;
    let mut f = ((t.max(0.0) - whole as f64) * base as f64).round() as i64;
    if f >= base {
        whole += 1;
        f -= base;
    }
    let minutes = whole / 60;
    let dropped = if p.counts_drop_frame() {
        fps.dropped_per_minute()
    } else {
        0
    };
    whole * base + f - dropped * (minutes - minutes / 10)
}

fn frames_of(p: &Project, t: f64, base: SubtitleTimeBase) -> i64 {
    match base {
        SubtitleTimeBase::Label => label_frames(p, t),
        _ => (t * p.fps().as_f64()).round() as i64,
    }
}

const REAL_MISS: f64 = 0.005;

fn guess_base(p: &Project, cues: &[Timed]) -> (SubtitleTimeBase, Option<String>) {
    let fps = p.fps().as_f64();
    let nominal = p.fps().timecode_base() as f64;
    let (mut fractions, mut labels, mut reals) = (0usize, 0usize, 0usize);
    for t in cues.iter().flat_map(|c| [c.start, c.end]) {
        let ms = (t * 1000.0).round() as i64;
        if ms % 100 == 0 {
            continue;
        }
        fractions += 1;
        let l = (t - t.floor()) * nominal;
        let r = t * fps;
        let (label_off, real_off) = ((l - l.round()).abs() / nominal, (r - r.round()).abs() / fps);
        if label_off <= GRID_SLACK && real_off >= REAL_MISS {
            labels += 1;
        } else if real_off <= GRID_SLACK && label_off >= REAL_MISS {
            reals += 1;
        }
    }
    if fractions >= 2 && labels * 2 >= fractions && reals * 10 <= labels {
        let why = format!(
            "{labels} of {fractions} times with fractions of a second are on 1/{nominal} s \
             timecode frames and clearly off real-time frames; {reals} the other way round"
        );
        (SubtitleTimeBase::Label, Some(why))
    } else {
        (SubtitleTimeBase::Real, None)
    }
}

fn read_style(
    track: &SubtitleStyle,
    place: Place,
    read: Option<SubtitleStyle>,
) -> Option<SubtitleStyle> {
    let mut s = read?;
    if s.align == Some(track.line_align()) {
        s.align = None;
    }
    if s.anchor == Some(track.anchor_in(place)) {
        s.anchor = None;
    }
    let usual = track
        .position
        .unwrap_or_else(|| track.usual_position(place));
    if s.position.is_some_and(|at| subtitles::close(at, usual)) {
        s.position = None;
    }
    (!s.is_empty()).then_some(s)
}

pub fn import(
    p: &mut Project,
    read: Read,
    track: Option<&str>,
    at: Option<i64>,
    timecode: Option<bool>,
    time_base: Option<SubtitleTimeBase>,
) -> Result<Imported> {
    if read.cues.is_empty() {
        return Err(Error::invalid("the file has no cues"));
    }
    let (base, why) = match time_base {
        Some(SubtitleTimeBase::Auto) | None => guess_base(p, &read.cues),
        Some(b) => (b, None),
    };
    let spans: Vec<(i64, i64)> = read
        .cues
        .iter()
        .map(|c| (frames_of(p, c.start, base), frames_of(p, c.end, base)))
        .collect();
    let first = spans.iter().map(|s| s.0).min().expect("cues");
    let (offset, placed) = match (at, timecode) {
        (Some(at), _) => (first - at, "at"),
        (None, Some(false)) => (0, "start"),
        (None, _) => (p.start_tc(), "timecode"),
    };
    let shared = read
        .cues
        .iter()
        .map(|c| c.style.as_ref().and_then(|s| s.align))
        .reduce(|a, b| if a == b { a } else { None })
        .flatten();
    let (kept, early): (Vec<_>, Vec<_>) = read
        .cues
        .into_iter()
        .zip(spans)
        .map(|(c, (s, e))| (c, (s - offset, (e - s).max(1))))
        .partition(|(_, (s, _))| *s >= 0);
    let mut imported = Imported {
        track: None,
        cues: kept.len(),
        placed,
        offset,
        before_start: early.len(),
        end: kept.iter().map(|(_, (s, d))| s + d).max(),
        time_base: base,
        why,
    };
    if kept.is_empty() && track.is_none() {
        return Ok(imported);
    }
    let existing = match track {
        Some(id) => p.subtitle_index(id),
        None => p.subtitles.iter().position(|t| t.shown),
    };
    let ti = match existing {
        Some(ti) => {
            unlocked(p, ti)?;
            overwrite(
                p,
                ti,
                kept.iter().map(|&(_, (s, duration))| (s, s + duration)),
            );
            ti
        }
        None => {
            let ti = match track {
                Some(id) => target(p, Some(id))?,
                None => add_shown_track(p, None),
            };
            p.subtitles[ti].language = read.language.clone();
            let style = &mut p.subtitles[ti].style;
            if shared.is_some_and(|a| a != style.line_align()) {
                style.align = shared;
            }
            ti
        }
    };
    let mut cues = Vec::new();
    for (c, (s, duration)) in kept {
        let text = subtitles::normalize(&c.text);
        let words = c
            .words
            .iter()
            .map(|&w| frames_of(p, w, base) - offset - s)
            .collect();
        let id = p.alloc_cue_id();
        let speaker = c.speaker.as_deref().map(|n| p.speakers.key_for(n));
        let style = read_style(&p.subtitles[ti].style, c.place, c.style);
        cues.push(Cue {
            id,
            start: s,
            duration,
            words: store_times(&fitted(&text, duration, words), &[]),
            text,
            place: c.place,
            speaker,
            color: None,
            style,
            picture: None,
        });
    }
    place_cues(&mut p.subtitles[ti], cues);
    imported.track = Some(p.subtitles[ti].id.clone());
    Ok(imported)
}

pub fn collect(p: &Project, ti: usize, range: (i64, i64), timecode: bool) -> Vec<Timed> {
    let fps = p.fps().as_f64();
    let (a, b) = range;
    let (zero, base) = if timecode {
        (0, subtitles::origin(p))
    } else {
        (a, 0.0)
    };
    p.subtitles[ti]
        .cues
        .iter()
        .filter(|c| c.start < b && c.end() > a && !c.text.trim().is_empty())
        .map(|c| Timed {
            start: base + (c.start.max(a) - zero) as f64 / fps,
            end: base + (c.end().min(b) - zero) as f64 / fps,
            text: c.text.clone(),
            place: c.place,
            words: Vec::new(),
            speaker: c.speaker.as_deref().map(|k| p.speakers.name(k)),
            style: c.style.clone(),
            word_styles: c.words.iter().map(|w| w.style.clone()).collect(),
        })
        .collect()
}

fn runs_of(mut frames: Vec<i64>) -> Vec<(i64, i64)> {
    frames.sort_unstable();
    frames.dedup();
    let mut runs: Vec<(i64, i64)> = Vec::new();
    for f in frames {
        match runs.last_mut() {
            Some((_, end)) if *end == f => *end += 1,
            _ => runs.push((f, f + 1)),
        }
    }
    runs
}

pub fn remap(p: &mut Project, map: impl Fn(i64) -> Option<i64>) {
    let mut extra: Vec<(usize, Cue)> = Vec::new();
    for (ti, t) in p.subtitles.iter_mut().enumerate() {
        if t.locked {
            continue;
        }
        let mut kept = Vec::with_capacity(t.cues.len());
        for c in std::mem::take(&mut t.cues) {
            let (first, rest) = mapped(&c, &map);
            kept.extend(first);
            extra.extend(rest.into_iter().map(|c| (ti, c)));
        }
        t.cues = kept.into();
        t.sort();
    }
    placed_extra(p, extra);
}

pub fn shifted(p: &mut Project, map: impl Fn(i64) -> i64) {
    for t in p.subtitles.iter_mut().filter(|t| !t.locked) {
        t.cues.iter_mut().for_each(|c| c.start = map(c.start));
        t.sort();
    }
}

#[derive(Debug, Default)]
pub(super) struct Cuts(Vec<Open>);

#[derive(Debug)]
struct Open {
    ends: Vec<usize>,
    over: BTreeSet<usize>,
    gone: BTreeSet<usize>,
    made: Vec<Cue>,
    cut: bool,
}

impl Cuts {
    pub fn cut(&mut self, p: &mut Project, (a, b): (i64, i64)) {
        if a < b {
            self.part(p, (a, b));
        }
    }

    pub fn split(&mut self, p: &mut Project, at: i64) {
        self.part(p, (at, at));
    }

    fn part(&mut self, p: &mut Project, span: (i64, i64)) {
        if self.0.is_empty() {
            self.0 = p.subtitles.iter().map(Open::of).collect();
        }
        for (ti, open) in self.0.iter_mut().enumerate() {
            if p.subtitles[ti].locked {
                continue;
            }
            for mut c in open.part(&mut p.subtitles[ti].cues, span) {
                c.id = p.alloc_cue_id();
                open.made.push(c);
            }
        }
    }

    pub fn settle(self, p: &mut Project) {
        for (t, open) in p.subtitles.iter_mut().zip(self.0) {
            if !open.cut {
                continue;
            }
            let mut at = 0..;
            (t.cues).retain(|_| at.next().is_none_or(|k| !open.gone.contains(&k)));
            t.cues.extend(open.made);
            t.sort();
        }
    }
}

impl Open {
    fn of(t: &SubtitleTrack) -> Self {
        let mut ends: Vec<usize> = (0..t.cues.len()).collect();
        ends.sort_by_key(|&k| t.cues[k].end());
        Self {
            ends,
            over: BTreeSet::new(),
            gone: BTreeSet::new(),
            made: Vec::new(),
            cut: false,
        }
    }

    fn part(&mut self, cues: &mut SharedVec<Cue>, (a, b): (i64, i64)) -> Vec<Cue> {
        while let Some(k) = self.ends.pop_if(|k| cues[*k].end() > a) {
            self.over.insert(k);
        }
        self.over.retain(|&k| cues[k].start < b);
        let ends_after = |k: &usize| cues[*k].end() > a;
        let mut hit: Vec<usize> = self.over.iter().copied().filter(ends_after).collect();
        hit.sort_by_key(|&k| (cues[k].start, cues[k].end()));
        self.cut |= !hit.is_empty();
        let mut made = Vec::new();
        for k in hit {
            let (first, rest) = sliced(&cues[k], (a, b));
            match first {
                Some(c) => cues[k] = c,
                None => {
                    self.over.remove(&k);
                    self.gone.insert(k);
                }
            }
            made.extend(rest);
        }
        made
    }
}

pub fn within(tracks: &[SubtitleTrack], (a, b): (i64, i64)) -> SharedVec<SubtitleTrack> {
    let part = |c: &Cue| {
        let before = match c.end() > b {
            true => sliced(c, (b, c.end())).0?,
            false => c.clone(),
        };
        let mut part = match before.start < a {
            true => sliced(&before, (before.start, a)).0?,
            false => before,
        };
        part.start -= a;
        Some(part)
    };
    let cut = |t: &SubtitleTrack| SubtitleTrack {
        cues: (t.cues.iter())
            .filter(|c| c.start < b && c.end() > a)
            .filter_map(part)
            .collect(),
        ..t.clone()
    };
    tracks.iter().map(cut).collect()
}

fn sliced(c: &Cue, (a, b): (i64, i64)) -> (Option<Cue>, Option<Cue>) {
    let times = c.times();
    let piece = |s: i64, e: i64| {
        let landed = |w: &i64| {
            let t = match c.start + w {
                t if (a..b).contains(&t) => b,
                t => t,
            };
            if t < c.end() { t - s } else { e - s - 1 }
        };
        (s < e).then(|| {
            let mut piece = c.clone();
            piece.start = s;
            piece.duration = e - s;
            let landed: Vec<i64> = times.iter().map(landed).collect();
            piece.words = store_times(&clamped(&landed, 0, e - s), &c.words);
            piece.move_keys(c.start - s);
            piece
        })
    };
    let (left, right) = (piece(c.start, a), piece(b, c.end()));
    match left {
        Some(_) => (left, right),
        None => (right, None),
    }
}

fn placed_extra(p: &mut Project, extra: Vec<(usize, Cue)>) {
    for (ti, mut c) in extra {
        c.id = p.alloc_cue_id();
        place_cue(&mut p.subtitles[ti], c);
    }
}

fn mapped(c: &Cue, map: impl Fn(i64) -> Option<i64>) -> (Option<Cue>, Vec<Cue>) {
    let images: Vec<Option<i64>> = (c.start..=c.end()).map(map).collect();
    let mut runs: Vec<(i64, i64)> = Vec::new();
    let mut frames: Vec<i64> = Vec::new();
    for w in images.windows(2) {
        match (w[0], w[1]) {
            (None, _) => runs.extend(runs_of(std::mem::take(&mut frames))),
            (Some(x), next) if next != Some(x) => frames.push(x),
            _ => {}
        }
    }
    runs.extend(runs_of(frames));
    let landed: Vec<Option<i64>> = c
        .times()
        .iter()
        .map(|w| {
            let from = (*w as usize).min(images.len() - 1);
            images[from..images.len() - 1].iter().find_map(|x| *x)
        })
        .collect();
    let (mut first, mut rest) = (None, Vec::new());
    for (k, (s, e)) in runs.into_iter().enumerate() {
        let mut piece = c.clone();
        piece.start = s.max(0);
        piece.duration = e - piece.start;
        if piece.duration < 1 {
            continue;
        }
        let at: Vec<i64> = landed
            .iter()
            .map(|l| l.map_or(piece.duration - 1, |x| x - piece.start))
            .collect();
        piece.words = store_times(&clamped(&at, 0, piece.duration), &c.words);
        let from = images.iter().position(|x| *x == Some(s)).unwrap_or(0) as i64;
        piece.move_keys(s - piece.start - from);
        match k {
            0 => first = Some(piece),
            _ => rest.push(piece),
        }
    }
    (first, rest)
}

#[cfg(test)]
mod tests {
    use super::import;
    use crate::model::Project;
    use crate::subtitles::Read;

    const ZERO: &str = "1\n00:00:01,000 --> 00:00:02,000\nZ1\n\n2\n00:00:03,000 --> 00:00:04,000\nZ2\n\n3\n00:00:05,000 --> 00:00:06,000\nZ3\n";
    const TC: &str = "1\n01:00:01,000 --> 01:00:02,000\nT1\n\n2\n01:00:03,000 --> 01:00:04,000\nT2\n\n3\n01:00:05,000 --> 01:00:06,000\nT3\n";
    const MIXED: &str = "1\n00:59:58,000 --> 00:59:59,000\nM1\n\n2\n01:00:03,000 --> 01:00:04,000\nM2\n\n3\n01:00:05,000 --> 01:00:06,000\nM3\n";

    fn read(text: &str) -> Read {
        crate::subtitles::parse(text.as_bytes(), std::path::Path::new("t.srt"))
            .unwrap()
            .0
    }

    fn project(start_tc: i64) -> Project {
        let mut p = crate::test_support::Fixture::new(&[])
            .editor
            .project()
            .clone();
        p.timeline_mut().unwrap().start_tc = start_tc;
        p
    }

    fn spans(p: &Project) -> Vec<(i64, i64)> {
        p.subtitles[0]
            .cues
            .iter()
            .map(|c| (c.start, c.end()))
            .collect()
    }

    #[test]
    fn a_file_timed_from_zero_puts_nothing_on_a_timeline_at_one_hour() {
        let mut p = project(90000);
        let got = import(&mut p, read(ZERO), None, None, None, None).unwrap();
        assert_eq!((got.cues, got.track, p.subtitles.len()), (0, None, 0));
    }

    #[test]
    fn cues_go_at_their_timecode_on_a_timeline_at_zero() {
        let mut p = project(0);
        import(&mut p, read(TC), None, None, None, None).unwrap();
        assert_eq!(spans(&p), [(90025, 90050), (90075, 90100), (90125, 90150)]);
    }

    #[test]
    fn a_cue_before_the_timeline_start_is_left_out() {
        let mut p = project(90000);
        let got = import(&mut p, read(MIXED), None, None, None, None).unwrap();
        assert_eq!(
            (spans(&p), got.before_start),
            (vec![(75, 100), (125, 150)], 1)
        );
    }

    #[test]
    fn the_end_of_an_insert_is_the_end_of_the_last_cue() {
        let mut p = project(90000);
        let got = import(&mut p, read(TC), None, None, None, None).unwrap();
        assert_eq!(got.end, Some(150));
    }

    #[test]
    fn a_new_track_has_no_name_of_its_own() {
        let mut p = project(0);
        import(&mut p, read(ZERO), None, None, None, None).unwrap();
        assert_eq!(p.subtitles[0].name, None);
    }

    #[test]
    fn cues_put_on_a_track_overwrite_the_cues_there() {
        let mut p = project(0);
        let base = "1\n00:00:01,600 --> 00:00:02,800\nB\n";
        import(&mut p, read(base), None, None, None, None).unwrap();
        import(&mut p, read(ZERO), Some("S1"), Some(0), None, None).unwrap();
        assert_eq!(spans(&p), [(0, 25), (40, 50), (50, 75), (100, 125)]);
    }

    fn fixture_with_clip(frames: i64) -> crate::test_support::Fixture {
        let mut f = crate::test_support::Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, frames);
        f
    }

    #[test]
    fn trailing_shown_cue_extends_timeline_end() {
        let mut p = fixture_with_clip(48).editor.project().clone();
        super::add_track(&mut p, None);
        super::add_cue(&mut p, 0, 168, Some(240), None, "After", None, vec![]).unwrap();
        assert_eq!(p.end(), 240);
    }

    #[test]
    fn trailing_hidden_cue_still_extends_timeline_end() {
        let mut p = fixture_with_clip(48).editor.project().clone();
        super::add_track(&mut p, None);
        super::add_cue(&mut p, 0, 168, Some(240), None, "After", None, vec![]).unwrap();
        p.subtitles[0].shown = false;
        assert_eq!(p.end(), 240);
    }

    #[test]
    fn subtitle_only_timeline_flattens_black_video_to_cue_end() {
        let mut p = project(0);
        super::add_track(&mut p, None);
        super::add_cue(&mut p, 0, 48, Some(120), None, "Solo", None, vec![]).unwrap();
        assert_eq!(p.end(), 120);
        let plan = crate::render::flatten(&p, 0, p.end()).unwrap();
        assert_eq!(plan.frames, 120);
        assert_eq!(
            plan.video,
            vec![crate::render::VideoPiece::Black { frames: 120 }]
        );
        assert!(plan.audio.is_empty());
    }

    #[test]
    fn timeline_list_counts_trailing_subtitle_cues_on_open_and_closed_timelines() {
        use serde_json::json;
        let mut f = fixture_with_clip(48);
        f.ok(json!({
            "method": "subtitles.add",
            "params": {"at": "168f", "end": "240f", "text": "Late"}
        }));
        f.ok(json!({
            "method": "track.set",
            "params": {"track": "S1", "shown": false}
        }));
        f.ok(json!({
            "method": "timeline.new",
            "params": {"name": "Timeline 2"}
        }));
        f.ok(json!({
            "method": "subtitles.add",
            "params": {"at": "48f", "end": "96f", "text": "Second"}
        }));
        let listed = crate::ops::timelines::list(f.editor.project());
        assert_eq!(listed["timelines"][0]["frames"], json!(240));
        assert_eq!(listed["timelines"][1]["frames"], json!(96));
    }

    #[test]
    fn undoing_trailing_subtitle_restores_timeline_end() {
        use serde_json::json;
        let mut f = fixture_with_clip(48);
        assert_eq!(f.editor.project().end(), 48);
        f.ok(json!({
            "method": "subtitles.add",
            "params": {"at": "168f", "end": "240f", "text": "Late"}
        }));
        assert_eq!(f.editor.project().end(), 240);
        f.ok(json!({"method": "history.undo", "params": {}}));
        assert_eq!(f.editor.project().end(), 48);
        f.ok(json!({"method": "history.redo", "params": {}}));
        assert_eq!(f.editor.project().end(), 240);
    }

    #[test]
    fn render_queue_entire_timeline_range_includes_hidden_trailing_cue() {
        use crate::request::ExportParams;
        use crate::time::{RangeEnd, RangeSpec, TimeSpec};
        use serde_json::json;
        let mut p = fixture_with_clip(48).editor.project().clone();
        super::add_track(&mut p, None);
        super::add_cue(&mut p, 0, 168, Some(240), None, "After", None, vec![]).unwrap();
        p.subtitles[0].shown = false;
        let export: ExportParams = serde_json::from_value(json!({"output": "out.mp4"})).unwrap();
        let id = crate::ops::render::add(&mut p, export).unwrap();
        assert_eq!(id, "r1");
        assert_eq!(
            p.queue[0].export.range,
            Some(RangeSpec {
                start: TimeSpec::Frames(0),
                end: RangeEnd::At(TimeSpec::Frames(240)),
            })
        );
    }

    #[test]
    fn otio_export_succeeds_for_subtitle_only_timeline() {
        let mut p = project(0);
        super::add_track(&mut p, None);
        super::add_cue(&mut p, 0, 48, Some(120), None, "Solo", None, vec![]).unwrap();
        let doc =
            crate::otio::export(&p, "SubOnly", None, crate::otio::Locations::Absolute).unwrap();
        assert_eq!(doc["name"], "SubOnly");
    }
}
