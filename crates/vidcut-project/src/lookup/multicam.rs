use crate::model::SheetId;
use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::model::{
    Clip, GroupClip, GroupRow, Marks, Media, MediaId, Project, SyncGroup, Timed, TrackKind,
};
use crate::tape::{GridCamera, GridFile, visible};
use crate::time::{Rational, timecode_frames};

const LONGEST_GAP_SECONDS: f64 = 600.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncClip {
    pub media: MediaId,
    pub frames: i64,
    pub head: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncRow {
    pub number: usize,
    pub camera: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    pub clips: Vec<SyncClip>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    #[serde(skip)]
    pub source: Option<f64>,
    pub active: bool,
}

pub enum SyncOpen<'a> {
    Group(&'a SyncGroup),
    Files(Vec<&'a Media>),
}

pub fn origin(p: &Project, m: &Media) -> i64 {
    m.timecode_at(p.settings.fps).floor() as i64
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

pub fn one_hour(p: &Project) -> i64 {
    let (fps, drop) = (p.settings.fps, p.settings.counts_drop_frame());
    timecode_frames(1, 0, 0, 0, fps, drop).unwrap_or(0)
}

pub fn ruler_start(p: &Project, ids: &[MediaId]) -> i64 {
    let starts = || {
        ids.iter()
            .filter_map(move |&id| p.media(id))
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

pub fn shift_clip(p: &Project, rows: &mut [GroupRow], media: MediaId, real: i64) {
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

pub fn drop_clip(p: &Project, rows: &mut [GroupRow], media: MediaId) {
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

pub fn lock_lined_up(rows: &mut [GroupRow], unmatched: &[MediaId]) {
    for row in rows {
        row.locked = row.clips.iter().any(|c| !unmatched.contains(&c.media));
    }
}

pub fn angle_name(n: usize) -> String {
    format!("Angle {n}")
}

pub fn multicam_at<'a>(p: &'a Project, sheet_id: &SheetId, at: i64) -> Option<Timed<&'a Clip>> {
    let under = |kind: TrackKind| {
        p.tracks(sheet_id)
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
        .clip_played(c)
        .filter(|k| k.multicam() && c.angle().is_some())?;
    let tracks = k.contents().tracks;
    let count = |kind| tracks.iter().filter(|t| t.kind == kind).count();
    let most = count(TrackKind::Video).max(count(TrackKind::Audio));
    u32::try_from(most).ok().filter(|n| *n > 0)
}

pub fn angle_names(p: &Project, c: &Clip) -> Vec<String> {
    let Some(k) = p.clip_played(c).filter(|k| k.multicam()) else {
        return Vec::new();
    };
    let count = angle_count(p, c).unwrap_or(0) as usize;
    let tracks = k.contents().tracks;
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

pub fn frames(p: &Project, g: &SyncGroup) -> i64 {
    g.clips().map(|c| c.at + visible(p, c)).max().unwrap_or(0)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SourceGrid {
    pub start: i64,
    pub frames: i64,
    pub count: usize,
    pub cameras: Vec<GridCamera>,
}

impl SourceGrid {
    pub fn camera_of(&self, media: MediaId) -> Option<&GridCamera> {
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

    pub fn part(&self, media: MediaId, marks: &Marks) -> Option<GridPart> {
        let file = self
            .cameras
            .iter()
            .flat_map(|c| &c.files)
            .find(|f| f.media == media)?;
        if marks.is_empty() {
            return Some(GridPart {
                media,
                range: (0, file.frames),
                lead: 0,
            });
        }
        let a = marks.mark_in.unwrap_or(0) - file.at;
        let b = marks.mark_out.map_or(file.frames, |o| o - file.at);
        let range = (a.max(0), b.min(file.frames));
        (range.0 < range.1).then(|| GridPart {
            media,
            range,
            lead: (-a).max(0),
        })
    }

    pub fn file_marks(&self, media: MediaId, marks: &Marks) -> Marks {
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

pub fn camera_order(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridPart {
    pub media: MediaId,
    pub range: (i64, i64),
    pub lead: i64,
}
