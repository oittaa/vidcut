use std::cmp::Ordering;
use std::ops::Range;

use serde::Serialize;
use serde_json::{Value, json};

use crate::analysis::{Listen, SoundMatch};
use crate::editor::Env;
use crate::error::{Error, Result};
use crate::model::TrackView;
use crate::model::{
    ADAPTIVE_MOST, AngleChoice, AngleStep, AngleSync, AngleTracks, Clip, ClipAudio, Compound,
    GroupClip, GroupRow, Marker, Marks, Media, MediaInfo, MulticamAudio, Project, SyncGroup, Track,
    TrackFormat, TrackKind,
};
use crate::ops::clip_markers::in_whole_file;
use crate::ops::{self, has_bin};
use crate::render::per_frame;
use crate::time::{Rational, format_timecode, rescale, timecode_frames};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SoundPair {
    pub a: String,
    pub b: String,
    pub shift: f64,
    pub score: f32,
    pub matched: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Layout {
    pub start_timecode: String,
    pub start: i64,
    pub frames: i64,
    pub rows: Vec<GroupRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unmatched: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<SoundPair>,
}

pub const SOUND_MATCH_SCORE: f32 = 12.0;

const SAME_LEVEL_DB: f32 = 0.01;

pub fn loudest_match(found: &[SoundMatch]) -> Option<SoundMatch> {
    let heard: Vec<&SoundMatch> = found
        .iter()
        .filter(|m| m.score >= SOUND_MATCH_SCORE)
        .collect();
    let Some(loudest) = heard.iter().map(|m| m.level).max_by(f32::total_cmp) else {
        return found
            .iter()
            .copied()
            .max_by(|p, q| p.score.total_cmp(&q.score));
    };
    heard
        .into_iter()
        .filter(|m| m.level >= loudest - SAME_LEVEL_DB)
        .max_by(|p, q| {
            p.overlap
                .total_cmp(&q.overlap)
                .then_with(|| p.level.total_cmp(&q.level))
                .then_with(|| p.score.total_cmp(&q.score))
                .then_with(|| p.shift.abs().total_cmp(&q.shift.abs()))
                .then_with(|| p.shift.total_cmp(&q.shift))
        })
        .copied()
}

const PICK_SECONDS: f64 = 5.0;

const LONGEST_GAP_SECONDS: f64 = 600.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyncClip {
    pub media: String,
    pub frames: i64,
    pub head: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyncRow {
    pub number: usize,
    pub camera: String,
    pub media: String,
    pub clips: Vec<SyncClip>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    #[serde(skip)]
    pub source: Option<f64>,
    pub active: bool,
}

type Placed<'a> = (&'a Media, i64, Range<i64>);

pub enum SyncOpen<'a> {
    Group(&'a SyncGroup),
    Files(Vec<&'a Media>),
}

pub fn timeline_frames(p: &Project, frames: i64) -> i64 {
    rescale(frames, p.settings.fps, p.fps())
}

fn file_frames(p: &Project, m: &Media) -> i64 {
    p.frames_of(m, p.settings.fps)
}

fn origin(p: &Project, m: &Media) -> i64 {
    m.timecode_at(p.settings.fps).floor() as i64
}

fn used(p: &Project, m: &Media, whole: bool) -> Range<i64> {
    if whole || m.is_still() {
        return 0..file_frames(p, m);
    }
    let (a, b) = p.marks_at(m, p.settings.fps);
    a..b
}

fn marked(p: &Project, m: &Media, k: &Marker) -> Option<Range<i64>> {
    let per = per_frame(m, p.settings.fps, p.settings.fps);
    (k.at < p.clip_frames(m)).then(|| in_whole_file(per, file_frames(p, m), k))
}

fn first_marker(p: &Project, m: &Media, part: &Range<i64>) -> i64 {
    m.markers
        .iter()
        .filter_map(|k| Some(marked(p, m, k)?.start))
        .filter(|at| part.contains(at))
        .min()
        .unwrap_or(part.start)
}

fn record_start(p: &Project, m: &Media, sync: AngleSync, part: &Range<i64>) -> i64 {
    let marks = p.marks_at(m, p.settings.fps);
    let mark = match sync {
        AngleSync::Timecode | AngleSync::Sound => return origin(p, m) + part.start,
        AngleSync::In => marks.0,
        AngleSync::Out => marks.1,
        AngleSync::Marker => first_marker(p, m, part),
    };
    part.start - mark
}

fn start_timecode(p: &Project, start: i64) -> String {
    let (fps, drop) = (p.settings.fps, p.settings.counts_drop_frame());
    format_timecode(start, fps, 0, drop)
}

pub fn visible(p: &Project, c: &GroupClip) -> i64 {
    p.media(&c.media).map_or(0, |m| file_frames(p, m)) - c.head - c.tail
}

pub fn row_file_at<'a>(p: &Project, row: &'a GroupRow, at: i64) -> Option<(&'a GroupClip, i64)> {
    row.clips
        .iter()
        .find(|c| c.at <= at && at < c.at + visible(p, c))
        .map(|c| (c, at - c.at + c.head))
}

pub fn row_camera(rows: &[GroupRow], i: usize) -> String {
    match &rows[i].camera {
        Some(name) => name.clone(),
        None => rows[..=i]
            .iter()
            .filter(|r| r.camera.is_none())
            .count()
            .to_string(),
    }
}

fn kept_clip(p: &Project, (m, _, part): &Placed<'_>, place: i64, start: i64) -> GroupClip {
    GroupClip {
        media: m.id.clone(),
        at: start,
        hidden: 0,
        head: part.start + start - place,
        tail: file_frames(p, m) - part.end,
    }
}

fn camera_row(
    p: &Project,
    placed: &[Placed<'_>],
    mut members: Vec<usize>,
    sync: AngleSync,
    dropped: &mut Vec<String>,
) -> GroupRow {
    let time = |i: usize| match sync {
        AngleSync::Sound => placed[i].1,
        _ => origin(p, placed[i].0) + placed[i].2.start,
    };
    let name = |i: usize| match sync {
        AngleSync::Sound => None,
        _ => Some(name_key(&placed[i].0.name)),
    };
    members.sort_by_cached_key(|i| (time(*i), name(*i), *i));
    let marked = match sync {
        AngleSync::Out => members.last(),
        _ => members.first(),
    };
    let by_mark = marked.map_or(0, |i| placed[*i].1 - time(*i));
    let camera = members.first().and_then(|i| placed[*i].0.camera.clone());
    let mut reach = i64::MIN;
    let mut clips = Vec::with_capacity(members.len());
    for i in members {
        let place = time(i) + by_mark;
        let end = place + placed[i].2.end - placed[i].2.start;
        let start = place.max(reach);
        if start >= end {
            dropped.push(placed[i].0.id.clone());
            continue;
        }
        reach = end;
        clips.push(kept_clip(p, &placed[i], place, start));
    }
    GroupRow {
        camera,
        locked: false,
        clips,
    }
}

fn rows_with_no_name(
    p: &Project,
    placed: &[Placed<'_>],
    mut members: Vec<usize>,
    sync: AngleSync,
) -> Vec<GroupRow> {
    match sync {
        AngleSync::Timecode => {
            members.sort_by_cached_key(|i| (placed[*i].1, name_key(&placed[*i].0.name), *i));
        }
        AngleSync::Marker => members
            .sort_by_cached_key(|i| (origin(p, placed[*i].0), name_key(&placed[*i].0.name), *i)),
        AngleSync::In | AngleSync::Out | AngleSync::Sound => {}
    }
    let alone = |clip: GroupClip| GroupRow {
        camera: None,
        locked: false,
        clips: vec![clip],
    };
    let (pictures, sounds): (Vec<usize>, Vec<usize>) = members
        .into_iter()
        .partition(|i| placed[*i].0.info.video.is_some());
    let mut rows: Vec<GroupRow> = Vec::with_capacity(pictures.len() + sounds.len());
    for i in pictures {
        let place = placed[i].1;
        let clip = kept_clip(p, &placed[i], place, place);
        let free = rows.iter_mut().find(|row| {
            sync == AngleSync::Timecode && row.clips.iter().all(|c| c.at + visible(p, c) <= place)
        });
        match free {
            Some(row) => row.clips.push(clip),
            None => rows.push(alone(clip)),
        }
    }
    for i in sounds {
        let place = placed[i].1;
        rows.push(alone(kept_clip(p, &placed[i], place, place)));
    }
    rows
}

fn ruled_rows(p: &Project, placed: &[Placed<'_>], sync: AngleSync) -> (Vec<GroupRow>, Vec<String>) {
    let mut named: Vec<(&str, Vec<usize>)> = Vec::new();
    let mut unnamed = Vec::new();
    for (i, (m, ..)) in placed.iter().enumerate() {
        match m.camera.as_deref() {
            None => unnamed.push(i),
            Some(camera) => match named.iter_mut().find(|(name, _)| *name == camera) {
                Some((_, members)) => members.push(i),
                None => named.push((camera, vec![i])),
            },
        }
    }
    named.sort_by(|a, b| camera_order(a.0, b.0));
    let mut dropped = Vec::new();
    let mut rows: Vec<GroupRow> = named
        .into_iter()
        .map(|(_, members)| camera_row(p, placed, members, sync, &mut dropped))
        .filter(|row| !row.clips.is_empty())
        .collect();
    rows.extend(rows_with_no_name(p, placed, unnamed, sync));
    (rows, dropped)
}

fn whole_files<'a>(p: &Project, files: &[&'a Media]) -> Vec<Placed<'a>> {
    files
        .iter()
        .map(|m| (*m, origin(p, m), 0..file_frames(p, m)))
        .collect()
}

pub fn layout(
    p: &Project,
    env: &dyn Env,
    ids: &[String],
    sync: AngleSync,
    full_extents: bool,
    listen: Listen,
) -> Result<Layout> {
    if ids.is_empty() {
        return Err(Error::usage("name the media of the angles"));
    }
    let mut placed: Vec<Placed<'_>> = Vec::with_capacity(ids.len());
    for id in ids {
        let m = p
            .pooled(id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        if placed.iter().any(|(seen, ..)| seen.id == m.id) {
            continue;
        }
        let part = used(p, m, full_extents);
        placed.push((m, record_start(p, m, sync, &part), part));
    }
    let (unmatched, pairs) = match sync {
        AngleSync::Sound => by_sound(p, env, &mut placed, listen)?,
        _ => Default::default(),
    };
    let (mut rows, dropped) = ruled_rows(p, &placed, sync);
    let parts = || rows.iter().flat_map(|r| &r.clips);
    let first = match sync {
        AngleSync::Sound => 0,
        _ => parts().map(|c| c.at).min().unwrap_or(0),
    };
    let last = parts().map(|c| c.at + visible(p, c)).max().unwrap_or(0);
    for clip in rows.iter_mut().flat_map(|r| &mut r.clips) {
        clip.at -= first;
    }
    let start = group_start(p, sync, first);
    Ok(Layout {
        start_timecode: start_timecode(p, start),
        start,
        frames: last - first,
        rows,
        dropped,
        unmatched,
        pairs,
    })
}

fn one_hour(p: &Project) -> i64 {
    let (fps, drop) = (p.settings.fps, p.settings.counts_drop_frame());
    timecode_frames(1, 0, 0, 0, fps, drop).unwrap_or(0)
}

fn group_start(p: &Project, sync: AngleSync, first: i64) -> i64 {
    match sync {
        AngleSync::Timecode => first,
        AngleSync::In | AngleSync::Out | AngleSync::Sound | AngleSync::Marker => one_hour(p),
    }
}

pub fn ruler_start(p: &Project, ids: &[String]) -> i64 {
    let starts = || {
        ids.iter()
            .filter_map(move |id| p.media(id))
            .map(move |m| origin(p, m))
    };
    if starts().all(|start| start == 0) {
        return one_hour(p);
    }
    starts().min().unwrap_or_default()
}

fn close_far_gaps(fps: Rational, spans: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let longest = (LONGEST_GAP_SECONDS * fps.as_f64()).round() as i64;
    let short = fps.as_f64().round() as i64;
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by_key(|i| spans[*i].0);
    let first = order.first().map_or(0, |i| spans[*i].0);
    let (mut hidden, mut reach) = (0, first);
    let mut shown = vec![(0, 0); spans.len()];
    for i in order {
        let (real, frames) = spans[i];
        if real - reach > longest {
            hidden += real - reach - short;
        }
        shown[i] = (real - first - hidden, hidden);
        reach = reach.max(real + frames);
    }
    shown
}

pub fn settle(p: &Project, rows: &mut [GroupRow]) {
    let spans: Vec<(i64, i64)> = rows
        .iter()
        .flat_map(|r| &r.clips)
        .map(|c| (c.at + c.hidden, visible(p, c)))
        .collect();
    let shown = close_far_gaps(p.settings.fps, &spans);
    let clips = rows.iter_mut().flat_map(|r| &mut r.clips);
    for (clip, (at, hidden)) in clips.zip(shown) {
        clip.at = at;
        clip.hidden = hidden;
    }
    for row in rows {
        row.clips.sort_by_key(|c| c.at + c.hidden);
    }
}

pub fn shift_clip(p: &Project, rows: &mut [GroupRow], media: &str, real: i64) {
    if let Some(c) = rows
        .iter_mut()
        .flat_map(|r| &mut r.clips)
        .find(|c| c.media == media)
    {
        c.at = real.max(0);
        c.hidden = 0;
    }
    settle(p, rows);
}

pub fn drop_clip(p: &Project, rows: &mut [GroupRow], media: &str) {
    let found = rows
        .iter_mut()
        .find_map(|r| Some((r.clips.iter().find(|c| c.media == media)?.clone(), r)));
    let Some((moved, row)) = found else {
        return;
    };
    let a = moved.at + moved.hidden;
    let b = a + visible(p, &moved);
    row.clips.retain_mut(|c| {
        let x = c.at + c.hidden;
        let y = x + visible(p, c);
        if c.media == media || y <= a || b <= x {
            return true;
        }
        if a <= x && b >= y {
            return false;
        }
        if a <= x {
            c.head += b - x;
            c.at = b;
            c.hidden = 0;
        } else {
            c.tail += y - a;
        }
        true
    });
    settle(p, rows);
}

pub fn lock_lined_up(rows: &mut [GroupRow], unmatched: &[String]) {
    for row in rows {
        row.locked = row.clips.iter().any(|c| !unmatched.contains(&c.media));
    }
}

fn by_sound(
    p: &Project,
    env: &dyn Env,
    placed: &mut [Placed<'_>],
    listen: Listen,
) -> Result<(Vec<String>, Vec<SoundPair>)> {
    let n = placed.len();
    let mut found = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            if let Some(s) = env.sound_match(placed[i].0, placed[j].0, listen)? {
                found.push((i, j, s));
            }
        }
    }
    found.sort_by(|a, b| b.2.score.total_cmp(&a.2.score));
    let mut party: Vec<usize> = (0..n).collect();
    let mut secs = vec![0.0f64; n];
    for (i, j, s) in found.iter().filter(|x| x.2.score >= SOUND_MATCH_SCORE) {
        let (keep, join) = (party[*i], party[*j]);
        if keep == join {
            continue;
        }
        let shift = s.shift + placed[*j].0.skipped() - placed[*i].0.skipped();
        let by = secs[*i] + shift - secs[*j];
        for k in 0..n {
            if party[k] == join {
                secs[k] += by;
                party[k] = keep;
            }
        }
    }
    let fps = p.settings.fps.as_f64();
    let mut base = 0;
    let mut unmatched = Vec::new();
    for k in 0..n {
        if party[k] == k && party.iter().filter(|o| **o == k).count() == 1 {
            placed[k].1 = placed[k].2.start;
            unmatched.push(placed[k].0.id.clone());
        }
        if !party[..k].contains(&party[k]) && party.iter().filter(|o| **o == party[k]).count() > 1 {
            let who = party[k];
            let least = (0..n)
                .filter(|o| party[*o] == who)
                .map(|o| secs[o])
                .fold(f64::INFINITY, f64::min);
            let mut end = base;
            for o in (0..n).filter(|o| party[*o] == who) {
                let at = base + ((secs[o] - least) * fps + 1e-6).round() as i64;
                placed[o].1 = at + placed[o].2.start;
                end = end.max(at + placed[o].2.end);
            }
            base = end + 1;
        }
    }
    let pairs = found
        .iter()
        .map(|(i, j, s)| SoundPair {
            a: placed[*i].0.id.clone(),
            b: placed[*j].0.id.clone(),
            shift: s.shift,
            score: s.score,
            matched: s.score >= SOUND_MATCH_SCORE,
        })
        .collect();
    Ok((unmatched, pairs))
}

fn checked_clip(p: &Project, ids: &[String], c: &GroupClip) -> Result<()> {
    if !ids.contains(&c.media) {
        return Err(Error::invalid(format!(
            "{} is not one of the files",
            c.media
        )));
    }
    if c.at < 0 || c.hidden < 0 {
        return Err(Error::invalid(format!(
            "{} can't start before the group",
            c.media
        )));
    }
    if c.head < 0 || c.tail < 0 {
        return Err(Error::invalid(format!(
            "{} can't lose fewer than no frames",
            c.media
        )));
    }
    if visible(p, c) <= 0 {
        return Err(Error::invalid(format!("{} has no frames left", c.media)));
    }
    Ok(())
}

fn by_hand(p: &Project, ids: &[String], rows: &[GroupRow]) -> Result<Vec<GroupRow>> {
    let mut seen: Vec<&str> = Vec::new();
    for row in rows {
        if row.clips.is_empty() {
            return Err(Error::invalid("a row of a synced group needs a file"));
        }
        for c in &row.clips {
            checked_clip(p, ids, c)?;
            if seen.contains(&c.media.as_str()) {
                return Err(Error::invalid(format!("{} is named twice", c.media)));
            }
            seen.push(&c.media);
        }
        let mut spans: Vec<(i64, i64, &str)> = row
            .clips
            .iter()
            .map(|c| (c.at + c.hidden, visible(p, c), c.media.as_str()))
            .collect();
        spans.sort_unstable();
        if let Some(pair) = spans.windows(2).find(|s| s[0].0 + s[0].1 > s[1].0) {
            return Err(Error::invalid(format!(
                "{} and {} overlap on one row",
                pair[0].2, pair[1].2
            )));
        }
    }
    if seen.is_empty() {
        return Err(Error::invalid("a synced group needs a file"));
    }
    let mut placed = rows.to_vec();
    settle(p, &mut placed);
    Ok(placed)
}

pub struct NewGroup<'a> {
    pub sync: AngleSync,
    pub rows: Option<&'a [GroupRow]>,
    pub name: String,
    pub bin: &'a str,
}

pub struct Created {
    pub id: String,
    pub unmatched: Vec<String>,
}

pub fn create(
    p: &mut Project,
    env: &dyn Env,
    ids: &[String],
    new: NewGroup<'_>,
) -> Result<Created> {
    let NewGroup {
        sync,
        rows,
        name,
        bin,
    } = new;
    if !has_bin(p, bin) {
        return Err(Error::not_found(format!(
            "no bin {bin:?}; add it with bins.add"
        )));
    }
    let (start, rows, unmatched) = match rows {
        Some(rows) => {
            layout(p, env, ids, AngleSync::Timecode, true, Listen::EveryChannel)?;
            (one_hour(p), by_hand(p, ids, rows)?, Vec::new())
        }
        None => {
            let lined_up = layout(p, env, ids, sync, true, Listen::EveryChannel)?;
            let mut rows = lined_up.rows;
            lock_lined_up(&mut rows, &lined_up.unmatched);
            (lined_up.start, rows, lined_up.unmatched)
        }
    };
    let dropped = ids.iter().filter(|id| !holds(&rows, id)).cloned().collect();
    let id = p.new_group_id();
    p.groups.push(SyncGroup {
        id: id.clone(),
        name,
        bin: bin.to_string(),
        start,
        rows,
        dropped,
    });
    Ok(Created { id, unmatched })
}

pub struct NewClip<'a> {
    pub sync: AngleSync,
    pub full_extents: bool,
    pub name: Option<&'a str>,
    pub bin: &'a str,
    pub audio: MulticamAudio,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MulticamTrack {
    pub format: TrackFormat,
    pub angle: Option<u32>,
    pub channels: Vec<u32>,
}

pub fn angle_name(n: usize) -> String {
    format!("Angle {n}")
}

fn clip_name(p: &Project, name: Option<&str>) -> String {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => {
            let made = p.compounds.iter().filter(|k| k.multicam).count();
            format!("Multicam Clip {}", made + 1)
        }
    }
}

fn copied_markers(p: &mut Project, m: &Media) -> Vec<Marker> {
    m.markers
        .iter()
        .filter_map(|k| {
            let on = marked(p, m, k)?;
            Some(Marker {
                id: p.alloc_marker_id(),
                at: on.start,
                duration: on.end - on.start,
                ..k.clone()
            })
        })
        .collect()
}

pub(crate) type Stream = (u32, Vec<u32>, Vec<u32>);

pub(crate) fn streams_of(info: &MediaInfo, channels: &[u32]) -> Vec<Stream> {
    let mut out: Vec<Stream> = Vec::new();
    for (slot, &ch) in channels.iter().enumerate() {
        let Some((stream, ch)) = info.of_embedded(ch + 1) else {
            continue;
        };
        match out.iter_mut().find(|s| s.0 == stream) {
            Some((_, channels, slots)) => {
                channels.push(ch);
                slots.push(slot as u32);
            }
            None => out.push((stream, vec![ch], vec![slot as u32])),
        }
    }
    out
}

fn embedded_tracks(m: &Media) -> Vec<(TrackFormat, Vec<u32>)> {
    let mut offsets = Vec::with_capacity(m.info.audio.len());
    let mut acc = 0u32;
    for a in &m.info.audio {
        offsets.push(acc);
        acc += u32::from(a.channels);
    }
    m.info
        .sound_tracks()
        .into_iter()
        .map(|t| {
            let base = offsets.get(t.stream as usize).copied().unwrap_or(0);
            let chs: Vec<u32> = if t.channels.is_empty() {
                let n = m
                    .info
                    .audio
                    .get(t.stream as usize)
                    .map_or(t.format.channels() as u32, |a| u32::from(a.channels));
                (0..n).map(|c| base + c).collect()
            } else {
                t.channels.iter().map(|&c| base + c).collect()
            };
            (t.format, chs)
        })
        .collect()
}

fn angle_tracks(p: &mut Project, n: usize, row: &GroupRow, link: &mut u32) -> [Track; 2] {
    let mut picture = Track::new(format!("V{n}"), TrackKind::Video);
    let mut sound = Track::new(format!("A{n}"), TrackKind::Audio);
    picture.name = Some(angle_name(n));
    sound.name = Some(angle_name(n));
    let mut max_channels = 0u32;
    for c in &row.clips {
        let Some(m) = p.media(&c.media).cloned() else {
            continue;
        };
        let embedded = m.info.embedded_count();
        max_channels = max_channels.max(embedded);
        let heard = (embedded > 0)
            .then(|| m.info.sound_tracks().into_iter().next())
            .flatten();
        let seen = m.info.video.is_some();
        let shared = (seen && heard.is_some()).then(|| {
            *link += 1;
            *link
        });
        let span = (c.at, visible(p, c));
        if seen {
            let mut clip = ops::block_clip(p.alloc_clip_id(), span, None, None, false);
            clip.media = c.media.clone();
            clip.source_in = c.head;
            clip.link = shared;
            clip.markers = copied_markers(p, &m);
            picture.clips.push(clip);
        }
        if let Some(t) = heard {
            let mut clip = ops::block_clip(p.alloc_clip_id(), span, None, None, false);
            clip.media = c.media.clone();
            clip.source_in = c.head;
            clip.video = false;
            let mut audio = ClipAudio::of_track(&t);
            if m.info.audio.len() == 1
                && audio
                    .channels
                    .iter()
                    .enumerate()
                    .all(|(i, &ch)| ch == i as u32)
            {
                audio.channels.clear();
            }
            clip.audio = Some(audio);
            if m.info.audio.len() > 1 {
                clip.sound_channels = embedded_tracks(&m)
                    .into_iter()
                    .flat_map(|(_, chs)| chs)
                    .collect();
            }
            clip.link = shared;
            clip.markers = copied_markers(p, &m);
            sound.clips.push(clip);
        }
    }
    sound.format = match max_channels {
        0 => TrackFormat::Adaptive(2),
        ch => TrackFormat::Adaptive(ch.min(u32::from(ADAPTIVE_MOST)) as u8),
    };
    picture.sort();
    sound.sort();
    [picture, sound]
}

fn angle_source_tracks(p: &Project, track: TrackView<'_>) -> Vec<(TrackFormat, Vec<u32>)> {
    let mut layouts: Vec<Vec<(TrackFormat, Vec<u32>)>> = Vec::new();
    for c in &track.clips {
        let one = match p.media(&c.media) {
            Some(m) => embedded_tracks(m),
            None => vec![(track.format, (0..track.format.channels() as u32).collect())],
        };
        if !one.is_empty() {
            layouts.push(one);
        }
    }
    let Some(first) = layouts.first() else {
        return Vec::new();
    };
    if layouts.iter().all(|l| l == first) {
        first.clone()
    } else {
        let max_ch = layouts
            .iter()
            .map(|l| l.iter().map(|(f, _)| f.channels()).sum::<usize>())
            .max()
            .unwrap_or(0);
        (0..max_ch)
            .map(|ch| (TrackFormat::Mono, vec![ch as u32]))
            .collect()
    }
}

pub fn audio_layout(p: &Project, k: &Compound) -> Vec<MulticamTrack> {
    let tracks = p.compound_tracks(k);
    let count = tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video)
        .count()
        .max(tracks.iter().filter(|t| t.kind == TrackKind::Audio).count());
    let per_angle: Vec<Vec<(TrackFormat, Vec<u32>)>> = (1..=count)
        .map(|n| {
            tracks
                .iter()
                .find(|t| t.kind == TrackKind::Audio && t.number() == n)
                .map_or_else(Vec::new, |t| angle_source_tracks(p, t))
        })
        .collect();
    let build = |list: &[(TrackFormat, Vec<u32>)], angle: Option<u32>| -> Vec<MulticamTrack> {
        list.iter()
            .map(|(format, channels)| MulticamTrack {
                format: *format,
                angle,
                channels: channels.clone(),
            })
            .collect()
    };
    match k.multicam_audio {
        MulticamAudio::Source => {
            let non_empty: Vec<&Vec<(TrackFormat, Vec<u32>)>> =
                per_angle.iter().filter(|l| !l.is_empty()).collect();
            let Some(&first) = non_empty.first() else {
                return Vec::new();
            };
            if non_empty.iter().all(|l| *l == first) {
                build(first, None)
            } else {
                let max_ch = non_empty
                    .iter()
                    .map(|l| l.iter().map(|(f, _)| f.channels()).sum::<usize>())
                    .max()
                    .unwrap_or(0);
                (0..max_ch)
                    .map(|ch| MulticamTrack {
                        format: TrackFormat::Mono,
                        angle: None,
                        channels: vec![ch as u32],
                    })
                    .collect()
            }
        }
        MulticamAudio::Reference => per_angle
            .first()
            .map_or_else(Vec::new, |first| build(first, None)),
        MulticamAudio::Adaptive => {
            if per_angle.iter().all(Vec::is_empty) {
                Vec::new()
            } else {
                vec![MulticamTrack {
                    format: TrackFormat::Adaptive(2),
                    angle: None,
                    channels: vec![0, 1],
                }]
            }
        }
        MulticamAudio::All => {
            let mut out = Vec::new();
            for (i, list) in per_angle.iter().enumerate() {
                if list.is_empty() {
                    continue;
                }
                out.extend(build(list, Some(i as u32 + 1)));
            }
            out
        }
    }
}

pub fn new_clip(
    p: &mut Project,
    env: &dyn Env,
    ids: &[String],
    new: NewClip<'_>,
) -> Result<Created> {
    if !has_bin(p, new.bin) {
        return Err(Error::not_found(format!(
            "no bin {:?}; add it with bins.add",
            new.bin
        )));
    }
    let lined_up = layout(
        p,
        env,
        ids,
        new.sync,
        new.full_extents,
        Listen::FirstChannel,
    )?;
    if lined_up.frames < 1 {
        return Err(Error::invalid("the angles have no frames"));
    }
    let name = clip_name(p, new.name);
    let mut link = 0;
    let (mut pictures, mut sounds) = (Vec::new(), Vec::new());
    for (i, row) in lined_up.rows.iter().enumerate() {
        let [picture, sound] = angle_tracks(p, i + 1, row, &mut link);
        pictures.push(picture);
        sounds.push(sound);
    }
    if new.audio == MulticamAudio::Reference
        && let Some((first, rest)) = sounds.split_first_mut()
    {
        let ref_format = first.format;
        let ref_clips: Vec<Clip> = first.clips.iter().cloned().collect();
        for other in rest {
            other.format = ref_format;
            other.clips = ref_clips
                .iter()
                .map(|c| {
                    let mut cp = c.clone();
                    cp.id = p.alloc_clip_id();
                    cp.link = None;
                    cp
                })
                .collect();
        }
    }
    pictures.extend(sounds);
    let id = p.alloc_compound_id();
    let sequence_id = crate::otio::stack_id(&json!({
        "id": id,
        "name": name,
        "frames": lined_up.frames,
        "tracks": pictures,
    }));
    p.compounds.push(Compound {
        id: id.clone(),
        name,
        bin: new.bin.to_string(),
        removed: false,
        sequence_id,
        fps: p.settings.fps,
        drop_frame: p.settings.drop_frame,
        start_tc: lined_up.start,
        frames: lined_up.frames,
        tracks: pictures.into(),
        marks: Marks::default(),
        markers: Default::default(),
        kept_otio: None,
        multicam: true,
        multicam_audio: new.audio,
    });
    Ok(Created {
        id,
        unmatched: lined_up.unmatched,
    })
}

pub fn multicam_at(p: &Project, at: i64) -> Option<&Clip> {
    let under = |kind: TrackKind| {
        p.tracks
            .iter()
            .rev()
            .filter(move |t| t.kind == kind)
            .filter_map(move |t| t.clips.get(t.clip_at(at)?))
            .find(|c| angle_count(p, c).is_some())
    };
    under(TrackKind::Video).or_else(|| under(TrackKind::Audio))
}

pub fn angle_count(p: &Project, c: &Clip) -> Option<u32> {
    let k = p
        .clip_compound(c)
        .filter(|k| k.multicam && c.angle.is_some())?;
    let tracks = p.compound_tracks(k);
    let count = |kind| tracks.iter().filter(|t| t.kind == kind).count();
    let most = count(TrackKind::Video).max(count(TrackKind::Audio));
    u32::try_from(most).ok().filter(|n| *n > 0)
}

pub fn angle_names(p: &Project, c: &Clip) -> Vec<String> {
    let Some(k) = p.clip_compound(c).filter(|k| k.multicam) else {
        return Vec::new();
    };
    let count = angle_count(p, c).unwrap_or(0) as usize;
    let tracks = p.compound_tracks(k);
    (1..=count)
        .map(|n| {
            tracks
                .iter()
                .find(|t| t.number() == n && t.kind == TrackKind::Video)
                .or_else(|| tracks.iter().find(|t| t.number() == n))
                .and_then(|t| t.name.clone())
                .unwrap_or_else(|| angle_name(n))
        })
        .collect()
}

fn takes(tracks: AngleTracks, kind: TrackKind) -> bool {
    match tracks {
        AngleTracks::Both => true,
        AngleTracks::Video => kind == TrackKind::Video,
        AngleTracks::Audio => kind == TrackKind::Audio,
    }
}

fn switches_part(p: &Project, c: &Clip, kind: TrackKind, tracks: AngleTracks) -> bool {
    if !takes(tracks, kind) || angle_count(p, c).is_none() {
        return false;
    }
    !(kind == TrackKind::Audio
        && p.clip_compound(c)
            .is_some_and(|k| k.multicam && k.multicam_audio == MulticamAudio::All))
}

pub fn parts_at(p: &Project, at: i64, tracks: AngleTracks) -> Vec<String> {
    p.tracks
        .iter()
        .filter(|t| !t.locked && takes(tracks, t.kind))
        .filter_map(|t| (t.clips.under(at)).filter(|c| switches_part(p, c, t.kind, tracks)))
        .map(|c| c.id.clone())
        .collect()
}

fn checked(p: &Project, id: &str, angle: u32) -> Result<()> {
    let count = p.clip(id).and_then(|c| angle_count(p, c)).unwrap_or(0);
    match (1..=count).contains(&angle) {
        true => Ok(()),
        false => Err(Error::invalid(format!(
            "{id} has {count} angles, not angle {angle}"
        ))),
    }
}

fn set_angle(p: &mut Project, id: &str, angle: u32) {
    if let Some((ti, ci)) = p.find_clip(id) {
        p.tracks.clip_mut(ti, ci).angle = Some(angle);
    }
}

pub fn cut(p: &mut Project, angle: u32, at: i64, tracks: AngleTracks) -> Result<Vec<String>> {
    let ids = parts_at(p, at, tracks);
    if ids.is_empty() {
        return Err(Error::invalid(format!("no multicam clip at frame {at}")));
    }
    for id in &ids {
        checked(p, id, angle)?;
    }
    let mut shown = Vec::new();
    for id in ids {
        let piece = ops::split_clip(p, &id, &[at])?.pop().unwrap_or(id);
        set_angle(p, &piece, angle);
        shown.push(piece);
    }
    Ok(shown)
}

pub fn switch(
    p: &mut Project,
    choice: AngleChoice,
    ids: Vec<String>,
    tracks: AngleTracks,
) -> Result<Vec<String>> {
    let open = |p: &Project, c: &Clip, id: &str| {
        p.tracks
            .iter()
            .find(|t| t.clip(id).is_some())
            .is_some_and(|t| !t.locked && switches_part(p, c, t.kind, tracks))
    };
    let mut to = Vec::new();
    for id in ids {
        let Some(c) = p.clip(&id) else {
            continue;
        };
        let (Some(count), Some(now)) = (angle_count(p, c), c.angle) else {
            continue;
        };
        if !open(p, c, &id) {
            continue;
        }
        let angle = match choice {
            AngleChoice::Number(n) => n,
            AngleChoice::Step(AngleStep::Next) => now % count + 1,
            AngleChoice::Step(AngleStep::Previous) => (now + count - 2) % count + 1,
        };
        checked(p, &id, angle)?;
        to.push((id, angle));
    }
    if to.is_empty() {
        return Err(Error::invalid("no part of a multicam clip to switch"));
    }
    for (id, angle) in &to {
        set_angle(p, id, *angle);
    }
    Ok(to.into_iter().map(|(id, _)| id).collect())
}

fn holds(rows: &[GroupRow], media: &str) -> bool {
    rows.iter().flat_map(|r| &r.clips).any(|c| c.media == media)
}

fn store_rows(g: &mut SyncGroup, rows: Vec<GroupRow>) {
    let gone: Vec<String> = g
        .clips()
        .filter(|c| !holds(&rows, &c.media))
        .map(|c| c.media.clone())
        .collect();
    g.dropped.extend(gone);
    g.rows = rows;
}

pub fn set_rows(p: &mut Project, id: &str, rows: &[GroupRow]) -> Result<()> {
    let g = group_mut(p, id)?;
    let ids: Vec<String> = g.clips().map(|c| c.media.clone()).collect();
    let placed = by_hand(p, &ids, rows)?;
    store_rows(group_mut(p, id)?, placed);
    Ok(())
}

pub fn place(p: &mut Project, id: &str, media: &str, at: i64) -> Result<()> {
    let mut rows = group_mut(p, id)?.rows.clone();
    let row = rows
        .iter()
        .find(|r| r.clips.iter().any(|c| c.media == media))
        .ok_or_else(|| Error::not_found(format!("{media} is not in {id}")))?;
    if row.locked {
        return Err(Error::invalid(format!(
            "The row of {media} has the sync lock"
        )));
    }
    shift_clip(p, &mut rows, media, at);
    drop_clip(p, &mut rows, media);
    store_rows(group_mut(p, id)?, rows);
    Ok(())
}

pub fn group_mut<'a>(p: &'a mut Project, id: &str) -> Result<&'a mut SyncGroup> {
    p.groups
        .iter_mut()
        .find(|g| g.id == id)
        .ok_or_else(|| Error::not_found(format!("no synced group {id}")))
}

pub fn remove(p: &mut Project, id: &str) -> Result<()> {
    group_mut(p, id)?;
    p.groups.retain(|g| g.id != id);
    Ok(())
}

pub fn move_to_bin(p: &mut Project, id: &str, bin: &str) -> Result<()> {
    if !has_bin(p, bin) {
        return Err(Error::not_found(format!(
            "no bin {bin:?}; add it with bins.add"
        )));
    }
    group_mut(p, id)?.bin = bin.to_string();
    Ok(())
}

pub fn frames(p: &Project, g: &SyncGroup) -> i64 {
    g.clips().map(|c| c.at + visible(p, c)).max().unwrap_or(0)
}

fn name_key(name: &str) -> (Vec<(char, usize, String)>, String) {
    let low = name.to_lowercase();
    let mut chars = low.chars().peekable();
    let mut parts = Vec::new();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if !c.is_ascii_digit() {
            parts.push((c, 0, String::new()));
            continue;
        }
        let mut run = String::from(c);
        while let Some(d) = chars.next_if(char::is_ascii_digit) {
            run.push(d);
        }
        let value = run.trim_start_matches('0').to_string();
        parts.push(('0', value.len(), value));
    }
    (parts, name.to_string())
}

pub fn camera_order(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

fn groups_of<'a>(p: &'a Project, files: &[&Media]) -> Vec<&'a SyncGroup> {
    let mut groups: Vec<&SyncGroup> = Vec::new();
    for g in files.iter().filter_map(|m| p.group_of(&m.id)) {
        if !groups.iter().any(|seen| seen.id == g.id) {
            groups.push(g);
        }
    }
    groups
}

pub fn sync_clips_files<'a>(
    p: &'a Project,
    bin: &str,
    selected: &[String],
) -> Result<SyncOpen<'a>> {
    let shown = || {
        p.pool_media()
            .filter(move |m| bin.is_empty() || ops::within(&m.bin, bin))
    };
    let picked: Vec<&Media> = shown().filter(|m| selected.contains(&m.id)).collect();
    let files: Vec<&Media> = match picked.len() {
        0 => shown().collect(),
        1 => return Err(Error::invalid("Select two files or more, or none")),
        _ => picked,
    };
    let files: Vec<&Media> = files.into_iter().filter(|m| !m.is_still()).collect();
    let two_or_more = || Error::invalid("A sync needs two files or more");
    if files.len() < 2 {
        return Err(two_or_more());
    }
    if let [g] = groups_of(p, &files)[..]
        && files
            .iter()
            .all(|m| p.group_of(&m.id).is_some() || g.dropped.contains(&m.id))
    {
        return Ok(SyncOpen::Group(g));
    }
    let (rows, _) = ruled_rows(p, &whole_files(p, &files), AngleSync::Timecode);
    if rows.iter().flat_map(|r| &r.clips).count() < 2 {
        return Err(two_or_more());
    }
    Ok(SyncOpen::Files(files))
}

fn sync_row(
    p: &Project,
    rows: &[GroupRow],
    i: usize,
    at: i64,
    shown: Option<&str>,
    group: Option<&SyncGroup>,
) -> SyncRow {
    let row = &rows[i];
    let mut clips = Vec::with_capacity(row.clips.len());
    let mut under = None;
    for c in &row.clips {
        let Some(m) = p.media(&c.media) else {
            continue;
        };
        let start = ops::file_start_at(p, m, at, group);
        let head = timeline_frames(p, c.head);
        let frames = timeline_frames(p, c.head + visible(p, c)) - head;
        let shown = c.head..c.head + visible(p, c);
        if under.is_none()
            && let Some(s) = ops::synced_at(p, m, at, group).filter(|s| shown.contains(&s.offset))
        {
            let per = m.rate(p.settings.fps).over(p.fps()).as_f64();
            under = Some((c.media.clone(), s.frame, s.frame as f64 / per));
        }
        clips.push(SyncClip {
            media: c.media.clone(),
            frames,
            head,
            start: start.map(|s| s.floor() as i64 + head),
        });
    }
    let (media, frame, source) = match under {
        Some((media, frame, x)) => (media, Some(frame), Some(x)),
        None => (
            clips.first().map(|c| c.media.clone()).unwrap_or_default(),
            None,
            None,
        ),
    };
    SyncRow {
        number: i + 1,
        camera: row_camera(rows, i),
        media,
        active: clips.iter().any(|c| shown == Some(c.media.as_str())),
        clips,
        frame,
        source,
    }
}

fn group_at_playhead(p: &Project, at: i64) -> Option<&SyncGroup> {
    p.shown_clip(at).and_then(|c| p.group_of(&c.media))
}

fn group_of_bin<'a>(p: &'a Project, files: &[&Media], at: i64) -> Option<&'a SyncGroup> {
    let groups = groups_of(p, files);
    let listed = |g: &SyncGroup| groups.iter().any(|seen| seen.id == g.id);
    group_at_playhead(p, at)
        .filter(|g| listed(g))
        .or_else(|| p.groups.iter().rev().find(|g| listed(g)))
}

pub fn sync_rows(p: &Project, bin: &str, at: i64) -> Result<Vec<SyncRow>> {
    if !bin.is_empty() && !has_bin(p, bin) {
        return Err(Error::not_found(format!("no bin {bin:?}")));
    }
    let shown = p.shown_clip(at).map(|c| c.media.as_str());
    let files: Vec<&Media> = p
        .pool_media()
        .filter(|m| !m.is_still() && (bin.is_empty() || ops::within(&m.bin, bin)))
        .collect();
    let group = group_of_bin(p, &files, at);
    let rows: Vec<GroupRow> = match group {
        Some(g) => g
            .rows
            .iter()
            .map(|r| GroupRow {
                clips: r
                    .clips
                    .iter()
                    .filter(|c| files.iter().any(|m| m.id == c.media))
                    .cloned()
                    .collect(),
                ..r.clone()
            })
            .filter(|r| !r.clips.is_empty())
            .collect(),
        None => ruled_rows(p, &whole_files(p, &files), AngleSync::Timecode).0,
    };
    Ok((0..rows.len())
        .map(|i| sync_row(p, &rows, i, at, shown, group))
        .collect())
}

pub fn pick(p: &mut Project, media: &str, at: i64) -> Result<Marks> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    let frames = p.clip_frames(m);
    let group = group_at_playhead(p, at)
        .filter(|g| g.at_of(media).is_some())
        .or_else(|| p.group_of(media));
    let own = |t: i64| ops::synced_at(p, m, t, group).map(|s| s.frame);
    let here = own(at)
        .filter(|f| (0..frames).contains(f))
        .ok_or_else(|| Error::invalid(format!("{} has no frame at the playhead", m.name)))?;
    let end = p.end();
    let (a, b) = if at > end {
        let a = own(end).unwrap_or(here);
        (a, own(at - 1).map_or(here, |f| f + 1))
    } else {
        let length = (PICK_SECONDS * m.rate(p.settings.fps).as_f64()).round() as i64;
        (here, here + length)
    };
    let (a, b) = (a.max(0), b.min(frames));
    if a >= b {
        return Err(Error::invalid(format!(
            "{} has no frames before the playhead",
            m.name
        )));
    }
    ops::set_media_marks(p, media, None, Some(Some(a)), Some(Some(b)))?;
    Ok(Marks {
        mark_in: Some(a),
        mark_out: Some(b),
        audio: None,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GridFile {
    pub media: String,
    pub at: i64,
    pub frames: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GridCamera {
    pub label: String,
    pub files: Vec<GridFile>,
}

impl GridCamera {
    pub fn file_at(&self, at: i64) -> Option<&GridFile> {
        self.files
            .iter()
            .find(|f| (f.at..f.at + f.frames).contains(&at))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridPart {
    pub media: String,
    pub range: (i64, i64),
    pub lead: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SourceGrid {
    pub start: i64,
    pub frames: i64,
    pub count: usize,
    pub cameras: Vec<GridCamera>,
}

impl SourceGrid {
    pub fn camera_of(&self, media: &str) -> Option<&GridCamera> {
        self.cameras
            .iter()
            .find(|c| c.files.iter().any(|f| f.media == media))
    }

    pub fn shown(&self, at: i64) -> impl Iterator<Item = (usize, &GridCamera, &GridFile)> {
        self.cameras
            .iter()
            .enumerate()
            .filter_map(move |(i, c)| Some((i, c, c.file_at(at)?)))
    }

    pub fn part(&self, media: &str, marks: &Marks) -> Option<GridPart> {
        let file = self
            .cameras
            .iter()
            .flat_map(|c| &c.files)
            .find(|f| f.media == media)?;
        if marks.is_empty() {
            return Some(GridPart {
                media: media.to_string(),
                range: (0, file.frames),
                lead: 0,
            });
        }
        let a = marks.mark_in.unwrap_or(0) - file.at;
        let b = marks.mark_out.map_or(file.frames, |o| o - file.at);
        let range = (a.max(0), b.min(file.frames));
        (range.0 < range.1).then(|| GridPart {
            media: media.to_string(),
            range,
            lead: (-a).max(0),
        })
    }

    pub fn file_marks(&self, media: &str, marks: &Marks) -> Marks {
        let Some(file) = self
            .cameras
            .iter()
            .flat_map(|c| &c.files)
            .find(|f| f.media == media)
        else {
            return Marks::default();
        };
        Marks {
            mark_in: marks
                .mark_in
                .map(|i| (i - file.at).max(0))
                .filter(|i| *i < file.frames),
            mark_out: marks
                .mark_out
                .map(|o| o - file.at)
                .filter(|o| *o > 0)
                .map(|o| o.min(file.frames)),
            audio: None,
        }
    }
}

pub fn source_grid(p: &Project, media: &[String]) -> SourceGrid {
    let files: Vec<(&Media, i64, i64)> = media
        .iter()
        .filter_map(|id| p.media(id))
        .filter(|m| m.info.video.is_some())
        .map(|m| (m, m.timecode_at(p.fps()).floor() as i64, p.media_frames(m)))
        .filter(|(.., frames)| *frames > 0)
        .collect();
    let mut spans: Vec<(i64, i64)> = files.iter().map(|(_, s, n)| (*s, s + n)).collect();
    spans.sort_unstable();
    let mut closed: Vec<(i64, i64, i64)> = Vec::new();
    let mut frames = 0;
    for (a, b) in spans {
        match closed.last_mut() {
            Some((_, end, _)) if a <= *end => {
                let grown = b.max(*end);
                frames += grown - *end;
                *end = grown;
            }
            _ => {
                closed.push((a, b, frames));
                frames += b - a;
            }
        }
    }
    let place = |start: i64| {
        closed
            .iter()
            .find(|(a, b, _)| (*a..*b).contains(&start))
            .map_or(0, |(a, _, at)| at + start - a)
    };
    let mut named: Vec<(&str, Vec<GridFile>)> = Vec::new();
    let mut unnamed: Vec<GridFile> = Vec::new();
    for (m, start, n) in &files {
        let file = GridFile {
            media: m.id.clone(),
            at: place(*start),
            frames: *n,
        };
        match m.camera.as_deref() {
            Some(name) => match named.iter_mut().find(|(c, _)| *c == name) {
                Some((_, list)) => list.push(file),
                None => named.push((name, vec![file])),
            },
            None => unnamed.push(file),
        }
    }
    named.sort_by(|a, b| camera_order(a.0, b.0));
    let cameras = named
        .into_iter()
        .map(|(name, files)| GridCamera {
            label: format!("Camera {name}"),
            files,
        })
        .chain(unnamed.into_iter().enumerate().map(|(i, file)| GridCamera {
            label: format!("Camera {}", i + 1),
            files: vec![file],
        }))
        .collect();
    SourceGrid {
        start: closed.first().map_or(0, |(a, ..)| *a),
        frames,
        count: files.len(),
        cameras,
    }
}

pub fn group_json(p: &Project, g: &SyncGroup) -> Value {
    let mut v = json!({
        "id": g.id,
        "name": g.name,
        "start_timecode": start_timecode(p, g.start),
        "frames": frames(p, g),
        "rows": g.rows,
    });
    if !g.bin.is_empty() {
        v["bin"] = json!(g.bin);
    }
    if !g.dropped.is_empty() {
        v["dropped"] = json!(g.dropped);
    }
    v
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use crate::editor::Editor;
    use crate::model::{AudioInfo, MediaTags, Settings, StartTimecode, StreamTracks};
    use crate::otio::{Locations, export, import};
    use crate::request::Envelope;
    use crate::test_support::{FakeEnv, media_info};

    fn ok(ed: &mut Editor, env: &FakeEnv, method: &str, params: Value) -> Value {
        let req = Envelope::from_json(json!({ "method": method, "params": params })).unwrap();
        ed.apply(req, env, None).unwrap().result
    }

    fn add_file(ed: &mut Editor, env: &FakeEnv, path: &str) -> String {
        ok(ed, env, "media.add", json!({ "paths": [path] }))["media"][0]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn audio_stream(index: usize, channels: u16, tracks: StreamTracks) -> AudioInfo {
        AudioInfo {
            index: index as u32,
            codec: "pcm_s16le".into(),
            sample_rate: 48_000,
            channels,
            tracks,
            first_pts: 0.0,
            duration: 5.0,
        }
    }

    fn clip_info(streams: &[(u16, StreamTracks)]) -> crate::model::MediaInfo {
        let mut info = media_info(5.0, Rational::new(24, 1).unwrap(), false);
        info.audio = streams
            .iter()
            .enumerate()
            .map(|(i, &(ch, tr))| audio_stream(i, ch, tr))
            .collect();
        info
    }

    #[test]
    fn loudest_match_uses_0_01_db_threshold_and_longer_overlap() {
        let short_loud = SoundMatch {
            shift: 5.0,
            score: 30.0,
            level: -10.00,
            overlap: 5.0,
        };
        let long_quieter = SoundMatch {
            shift: 2.0,
            score: 30.0,
            level: -10.02,
            overlap: 8.0,
        };
        assert_eq!(
            loudest_match(&[short_loud, long_quieter]).unwrap().shift,
            5.0
        );
        let long_same = SoundMatch {
            shift: 2.0,
            score: 25.0,
            level: -10.005,
            overlap: 8.0,
        };
        assert_eq!(loudest_match(&[short_loud, long_same]).unwrap().shift, 2.0);
        assert_eq!(loudest_match(&[long_same, short_loud]).unwrap().shift, 2.0);
    }

    #[test]
    fn multicam_subtracks_use_adaptive_k_and_empty_adaptive_2() {
        let mut env = FakeEnv::default();
        let specs: [(&str, &[(u16, StreamTracks)]); 7] = [
            ("a_m1.mov", &[(1, StreamTracks::One)]),
            ("b_st.mov", &[(2, StreamTracks::One)]),
            (
                "c_m2.mov",
                &[(1, StreamTracks::One), (1, StreamTracks::One)],
            ),
            (
                "d_st2.mov",
                &[(2, StreamTracks::One), (2, StreamTracks::One)],
            ),
            ("e_s51.mov", &[(6, StreamTracks::FiveOne)]),
            (
                "f_st4.mov",
                &[
                    (2, StreamTracks::One),
                    (2, StreamTracks::One),
                    (2, StreamTracks::One),
                    (2, StreamTracks::One),
                ],
            ),
            ("g_nosound.mov", &[]),
        ];
        for (name, streams) in specs {
            env.files.insert(PathBuf::from(name), clip_info(streams));
        }
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let mut ids = Vec::new();
        for (name, _) in specs {
            ids.push(add_file(&mut ed, &env, name));
        }
        let made = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": ids, "sync": "timecode" }),
        );
        let cid = made["compound"].as_str().unwrap();
        let k = ed.project().compound(cid).unwrap();
        let audio: Vec<(TrackFormat, usize)> = k
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .map(|t| (t.format, t.clips.len()))
            .collect();
        assert_eq!(
            audio,
            vec![
                (TrackFormat::Adaptive(1), 1),
                (TrackFormat::Adaptive(2), 1),
                (TrackFormat::Adaptive(2), 1),
                (TrackFormat::Adaptive(4), 1),
                (TrackFormat::Adaptive(6), 1),
                (TrackFormat::Adaptive(8), 1),
                (TrackFormat::Adaptive(2), 0),
            ]
        );
    }

    #[test]
    fn multicam_source_audio_keeps_homogeneous_and_collapses_mixed_to_mono() {
        let mut env = FakeEnv::default();
        env.files.insert(
            PathBuf::from("st1.mov"),
            clip_info(&[(2, StreamTracks::One)]),
        );
        env.files.insert(
            PathBuf::from("st2.mov"),
            clip_info(&[(2, StreamTracks::One)]),
        );
        env.files.insert(
            PathBuf::from("mono.mov"),
            clip_info(&[(1, StreamTracks::One)]),
        );
        env.files
            .insert(PathBuf::from("nosound.mov"), clip_info(&[]));
        env.files.insert(
            PathBuf::from("s51.mov"),
            clip_info(&[(6, StreamTracks::FiveOne)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let (st1, st2, mono, nosound, s51) = (
            add_file(&mut ed, &env, "st1.mov"),
            add_file(&mut ed, &env, "st2.mov"),
            add_file(&mut ed, &env, "mono.mov"),
            add_file(&mut ed, &env, "nosound.mov"),
            add_file(&mut ed, &env, "s51.mov"),
        );
        let layout_of = |ed: &mut Editor, media: Value| {
            let cid = ok(ed, &env, "multicam.clip", json!({ "media": media }))["compound"]
                .as_str()
                .unwrap()
                .to_string();
            let k = ed.project().compound(&cid).unwrap();
            audio_layout(ed.project(), k)
        };
        assert_eq!(
            layout_of(&mut ed, json!([st1, st2])),
            vec![MulticamTrack {
                format: TrackFormat::Stereo,
                angle: None,
                channels: vec![0, 1],
            }]
        );
        assert_eq!(
            layout_of(&mut ed, json!([st1, nosound])),
            vec![MulticamTrack {
                format: TrackFormat::Stereo,
                angle: None,
                channels: vec![0, 1],
            }]
        );
        assert_eq!(
            layout_of(&mut ed, json!([mono, st1])),
            vec![
                MulticamTrack {
                    format: TrackFormat::Mono,
                    angle: None,
                    channels: vec![0],
                },
                MulticamTrack {
                    format: TrackFormat::Mono,
                    angle: None,
                    channels: vec![1],
                },
            ]
        );
        let mixed = layout_of(&mut ed, json!([s51, st1, nosound, mono]));
        assert_eq!(mixed.len(), 6);
        assert!(mixed.iter().all(|t| t.format == TrackFormat::Mono));
        assert_eq!(
            mixed.iter().map(|t| t.channels.clone()).collect::<Vec<_>>(),
            vec![vec![0], vec![1], vec![2], vec![3], vec![4], vec![5]]
        );
    }

    #[test]
    fn multicam_reference_audio_copies_angle_one() {
        let mut env = FakeEnv::default();
        env.files.insert(
            PathBuf::from("a_s51.mov"),
            clip_info(&[(6, StreamTracks::FiveOne)]),
        );
        env.files
            .insert(PathBuf::from("b_nosound.mov"), clip_info(&[]));
        env.files.insert(
            PathBuf::from("c_st.mov"),
            clip_info(&[(2, StreamTracks::One)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let (s51, st, nosound) = (
            add_file(&mut ed, &env, "a_s51.mov"),
            add_file(&mut ed, &env, "c_st.mov"),
            add_file(&mut ed, &env, "b_nosound.mov"),
        );
        let ref_id = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&s51, &st, &nosound], "audio": "reference" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        let ref_k = ed.project().compound(&ref_id).unwrap();
        let ref_audio_tracks: Vec<(TrackFormat, String)> = ref_k
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .map(|t| (t.format, t.clips[0].media.clone()))
            .collect();
        assert_eq!(
            ref_audio_tracks,
            vec![
                (TrackFormat::Adaptive(6), s51.clone()),
                (TrackFormat::Adaptive(6), s51.clone()),
                (TrackFormat::Adaptive(6), s51),
            ]
        );
        assert_eq!(
            audio_layout(ed.project(), ref_k),
            vec![MulticamTrack {
                format: TrackFormat::FiveOne,
                angle: None,
                channels: vec![0, 1, 2, 3, 4, 5],
            }]
        );
    }

    #[test]
    fn multicam_adaptive_and_all_audio_modes() {
        let mut env = FakeEnv::default();
        env.files.insert(
            PathBuf::from("a_s51.mov"),
            clip_info(&[(6, StreamTracks::FiveOne)]),
        );
        env.files
            .insert(PathBuf::from("b_nosound.mov"), clip_info(&[]));
        env.files.insert(
            PathBuf::from("c_st.mov"),
            clip_info(&[(2, StreamTracks::One)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let (s51, st, nosound) = (
            add_file(&mut ed, &env, "a_s51.mov"),
            add_file(&mut ed, &env, "c_st.mov"),
            add_file(&mut ed, &env, "b_nosound.mov"),
        );
        let adap_id = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&s51, &st], "audio": "adaptive" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            audio_layout(ed.project(), ed.project().compound(&adap_id).unwrap()),
            vec![MulticamTrack {
                format: TrackFormat::Adaptive(2),
                angle: None,
                channels: vec![0, 1],
            }]
        );
        let all_id = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&s51, &nosound, &st], "audio": "all" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            audio_layout(ed.project(), ed.project().compound(&all_id).unwrap()),
            vec![
                MulticamTrack {
                    format: TrackFormat::FiveOne,
                    angle: Some(1),
                    channels: vec![0, 1, 2, 3, 4, 5],
                },
                MulticamTrack {
                    format: TrackFormat::Stereo,
                    angle: Some(3),
                    channels: vec![0, 1],
                },
            ]
        );
    }

    #[test]
    fn multicam_deep_copies_source_markers_to_video_and_audio_subtracks() {
        let mut env = FakeEnv::default();
        let mut info = clip_info(&[(2, StreamTracks::One)]);
        info.timecode = Some(StartTimecode {
            count: 86_400,
            rate: Rational::new(24, 1).unwrap(),
            drop_frame: false,
        });
        env.files.insert(PathBuf::from("a.mov"), info);
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let id = add_file(&mut ed, &env, "a.mov");
        let k1 = ok(
            &mut ed,
            &env,
            "markers.add",
            json!({ "media": &id, "at": "10f", "name": "Sync", "color": "blue" }),
        )["marker"]
            .as_str()
            .unwrap()
            .to_string();
        ok(
            &mut ed,
            &env,
            "markers.add",
            json!({ "media": &id, "at": "40f", "name": "Note", "color": "red" }),
        );
        let cid = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&id], "name": "MC" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        ok(&mut ed, &env, "markers.remove", json!({ "marker": k1 }));
        ok(
            &mut ed,
            &env,
            "markers.add",
            json!({ "media": &id, "at": "80f", "name": "Later" }),
        );
        let k = ed.project().compound(&cid).unwrap();
        assert!(k.markers.is_empty());
        let v_marks: Vec<(&str, i64)> = k
            .tracks
            .at(0)
            .clips
            .at(0)
            .markers
            .iter()
            .map(|m| (m.name.as_str(), m.at))
            .collect();
        let a_marks: Vec<(&str, i64)> = k
            .tracks
            .at(1)
            .clips
            .at(0)
            .markers
            .iter()
            .map(|m| (m.name.as_str(), m.at))
            .collect();
        assert_eq!(v_marks, vec![("Sync", 10), ("Note", 40)]);
        assert_eq!(a_marks, vec![("Sync", 10), ("Note", 40)]);
        ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
        let doc = export(ed.project(), "T", None, Locations::Absolute).unwrap();
        let stack = &doc["tracks"]["children"][0]["children"][0];
        let v_otio_marks = stack["children"][0]["children"][0]["markers"]
            .as_array()
            .unwrap();
        assert_eq!(v_otio_marks.len(), 2);
        assert_eq!(
            v_otio_marks[0]["marked_range"]["start_time"]["value"].as_f64(),
            Some(86410.0)
        );
        assert_eq!(
            v_otio_marks[1]["marked_range"]["start_time"]["value"].as_f64(),
            Some(86440.0)
        );
    }

    #[test]
    fn multicam_otio_stack_names_channels_and_round_trip() {
        let mut env = FakeEnv::default();
        env.files
            .insert(PathBuf::from("a.mov"), clip_info(&[(2, StreamTracks::One)]));
        env.files
            .insert(PathBuf::from("b.mov"), clip_info(&[(1, StreamTracks::One)]));
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let a = add_file(&mut ed, &env, "a.mov");
        let b = add_file(&mut ed, &env, "b.mov");
        let all_id = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&a, &b], "name": "Show", "audio": "all" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        ok(&mut ed, &env, "edit.append", json!({ "compound": &all_id }));
        let doc = export(ed.project(), "T", None, Locations::Absolute).unwrap();
        let tracks = doc["tracks"]["children"].as_array().unwrap();
        let v_stack = &tracks[0]["children"][0];
        let a1_stack = &tracks[1]["children"][0];
        let a2_stack = &tracks[2]["children"][0];
        assert_eq!(v_stack["name"].as_str(), Some("Show - Angle 1"));
        assert_eq!(a1_stack["name"].as_str(), Some("Show"));
        assert_eq!(a2_stack["name"].as_str(), Some("Show"));
        assert_eq!(
            a1_stack["metadata"]["Resolve_OTIO"]["Channels"],
            json!([
                { "Source Channel ID": 0, "Source Track ID": 0 },
                { "Source Channel ID": 1, "Source Track ID": 0 },
            ])
        );
        assert_eq!(
            a2_stack["metadata"]["Resolve_OTIO"]["Channels"],
            json!([{ "Source Channel ID": 0, "Source Track ID": 0 }])
        );
        let imported = import(&doc, None).unwrap();
        let audio_clips: Vec<_> = imported.clips.iter().filter(|c| !c.clip.video).collect();
        assert_eq!(audio_clips.len(), 2);
        assert_eq!(
            (audio_clips[0]
                .compound
                .as_ref()
                .and_then(|k| k.own.as_ref()))
            .map(|k| k.multicam_audio),
            Some(MulticamAudio::All)
        );
        assert_eq!(audio_clips[0].clip.sound_channels, vec![0, 1]);
        assert_eq!(audio_clips[1].clip.sound_channels, vec![0]);
    }

    #[test]
    fn media_add_populates_tags_and_groups_multicam_by_camera() {
        let mut env = FakeEnv::default();
        env.files.insert(
            PathBuf::from("c1.mov"),
            clip_info(&[(2, StreamTracks::One)]),
        );
        env.files.insert(
            PathBuf::from("c2.mov"),
            clip_info(&[(2, StreamTracks::One)]),
        );
        env.tags.insert(
            PathBuf::from("c1.mov"),
            MediaTags {
                camera: Some("B".into()),
                reel: None,
                scene: Some("4A".into()),
                take: Some("2".into()),
                comment: Some("Wide".into()),
            },
        );
        env.tags.insert(
            PathBuf::from("c2.mov"),
            MediaTags {
                camera: Some("A".into()),
                ..Default::default()
            },
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let id1 = add_file(&mut ed, &env, "c1.mov");
        let id2 = add_file(&mut ed, &env, "c2.mov");
        let m1 = ed.project().media(&id1).unwrap();
        assert_eq!(m1.camera.as_deref(), Some("B"));
        assert_eq!(m1.scene.as_deref(), Some("4A"));
        assert_eq!(m1.take.as_deref(), Some("2"));
        assert_eq!(m1.comment.as_deref(), Some("Wide"));
        let laid = layout(
            ed.project(),
            &env,
            &[id1, id2],
            AngleSync::Timecode,
            false,
            Listen::FirstChannel,
        )
        .unwrap();
        assert_eq!(laid.rows[0].camera.as_deref(), Some("A"));
        assert_eq!(laid.rows[1].camera.as_deref(), Some("B"));
    }

    #[test]
    fn multicam_adaptive_multistream_plan_routes_streams_to_distinct_slots() {
        let mut env = FakeEnv::default();
        env.files.insert(
            PathBuf::from("m2.mov"),
            clip_info(&[(1, StreamTracks::One), (1, StreamTracks::One)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let id = add_file(&mut ed, &env, "m2.mov");
        let cid = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&id], "audio": "adaptive" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
        let plan = crate::render::flatten(ed.project(), 0, ed.project().end()).unwrap();
        let mix = plan.audio[0][0].mix().expect("the mix of the angle");
        let heard: Vec<(u32, Vec<u32>, Vec<u32>)> = mix
            .audio
            .iter()
            .filter_map(|lane| {
                let file = lane.iter().find_map(crate::render::AudioPiece::file)?;
                let h = file.heard.as_ref()?;
                Some((file.stream, h.channels.clone(), h.slots.clone()))
            })
            .collect();
        assert_eq!(heard, vec![(0, vec![0], vec![0]), (1, vec![0], vec![1])]);
    }

    #[test]
    fn multicam_direct_audio_track_placement_populates_angle_and_channels() {
        let mut env = FakeEnv::default();
        env.files
            .insert(PathBuf::from("a_nosound.mov"), clip_info(&[]));
        env.files.insert(
            PathBuf::from("b_st.mov"),
            clip_info(&[(2, StreamTracks::One)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let a = add_file(&mut ed, &env, "a_nosound.mov");
        let b = add_file(&mut ed, &env, "b_st.mov");
        let cid = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&a, &b], "audio": "all" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        ok(
            &mut ed,
            &env,
            "edit.append",
            json!({ "compound": &cid, "track": "A1" }),
        );
        let c = &ed.project().track("A1").unwrap().clips[0];
        assert!(!c.video);
        assert_eq!(c.angle, Some(2));
        assert_eq!(c.sound_channels, vec![0, 1]);
    }

    #[test]
    fn multicam_all_mode_cut_and_switch_preserve_per_angle_audio_tracks() {
        let mut env = FakeEnv::default();
        env.files.insert(
            PathBuf::from("a_st.mov"),
            clip_info(&[(2, StreamTracks::One)]),
        );
        env.files.insert(
            PathBuf::from("b_mono.mov"),
            clip_info(&[(1, StreamTracks::One)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let a = add_file(&mut ed, &env, "a_st.mov");
        let b = add_file(&mut ed, &env, "b_mono.mov");
        let cid = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&a, &b], "audio": "all" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
        ok(
            &mut ed,
            &env,
            "multicam.cut",
            json!({ "angle": 2, "at": "50f" }),
        );
        let v1: Vec<Option<u32>> = ed
            .project()
            .track("V1")
            .unwrap()
            .clips
            .iter()
            .map(|c| c.angle)
            .collect();
        let a1: Vec<Option<u32>> = ed
            .project()
            .track("A1")
            .unwrap()
            .clips
            .iter()
            .map(|c| c.angle)
            .collect();
        let a2: Vec<Option<u32>> = ed
            .project()
            .track("A2")
            .unwrap()
            .clips
            .iter()
            .map(|c| c.angle)
            .collect();
        assert_eq!(v1, vec![Some(1), Some(2)]);
        assert_eq!(a1, vec![Some(1)]);
        assert_eq!(a2, vec![Some(2)]);
        let first_v1 = ed.project().track("V1").unwrap().clips[0].id.clone();
        ok(
            &mut ed,
            &env,
            "multicam.switch",
            json!({ "angle": 2, "clips": [first_v1] }),
        );
        assert_eq!(ed.project().track("V1").unwrap().clips[0].angle, Some(2));
        assert_eq!(ed.project().track("A1").unwrap().clips[0].angle, Some(1));
        assert_eq!(ed.project().track("A2").unwrap().clips[0].angle, Some(2));
    }

    #[test]
    fn multicam_otio_unpack_restores_clip_markers_and_decompose_preserves_channels() {
        let mut env = FakeEnv::default();
        let mut st = clip_info(&[(2, StreamTracks::One)]);
        st.timecode = Some(StartTimecode {
            count: 86_400,
            rate: Rational::new(24, 1).unwrap(),
            drop_frame: false,
        });
        env.files.insert(PathBuf::from("/a_st.mov"), st);
        env.files.insert(
            PathBuf::from("/b_mono.mov"),
            clip_info(&[(1, StreamTracks::One)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let a = add_file(&mut ed, &env, "/a_st.mov");
        let b = add_file(&mut ed, &env, "/b_mono.mov");
        ok(
            &mut ed,
            &env,
            "markers.add",
            json!({ "media": &a, "at": "15f", "name": "Cue" }),
        );
        let cid = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&a, &b], "sync": "in", "name": "Mix" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
        let mut doc = export(ed.project(), "T", None, Locations::Absolute).unwrap();
        doc["metadata"]["vidcut"]
            .as_object_mut()
            .unwrap()
            .remove("project");
        let mut ed2 = Editor::new(Project::new(Settings::default()), Default::default());
        ok(&mut ed2, &env, "timeline.import", json!({ "otio": doc }));
        let k2 = &ed2.project().compounds[0];
        assert!(k2.markers.is_empty());
        assert_eq!(k2.tracks.at(0).clips[0].markers.len(), 1);
        assert_eq!(k2.tracks.at(0).clips[0].markers[0].at, 15);
        assert_eq!(k2.tracks.at(0).clips[0].markers[0].name, "Cue");
        assert_eq!(k2.tracks.at(2).clips[0].markers.len(), 1);
        assert_eq!(k2.tracks.at(2).clips[0].markers[0].at, 15);
        let v1_id = ed.project().track("V1").unwrap().clips[0].id.clone();
        ok(&mut ed, &env, "edit.decompose", json!({ "clips": [v1_id] }));
        assert_eq!(
            ed.project().track("A1").unwrap().clips[0]
                .audio
                .as_ref()
                .unwrap()
                .channels,
            vec![0]
        );
        assert_eq!(
            ed.project().track("A2").unwrap().clips[0]
                .audio
                .as_ref()
                .unwrap()
                .channels,
            vec![1]
        );
    }

    #[test]
    fn multicam_source_mixed_uses_outer_mono_format_and_compound_tape_plays_all_streams() {
        let mut env = FakeEnv::default();
        env.files.insert(
            PathBuf::from("a_m2.mov"),
            clip_info(&[(1, StreamTracks::One), (1, StreamTracks::One)]),
        );
        env.files.insert(
            PathBuf::from("b_mono.mov"),
            clip_info(&[(1, StreamTracks::One)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let a = add_file(&mut ed, &env, "a_m2.mov");
        let b = add_file(&mut ed, &env, "b_mono.mov");
        let cid = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&a, &b], "audio": "source" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        let tape = crate::render::compound_tape(ed.project(), &cid).unwrap();
        let tape_heard: Vec<(u32, Vec<u32>, Vec<u32>)> = tape
            .audio
            .iter()
            .filter_map(|lane| {
                let file = lane.iter().find_map(crate::render::AudioPiece::file)?;
                let h = file.heard.as_ref()?;
                Some((file.stream, h.channels.clone(), h.slots.clone()))
            })
            .collect();
        assert_eq!(
            tape_heard,
            vec![(0, vec![0], vec![0]), (1, vec![0], vec![1])]
        );
        ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
        let plan = crate::render::flatten(ed.project(), 0, ed.project().end()).unwrap();
        let a2_inner = plan.audio[1][0].mix().expect("the mix of the angle");
        assert_eq!(a2_inner.strips[0].format, Some(TrackFormat::Mono));
        let a2_strip = plan.strips.iter().find(|s| s.lanes == [1]).unwrap();
        assert_eq!(a2_strip.format, Some(TrackFormat::Mono));
        assert_eq!(a2_strip.law, crate::render::PanLaw::Mono);
    }

    #[test]
    fn multicam_source_tracks_patching_respects_audio_layout_and_lead_sound() {
        let mut env = FakeEnv::default();
        env.files.insert(
            PathBuf::from("a_st.mov"),
            clip_info(&[(2, StreamTracks::One)]),
        );
        env.files.insert(
            PathBuf::from("b_mono.mov"),
            clip_info(&[(1, StreamTracks::One)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let a = add_file(&mut ed, &env, "a_st.mov");
        let b = add_file(&mut ed, &env, "b_mono.mov");
        let cid = ok(
            &mut ed,
            &env,
            "multicam.clip",
            json!({ "media": [&a, &b], "audio": "all" }),
        )["compound"]
            .as_str()
            .unwrap()
            .to_string();
        ok(
            &mut ed,
            &env,
            "edit.append",
            json!({
                "compound": &cid,
                "source_tracks": { "V1": null, "A1": null, "A2": "A1" }
            }),
        );
        assert!(ed.project().track("V1").unwrap().clips.is_empty());
        let a1 = &ed.project().track("A1").unwrap().clips[0];
        assert!(!a1.video);
        assert_eq!(a1.angle, Some(2));
        assert_eq!(a1.sound_channels, vec![0]);
    }

    #[test]
    fn multicam_copied_markers_rescale_duration_across_fps_and_conform() {
        let mut env = FakeEnv::default();
        let mut info = media_info(5.0, Rational::new(48, 1).unwrap(), true);
        info.audio[0].tracks = StreamTracks::One;
        env.files.insert(PathBuf::from("hi.mov"), info);
        let mut ed = Editor::new(
            Project::new(Settings {
                fps: Rational::new(24, 1).unwrap(),
                auto_format: false,
                ..Settings::default()
            }),
            Default::default(),
        );
        let id = add_file(&mut ed, &env, "hi.mov");
        ok(
            &mut ed,
            &env,
            "markers.add",
            json!({ "media": &id, "at": "3f", "duration": "4f", "name": "Beat" }),
        );
        let cid = ok(&mut ed, &env, "multicam.clip", json!({ "media": [&id] }))["compound"]
            .as_str()
            .unwrap()
            .to_string();
        let mut clip = ed.project().compound(&cid).unwrap().tracks.at(0).clips[0].clone();
        assert_eq!((clip.markers[0].at, clip.markers[0].duration), (2, 2));
        let r = crate::ops::conform::Rates::new(
            Rational::new(24, 1).unwrap(),
            Rational::new(48, 1).unwrap(),
        )
        .unwrap();
        crate::ops::conform::clip(ed.project(), &mut clip, r);
        assert_eq!((clip.markers[0].at, clip.markers[0].duration), (4, 4));
    }

    #[test]
    fn multicam_five_one_film_preserves_order_and_loudest_match_tie_is_deterministic() {
        let mut env = FakeEnv::default();
        env.files.insert(
            PathBuf::from("film.mov"),
            clip_info(&[(6, StreamTracks::FiveOneFilm)]),
        );
        let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
        let id = add_file(&mut ed, &env, "film.mov");
        let cid = ok(&mut ed, &env, "multicam.clip", json!({ "media": [&id] }))["compound"]
            .as_str()
            .unwrap()
            .to_string();
        let k = ed.project().compound(&cid).unwrap();
        assert_eq!(
            audio_layout(ed.project(), k),
            vec![MulticamTrack {
                format: TrackFormat::FiveOneFilm,
                angle: None,
                channels: vec![0, 2, 1, 4, 5, 3],
            }]
        );
        let a = SoundMatch {
            shift: 1.0,
            score: 20.0,
            level: -12.0,
            overlap: 6.0,
        };
        let b = SoundMatch {
            shift: 3.0,
            score: 20.0,
            level: -12.0,
            overlap: 6.0,
        };
        assert_eq!(loudest_match(&[a, b]).unwrap().shift, 3.0);
        assert_eq!(loudest_match(&[b, a]).unwrap().shift, 3.0);
    }
}
