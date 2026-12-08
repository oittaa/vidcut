use std::path::Path;

use serde::Serialize;

use crate::error::{Error, Result};
use crate::model::{
    Clip, ClipFilter, Marker, Media, PictureTool, Project, Track, TrackKind, Transition,
};
pub use crate::request::{IndexColumn, IndexFilter};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct IndexRow {
    pub number: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition: Option<String>,
    pub start: i64,
    pub end: i64,
    pub track: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames: Option<i64>,
    pub source_in: String,
    pub source_out: String,
    pub record_duration: String,
    pub record_in: String,
    pub record_out: String,
    pub name: String,
    pub source_start: String,
    pub source_end: String,
    pub source_duration: String,
    pub codec: String,
    pub source_fps: String,
    pub resolution: String,
    pub color: String,
    pub notes: String,
}

impl IndexRow {
    pub fn cell(&self, c: IndexColumn) -> String {
        match c {
            IndexColumn::Number => self.number.to_string(),
            IndexColumn::Track => self.track.clone(),
            IndexColumn::Kind => self.kind.to_string(),
            IndexColumn::Frames => self.frames.map(|f| f.to_string()).unwrap_or_default(),
            IndexColumn::SourceIn => self.source_in.clone(),
            IndexColumn::SourceOut => self.source_out.clone(),
            IndexColumn::RecordDuration => self.record_duration.clone(),
            IndexColumn::RecordIn => self.record_in.clone(),
            IndexColumn::RecordOut => self.record_out.clone(),
            IndexColumn::Name => self.name.clone(),
            IndexColumn::SourceStart => self.source_start.clone(),
            IndexColumn::SourceEnd => self.source_end.clone(),
            IndexColumn::SourceDuration => self.source_duration.clone(),
            IndexColumn::Codec => self.codec.clone(),
            IndexColumn::SourceFps => self.source_fps.clone(),
            IndexColumn::Resolution => self.resolution.clone(),
            IndexColumn::Color => self.color.clone(),
            IndexColumn::Notes => self.notes.clone(),
        }
    }
}

pub fn check(p: &Project, f: &IndexFilter, tracks: &[String]) -> Result<()> {
    if let Some(id) = tracks.iter().find(|id| p.track(id).is_none()) {
        return Err(Error::not_found(format!("no track {id}")));
    }
    match f {
        IndexFilter::ClipColors { color: Some(c) } => super::check_clip_color(c),
        IndexFilter::Markers { color: Some(c) } => super::check_color(c),
        _ => Ok(()),
    }
}

pub fn rows(
    p: &Project,
    f: &IndexFilter,
    tracks: &[String],
    present: &dyn Fn(&Media) -> bool,
) -> Vec<IndexRow> {
    let gone: Vec<&str> = match f {
        IndexFilter::Offline => (p.media.iter())
            .filter(|m| m.removed || !present(m))
            .map(|m| m.id.as_str())
            .collect(),
        _ => Vec::new(),
    };
    let strip: Vec<&str> = (super::clip_filter::strip(p, None).into_iter())
        .map(|(_, c)| c.id.as_str())
        .collect();
    let mut events: Vec<(&Track, Option<&Clip>, Option<&Transition>, i64)> = Vec::new();
    for t in &p.tracks {
        for c in t.clips.iter() {
            events.push((t, Some(c), None, c.start));
        }
        for x in &t.transitions {
            if let Some((a, _)) = transition_span(t, x) {
                events.push((t, None, Some(x), a));
            }
        }
    }
    let rank = |t: &Track| (u8::from(t.kind != TrackKind::Video), t.number());
    let mut rest: Vec<usize> = (0..events.len())
        .filter(|&i| events[i].1.is_none_or(|c| !strip.contains(&c.id.as_str())))
        .collect();
    rest.sort_by_key(|&i| (events[i].3, rank(events[i].0), events[i].2.is_some()));
    let mut numbers = vec![0; events.len()];
    for (i, (_, c, _, _)) in events.iter().enumerate() {
        if let Some(n) = c.and_then(|c| strip.iter().position(|s| *s == c.id)) {
            numbers[i] = n + 1;
        }
    }
    for (k, &i) in rest.iter().enumerate() {
        numbers[i] = strip.len() + k + 1;
    }
    let mut out: Vec<IndexRow> = Vec::new();
    for (i, &(t, c, x, _)) in events.iter().enumerate() {
        if !(tracks.is_empty() || tracks.contains(&t.id)) {
            continue;
        }
        let row = match (c, x) {
            (Some(c), _) if admits(p, t, c, f, &gone) => clip_row(p, t, c),
            (_, Some(x)) if keeps_transitions(t, f) => transition_row(p, t, x),
            _ => continue,
        };
        out.push(IndexRow {
            number: numbers[i],
            ..row
        });
    }
    out.sort_by_key(|r| r.number);
    out
}

fn keeps_transitions(t: &Track, f: &IndexFilter) -> bool {
    match f {
        IndexFilter::All => true,
        IndexFilter::Video => t.kind == TrackKind::Video,
        IndexFilter::Audio => t.kind == TrackKind::Audio,
        _ => false,
    }
}

fn admits(p: &Project, t: &Track, c: &Clip, f: &IndexFilter, gone: &[&str]) -> bool {
    let picture = c.picture.as_ref();
    let media = p.media(&c.media);
    let filtered = |x: ClipFilter| super::clip_filter::admits(p, c, &x);
    match f {
        IndexFilter::All => true,
        IndexFilter::Video => t.kind == TrackKind::Video,
        IndexFilter::Audio => t.kind == TrackKind::Audio,
        IndexFilter::Markers { color } => filtered(ClipFilter::Marked {
            color: color.clone(),
        }),
        IndexFilter::ClipColors { color } => filtered(ClipFilter::ClipColor {
            color: color.clone(),
        }),
        IndexFilter::ThroughEdits => through(t, c),
        IndexFilter::Offline => c.is_offline() || gone.iter().any(|id| p.clip_uses(c, id)),
        IndexFilter::Speed => {
            c.is_frozen()
                || c.constant_speed()
                    .is_none_or(|s| (s - 1.0).abs() > f64::EPSILON)
        }
        IndexFilter::Composite => picture
            .is_some_and(|x| !x.mode().is_normal() || (x.opaque() - 1.0).abs() > f64::EPSILON),
        IndexFilter::Transform => {
            picture.is_some_and(|x| super::picture::cleared(x, PictureTool::Transform) != **x)
        }
        IndexFilter::Filters => filtered(ClipFilter::Effects),
        IndexFilter::Stills => c.is_frozen() || media.is_some_and(|m| m.is_still()),
        IndexFilter::Compounds => c.compound.is_some(),
    }
}

fn through(t: &Track, c: &Clip) -> bool {
    let Some(i) = t.clips.iter().position(|x| x.id == c.id) else {
        return false;
    };
    let before = i
        .checked_sub(1)
        .is_some_and(|b| super::joined(t, &t.clips[b], c).is_some());
    let after = (t.clips.get(i + 1)).is_some_and(|n| super::joined(t, c, n).is_some());
    before || after
}

fn transition_span(t: &Track, x: &Transition) -> Option<(i64, i64)> {
    let end_of = |id: &String| t.clips.iter().find(|c| c.id == *id).map(Clip::end);
    let start_of = |id: &String| t.clips.iter().find(|c| c.id == *id).map(|c| c.start);
    let cut = (x.from.as_ref().and_then(end_of)).or_else(|| x.to.as_ref().and_then(start_of))?;
    Some((cut - x.before, cut + x.after))
}

pub fn source_timecode(p: &Project, c: &Clip, frame: i64) -> String {
    let Some(m) = p.media(&c.media) else {
        return crate::time::format_timecode(frame, p.fps(), 0, false);
    };
    let source_rate = p.settings.fps;
    let rate = m.rate(source_rate);
    let per = crate::render::per_frame(m, source_rate, p.fps());
    let start = m.timecode_at(rate).round() as i64;
    let first = crate::render::shown_frame(per, frame as f64 + c.phase);
    let drop = m.info.timecode.as_ref().is_some_and(|tc| tc.drop_frame);
    crate::time::format_timecode(first, rate, start, drop)
}

fn clip_row(p: &Project, t: &Track, c: &Clip) -> IndexRow {
    let m = p.media(&c.media);
    let (lo, hi) = c.shown();
    let video = (m.and_then(|m| m.info.video.as_ref())).filter(|_| t.kind == TrackKind::Video);
    let codec = (video.map(|v| v.codec.clone())).or_else(|| {
        m.and_then(|m| m.info.audio.first())
            .map(|a| a.codec.clone())
    });
    let length = m.map(|m| p.clip_frames(m));
    let source = |f: Option<i64>| f.map(|f| source_timecode(p, c, f)).unwrap_or_default();
    IndexRow {
        clip: Some(c.id.clone()),
        start: c.start,
        end: c.end(),
        track: t.id.clone(),
        kind: "C",
        source_in: source_timecode(p, c, lo),
        source_out: source_timecode(p, c, hi),
        record_duration: p.length_timecode(c.duration),
        record_in: p.timecode(c.start),
        record_out: p.timecode(c.end()),
        name: p.clip_name(c).unwrap_or_default(),
        source_start: source(length.map(|_| 0)),
        source_end: source(length),
        source_duration: length.map(|n| p.length_timecode(n)).unwrap_or_default(),
        codec: codec.unwrap_or_default(),
        source_fps: m
            .map(|m| m.rate(p.settings.fps).to_string())
            .unwrap_or_default(),
        resolution: video
            .map(|v| format!("{}x{}", v.width, v.height))
            .unwrap_or_default(),
        color: colors(p, c),
        notes: notes(p, c),
        ..IndexRow::default()
    }
}

fn clip_markers<'a>(p: &'a Project, c: &'a Clip) -> Vec<&'a Marker> {
    let (lo, hi) = c.shown();
    let in_range = |k: &&Marker| k.at < hi && k.at + k.duration.max(1) > lo;
    if p.open_compound().is_some_and(|k| k.multicam) {
        c.markers.iter().filter(in_range).collect()
    } else {
        c.markers
            .iter()
            .chain(p.media(&c.media).into_iter().flat_map(|m| m.markers.iter()))
            .filter(in_range)
            .collect()
    }
}

fn colors(p: &Project, c: &Clip) -> String {
    let flags = (p.media(&c.media).into_iter()).flat_map(|m| m.flags.iter());
    let markers = clip_markers(p, c);
    let mut out: Vec<&str> = Vec::new();
    for color in flags.chain(markers.into_iter().map(|k| &k.color)) {
        if !out.contains(&color.as_str()) {
            out.push(color);
        }
    }
    out.join(", ")
}

fn notes(p: &Project, c: &Clip) -> String {
    let of_timeline =
        (p.markers.iter()).filter(|k| k.at < c.end() && k.at + k.duration.max(1) > c.start);
    clip_markers(p, c)
        .into_iter()
        .chain(of_timeline)
        .map(|k| k.note.trim())
        .filter(|n| !n.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

fn transition_row(p: &Project, t: &Track, x: &Transition) -> IndexRow {
    let (a, b) = transition_span(t, x).unwrap_or_default();
    IndexRow {
        transition: Some(x.id.clone()),
        start: a,
        end: b,
        track: t.id.clone(),
        kind: "D",
        frames: Some(b - a),
        record_duration: p.length_timecode(b - a),
        record_in: p.timecode(a),
        record_out: p.timecode(b),
        name: crate::otio::transitions::name(x),
        ..IndexRow::default()
    }
}

pub fn separator(out: &Path) -> Result<char> {
    let ext = (out.extension().and_then(|e| e.to_str())).map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("csv") => Ok(','),
        Some("txt") => Ok('\t'),
        _ => Err(Error::usage(format!(
            "{}: the Edit Index goes to a .csv or a .txt file",
            out.display()
        ))),
    }
}

pub fn text(rows: &[IndexRow], columns: &[IndexColumn], sep: char) -> String {
    let field = |s: &str| match sep {
        ',' if s.contains([',', '"', '\n', '\r']) => format!("\"{}\"", s.replace('"', "\"\"")),
        ',' => s.to_string(),
        _ => s.replace(['\t', '\n', '\r'], " "),
    };
    let line = |cells: Vec<String>| {
        let mut l = (cells.iter().map(|c| field(c)))
            .collect::<Vec<_>>()
            .join(&sep.to_string());
        l.push('\n');
        l
    };
    let mut out = line(columns.iter().map(|c| c.title().to_string()).collect());
    for r in rows {
        out.push_str(&line(columns.iter().map(|&c| r.cell(c)).collect()));
    }
    out
}
