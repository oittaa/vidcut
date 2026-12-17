use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_project::lookup;
use vidcut_project::lookup::subtitles::{
    checked_style, clamped, find_in, paint, places, store_times,
};
use vidcut_project::model::{
    Copied, Cue, CueId, CueWord, Place, Project, SubtitleSlot, SubtitleStyle, SubtitleTrack,
    SubtitleTrackId, Subtitles, TrackCue,
};
use vidcut_project::shared::SharedVec;
use vidcut_project::speech::SubtitleTimeBase;
use vidcut_project::subtitles::{self, Read, Timed};

pub(crate) fn add_index(
    p: &mut Project,
    sheet_id: &SheetId,
    name: Option<String>,
) -> Result<usize> {
    let _ = p.subtitles_mut(sheet_id)?;
    let id = p.alloc_subtitle_track_id();
    let tracks = p.subtitles_mut(sheet_id)?;
    let mut t = SubtitleTrack::new(id);
    t.name = name;
    t.shown = tracks.is_empty();
    tracks.push(t);
    Ok(tracks.len() - 1)
}

pub fn add_track(p: &mut Project, sheet_id: &SheetId, name: Option<String>) -> Result<String> {
    let ti = add_index(p, sheet_id, name)?;
    Ok(SubtitleTrack::place(ti))
}

pub fn add_shown_track(p: &mut Project, sheet_id: &SheetId, name: Option<String>) -> Result<usize> {
    let ti = add_index(p, sheet_id, name)?;
    show_only(p, sheet_id, ti);
    Ok(ti)
}

fn show_only(p: &mut Project, sheet_id: &SheetId, ti: usize) {
    let Ok(tracks) = p.subtitles_mut(sheet_id) else {
        return;
    };
    for (i, t) in tracks.iter_mut().enumerate() {
        t.shown = i == ti;
    }
}

fn index(p: &Project, sheet_id: &SheetId, id: SubtitleTrackId) -> Result<usize> {
    p.subtitles(sheet_id)
        .iter()
        .position(|t| t.id == id)
        .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))
}

pub fn unlocked(p: &Project, sheet_id: &SheetId, ti: usize) -> Result<()> {
    if p.subtitles(sheet_id)[ti].locked {
        let place = SubtitleTrack::place(ti);
        return Err(Error::invalid(format!("subtitle track {place} is locked")));
    }
    Ok(())
}

fn find(p: &Project, sheet_id: &SheetId, id: CueId) -> Result<(usize, usize)> {
    p.find_cue(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no cue {id}")))
}

pub(crate) fn insert_track_at(
    p: &mut Project,
    sheet_id: &SheetId,
    at: usize,
    track: SubtitleTrack,
) -> Result<usize> {
    let tracks = p.subtitles_mut(sheet_id)?;
    let at = at.min(tracks.len());
    tracks.insert(at, track);
    Ok(at)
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

#[derive(Default)]
struct Row {
    cues: BTreeMap<(i64, i64, i64), Cue>,
    longest: i64,
    before: i64,
    after: i64,
}

impl Row {
    fn take(t: &mut SubtitleTrack) -> Self {
        let mut row = Self::default();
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

pub fn remove_track(
    p: &mut Project,
    sheet_id: &SheetId,
    id: SubtitleTrackId,
    force: bool,
) -> Result<()> {
    let ti = index(p, sheet_id, id)?;
    unlocked(p, sheet_id, ti)?;
    let n = p.subtitles(sheet_id)[ti].cues.len();
    if n > 0 && !force {
        let place = SubtitleTrack::place(ti);
        return Err(Error::invalid(format!(
            "{place} has {n} cue(s); pass force to delete them too"
        )));
    }
    p.subtitles_mut(sheet_id)?.remove(ti);
    Ok(())
}

pub fn move_track(
    p: &mut Project,
    sheet_id: &SheetId,
    from: SubtitleTrackId,
    to: SubtitleTrackId,
) -> Result<()> {
    let fi = index(p, sheet_id, from)?;
    let ti = index(p, sheet_id, to)?;
    if fi == ti {
        return Ok(());
    }
    let tracks = p.subtitles_mut(sheet_id)?;
    let track = tracks.remove(fi);
    tracks.insert(ti, track);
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

pub fn set_style(
    p: &mut Project,
    sheet_id: &SheetId,
    id: CueId,
    style: SubtitleStyle,
) -> Result<()> {
    let (ti, ci) = find(p, sheet_id, id)?;
    unlocked(p, sheet_id, ti)?;
    let bold = style.bold;
    let mut style = checked_style(&style)?;
    style.bold = bold;
    p.subtitles_mut(sheet_id)?[ti].cues[ci].style = (!style.is_empty()).then_some(style);
    Ok(())
}

pub fn set_track(
    p: &mut Project,
    sheet_id: &SheetId,
    id: SubtitleTrackId,
    props: &TrackProps,
) -> Result<()> {
    let ti = index(p, sheet_id, id)?;
    match props.shown {
        Some(true) => show_only(p, sheet_id, ti),
        Some(false) => p.subtitles_mut(sheet_id)?[ti].shown = false,
        None => {}
    }
    let t = &mut p.subtitles_mut(sheet_id)?[ti];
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

pub fn target(p: &mut Project, sheet_id: &SheetId, track: Option<SubtitleSlot>) -> Result<usize> {
    if let Some(slot) = track {
        let len = p.subtitles(sheet_id).len();
        if slot.index() < len {
            return Ok(slot.index());
        }
        if slot.index() == len {
            return add_shown_track(p, sheet_id, None);
        }
        let next = SubtitleTrack::place(len);
        return Err(Error::not_found(format!(
            "no subtitle track {slot} (the next new one is {next})"
        )));
    }
    if let Some(i) = lookup::subtitles::usual_track(p, sheet_id) {
        return Ok(i);
    }
    add_shown_track(p, sheet_id, None)
}

pub fn cue_at(t: &SubtitleTrack, frame: i64) -> Option<usize> {
    t.cues
        .iter()
        .rposition(|c| c.start <= frame && frame < c.end())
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
    sheet_id: &SheetId,
    ti: usize,
    start: i64,
    end: Option<i64>,
    duration: Option<i64>,
    text: &str,
    place: Option<Place>,
    words: Vec<i64>,
) -> Result<CueId> {
    unlocked(p, sheet_id, ti)?;
    if start < 0 {
        return Err(Error::invalid("a cue can't start before 0"));
    }
    let duration = match (end, duration) {
        (Some(e), _) => e - start,
        (None, Some(d)) => d,
        (None, None) => lookup::subtitles::default_length(p),
    };
    if duration < 1 {
        return Err(Error::invalid("a cue lasts at least one frame"));
    }
    let text = subtitles::normalize(text);
    let words = fitted(&text, duration, words);
    let id = p.alloc_cue_id();
    place_cue(
        &mut p.subtitles_mut(sheet_id)?[ti],
        Cue {
            id,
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
    sheet_id: &SheetId,
    id: CueId,
    speaker: Option<&str>,
    color: Option<&str>,
) -> Result<()> {
    let (ti, ci) = find(p, sheet_id, id)?;
    unlocked(p, sheet_id, ti)?;
    let color = match color.map(str::trim) {
        None => None,
        Some("") => Some(None),
        Some(c) => Some(Some(paint(c, "a cue color")?)),
    };
    let speaker = speaker
        .map(str::trim)
        .map(|s| (!s.is_empty()).then(|| p.speakers.key_for(s)));
    let c = &mut p.subtitles_mut(sheet_id)?[ti].cues[ci];
    if let Some(s) = speaker {
        c.speaker = s;
    }
    if let Some(col) = color {
        c.color = col;
    }
    Ok(())
}

pub fn match_speaker(p: &mut Project, sheet_id: &SheetId, id: CueId) -> Result<Vec<CueId>> {
    let (ti, ci) = find(p, sheet_id, id)?;
    unlocked(p, sheet_id, ti)?;
    let like = p.subtitles(sheet_id)[ti].cues[ci].clone();
    let Some(who) = like.speaker.clone() else {
        return Err(Error::invalid(format!("{id} has no speaker")));
    };
    if let Some(color) = &like.color {
        p.speakers.colors.insert(who.clone(), color.clone());
    }
    let mut changed = Vec::new();
    for c in &mut p.subtitles_mut(sheet_id)?[ti].cues {
        if c.speaker.as_deref() == Some(who.as_str())
            && (c.place != like.place || c.color.is_some())
        {
            c.place = like.place;
            c.color = None;
            changed.push(c.id);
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

pub fn set_words(p: &mut Project, sheet_id: &SheetId, ti: usize, ci: usize, words: Vec<i64>) {
    let Ok(tracks) = p.subtitles_mut(sheet_id) else {
        return;
    };
    let c = &mut tracks[ti].cues[ci];
    let next = fitted(&c.text, c.duration, words);
    let keep = if c.has_times() && c.times().len() != next.len() {
        Vec::new()
    } else {
        std::mem::take(&mut c.words)
    };
    c.words = store_times(&next, &keep);
}

pub fn set_word_style(
    p: &mut Project,
    sheet_id: &SheetId,
    id: CueId,
    index: usize,
    style: SubtitleStyle,
) -> Result<()> {
    let (ti, ci) = find(p, sheet_id, id)?;
    unlocked(p, sheet_id, ti)?;
    let bold = style.bold;
    let mut style = checked_style(&style)?;
    style.bold = bold;
    let style = (!style.is_empty()).then_some(style);
    let c = &mut p.subtitles_mut(sheet_id)?[ti].cues[ci];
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

#[allow(clippy::too_many_arguments)]
pub fn set_cue(
    p: &mut Project,
    sheet_id: &SheetId,
    id: CueId,
    text: Option<&str>,
    start: Option<i64>,
    end: Option<i64>,
    place: Option<Place>,
    words: Option<Vec<i64>>,
) -> Result<Words> {
    let (ti, ci) = find(p, sheet_id, id)?;
    unlocked(p, sheet_id, ti)?;
    let c = &mut p.subtitles_mut(sheet_id)?[ti].cues[ci];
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
    p.subtitles_mut(sheet_id)?[ti].sort();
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

fn take(p: &mut Project, sheet_id: &SheetId, ids: &[CueId]) -> Result<Vec<(usize, Cue)>> {
    let at = places(p, sheet_id, ids);
    for id in ids {
        unlocked(p, sheet_id, find_in(&at, *id)?.0)?;
    }
    let doomed: HashSet<CueId> = at.into_keys().collect();
    let mut taken = Vec::new();
    for (ti, t) in p.subtitles_mut(sheet_id)?.iter_mut().enumerate() {
        let (out, keep): (Vec<Cue>, Vec<Cue>) = std::mem::take(&mut t.cues)
            .into_iter()
            .partition(|c| doomed.contains(&c.id));
        t.cues = keep.into();
        taken.extend(out.into_iter().map(|c| (ti, c)));
    }
    Ok(taken)
}

pub fn move_cues(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[CueId],
    by: Option<i64>,
    to: Option<i64>,
    track: Option<SubtitleTrackId>,
) -> Result<()> {
    if ids.is_empty() {
        return Err(Error::usage("no cues to move"));
    }
    let dest = match track {
        Some(id) => {
            let i = index(p, sheet_id, id)?;
            unlocked(p, sheet_id, i)?;
            Some(i)
        }
        None => None,
    };
    let mut first = i64::MAX;
    let at = places(p, sheet_id, ids);
    for id in ids {
        let (ti, ci) = find_in(&at, *id)?;
        first = first.min(p.subtitles(sheet_id)[ti].cues[ci].start);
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
    for (ti, mut c) in take(p, sheet_id, ids)? {
        c.start += delta;
        landing.entry(dest.unwrap_or(ti)).or_default().push(c);
    }
    for (ti, cues) in landing {
        place_cues(&mut p.subtitles_mut(sheet_id)?[ti], cues);
    }
    Ok(())
}

fn paste_track(p: &mut Project, sheet_id: &SheetId, from: SubtitleSlot) -> Result<usize> {
    let tracks = p.subtitles(sheet_id);
    if tracks.get(from.index()).is_some_and(|t| t.destination) {
        return Ok(from.index());
    }
    if let Some(i) = tracks.iter().position(|t| t.destination) {
        return Ok(i);
    }
    add_shown_track(p, sheet_id, None)
}

pub(crate) fn overwrite(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    parts: impl IntoIterator<Item = (i64, i64)>,
) {
    let Ok(tracks) = p.subtitles_mut(sheet_id) else {
        return;
    };
    let mut row = Row::take(&mut tracks[ti]);
    for (from, to) in parts {
        row.clear(p, from, to);
    }
    if let Ok(tracks) = p.subtitles_mut(sheet_id) {
        row.back(&mut tracks[ti]);
    }
}

pub fn paste_cues(
    p: &mut Project,
    sheet_id: &SheetId,
    copied: &Copied<Vec<TrackCue>>,
    at: i64,
) -> Result<Vec<CueId>> {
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
        let ti = paste_track(p, sheet_id, c.track)?;
        unlocked(p, sheet_id, ti)?;
        let start = at + c.cue.start - first;
        let row = match rows.entry(ti) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(Row::take(&mut p.subtitles_mut(sheet_id)?[ti])),
        };
        row.clear(p, start, start + c.cue.duration);
        let id = p.alloc_cue_id();
        let mut cue = c.cue.clone();
        cue.id = id;
        cue.start = start;
        row.put(cue);
        ids.push(id);
    }
    for (ti, row) in rows {
        row.back(&mut p.subtitles_mut(sheet_id)?[ti]);
    }
    Ok(ids)
}

pub fn remove_cues(p: &mut Project, sheet_id: &SheetId, ids: &[CueId]) -> Result<()> {
    if ids.is_empty() {
        return Err(Error::usage("no cues to remove"));
    }
    take(p, sheet_id, ids).map(drop)
}

pub(crate) fn cut_all(p: &mut Project, sheet_id: &SheetId, at: i64) {
    for ti in 0..p.subtitles(sheet_id).len() {
        let t = &p.subtitles(sheet_id)[ti];
        if t.locked {
            continue;
        }
        let across: Vec<usize> = (t.cues.iter().enumerate())
            .filter(|(_, c)| c.start < at && at < c.end())
            .map(|(ci, _)| ci)
            .collect();
        let mut rights = Vec::new();
        for ci in across {
            let mut left = p.subtitles(sheet_id)[ti].cues[ci].clone();
            rights.push(halve(p, &mut left, at));
            if let Ok(tracks) = p.subtitles_mut(sheet_id) {
                tracks[ti].cues[ci] = left;
            }
        }
        if let Ok(tracks) = p.subtitles_mut(sheet_id) {
            place_cues(&mut tracks[ti], rights);
        }
    }
}

pub fn split_cue(p: &mut Project, sheet_id: &SheetId, id: CueId, at: i64) -> Result<CueId> {
    let (ti, ci) = find(p, sheet_id, id)?;
    unlocked(p, sheet_id, ti)?;
    let c = &p.subtitles(sheet_id)[ti].cues[ci];
    if !(c.start < at && at < c.end()) {
        return Err(Error::invalid(format!(
            "{id} runs from frame {} to {}; it can't be split at {at}",
            c.start,
            c.end()
        )));
    }
    let mut left = c.clone();
    let right = halve(p, &mut left, at);
    let id = right.id;
    let t = &mut p.subtitles_mut(sheet_id)?[ti];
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

pub fn join_cues(p: &mut Project, sheet_id: &SheetId, ids: &[CueId]) -> Result<CueId> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let all = places(p, sheet_id, ids);
    for id in ids {
        let at = find_in(&all, *id)?;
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
    unlocked(p, sheet_id, ti)?;
    let mut cues: Vec<Cue> = found
        .iter()
        .map(|(_, ci)| p.subtitles(sheet_id)[ti].cues[*ci].clone())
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
    let ids: Vec<CueId> = cues.iter().map(|c| c.id).collect();
    take(p, sheet_id, &ids)?;
    let id = joined.id;
    place_cue(&mut p.subtitles_mut(sheet_id)?[ti], joined);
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
    sheet_id: &SheetId,
    read: Read,
    track: Option<SubtitleSlot>,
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
        Some(slot) => (slot.index() < p.subtitles(sheet_id).len()).then_some(slot.index()),
        None => p.subtitles(sheet_id).iter().position(|t| t.shown),
    };
    let ti = match existing {
        Some(ti) => {
            unlocked(p, sheet_id, ti)?;
            overwrite(
                p,
                sheet_id,
                ti,
                kept.iter().map(|&(_, (s, duration))| (s, s + duration)),
            );
            ti
        }
        None => {
            let ti = match track {
                Some(slot) => target(p, sheet_id, Some(slot))?,
                None => add_shown_track(p, sheet_id, None)?,
            };
            p.subtitles_mut(sheet_id)?[ti].language = read.language.clone();
            let style = &mut p.subtitles_mut(sheet_id)?[ti].style;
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
        let style = read_style(&p.subtitles(sheet_id)[ti].style, c.place, c.style);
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
    place_cues(&mut p.subtitles_mut(sheet_id)?[ti], cues);
    imported.track = Some(SubtitleTrack::place(ti));
    Ok(imported)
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

pub(crate) fn remap(p: &mut Project, sheet_id: &SheetId, map: impl Fn(i64) -> Option<i64>) {
    let mut extra: Vec<(usize, Cue)> = Vec::new();
    let Ok(tracks) = p.subtitles_mut(sheet_id) else {
        return;
    };
    for (ti, t) in tracks.iter_mut().enumerate() {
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
    placed_extra(p, sheet_id, extra);
}

pub(crate) fn shifted(p: &mut Project, sheet_id: &SheetId, map: impl Fn(i64) -> i64) {
    let Ok(tracks) = p.subtitles_mut(sheet_id) else {
        return;
    };
    for t in tracks.iter_mut().filter(|t| !t.locked) {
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
    pub(crate) fn cut(&mut self, p: &mut Project, sheet_id: &SheetId, (a, b): (i64, i64)) {
        if a < b {
            self.part(p, sheet_id, (a, b));
        }
    }

    pub(crate) fn split(&mut self, p: &mut Project, sheet_id: &SheetId, at: i64) {
        self.part(p, sheet_id, (at, at));
    }

    fn part(&mut self, p: &mut Project, sheet_id: &SheetId, span: (i64, i64)) {
        if self.0.is_empty() {
            self.0 = p.subtitles(sheet_id).iter().map(Open::of).collect();
        }
        for (ti, open) in self.0.iter_mut().enumerate() {
            if p.subtitles(sheet_id)[ti].locked {
                continue;
            }
            let Ok(tracks) = p.subtitles_mut(sheet_id) else {
                return;
            };
            for mut c in open.part(&mut tracks[ti].cues, span) {
                c.id = p.alloc_cue_id();
                open.made.push(c);
            }
        }
    }

    pub(crate) fn settle(self, p: &mut Project, sheet_id: &SheetId) {
        let Ok(tracks) = p.subtitles_mut(sheet_id) else {
            return;
        };
        for (t, open) in tracks.iter_mut().zip(self.0) {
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

pub fn within(tracks: &[SubtitleTrack], (a, b): (i64, i64)) -> Subtitles {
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

fn placed_extra(p: &mut Project, sheet_id: &SheetId, extra: Vec<(usize, Cue)>) {
    for (ti, mut c) in extra {
        c.id = p.alloc_cue_id();
        if let Ok(tracks) = p.subtitles_mut(sheet_id) {
            place_cue(&mut tracks[ti], c);
        }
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
