use std::path::Path;

use serde::Serialize;

use crate::error::{Error, Result};
use crate::model::TrackView;
use crate::model::{Clip, ClipFilter, Marker, Media, PictureTool, Project, TrackKind, Transition};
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
    pub keywords: String,
}

impl IndexRow {
    pub fn cell(&self, c: IndexColumn) -> String {
        match c {
            IndexColumn::Number => format!("{:03}", self.number),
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
            IndexColumn::MarkerKeywords => self.keywords.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MarkerRow {
    pub number: usize,
    pub id: String,
    pub name: String,
    pub color: String,
    pub note: String,
    pub keywords: Vec<String>,
    pub at: i64,
    pub end: i64,
    pub duration: i64,
    pub start_tc: String,
    pub end_tc: String,
    pub duration_tc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_frame: Option<i64>,
}

pub fn check(p: &Project, f: &IndexFilter, tracks: &[String]) -> Result<()> {
    if let Some(id) = tracks.iter().find(|id| p.track(id).is_none()) {
        return Err(Error::not_found(format!("no track {id}")));
    }
    match f {
        IndexFilter::Flags { color: Some(c) } => super::check_flag(c),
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
    let mut events: Vec<(TrackView<'_>, Option<&Clip>, Option<&Transition>, i64)> = Vec::new();
    for t in &p.tracks {
        for c in t.every_clip() {
            events.push((t, Some(c), None, c.start));
        }
        for x in &t.head.transitions {
            if let Some((a, _)) = transition_span(t, x) {
                events.push((t, None, Some(x), a));
            }
        }
    }
    let rank = |t: TrackView<'_>| (u8::from(t.kind != TrackKind::Video), t.number());
    events.sort_by_key(|&(t, c, x, start)| {
        (
            start,
            rank(t),
            x.is_none(),
            c.map(|c| c.id.as_str()).unwrap_or_default(),
            x.map(|x| x.id.as_str()).unwrap_or_default(),
        )
    });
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
            number: i + 1,
            ..row
        });
    }
    out
}

pub fn marker_rows(p: &Project, color: Option<&str>, include_clips: bool) -> Vec<MarkerRow> {
    let mut out: Vec<(i64, u8, usize, MarkerRow)> = Vec::new();
    for k in &p.markers {
        if color.is_some_and(|c| k.color != c) {
            continue;
        }
        let dur = k.duration.max(1);
        let end = k.at + dur;
        let media_at = p
            .shown_clip(k.at)
            .and_then(|c| media_frame_of(p, c, c.source_at(k.at)).map(|f| (c.media.clone(), f)));
        out.push((
            k.at,
            0,
            0,
            MarkerRow {
                number: 0,
                id: k.id.clone(),
                name: k.name.clone(),
                color: k.color.clone(),
                note: k.note.clone(),
                keywords: k.keywords.clone(),
                at: k.at,
                end,
                duration: dur,
                start_tc: p.timecode(k.at),
                end_tc: p.timecode(end),
                duration_tc: p.length_timecode(dur),
                track: None,
                clip: None,
                media: media_at.as_ref().map(|(m, _)| m.clone()),
                source_frame: media_at.as_ref().map(|(_, f)| *f),
            },
        ));
    }
    if include_clips {
        for t in &p.tracks {
            let group = if t.kind == TrackKind::Video { 1 } else { 2 };
            let tnum = t.number();
            for c in t.every_clip() {
                for (k, tl_at, tl_dur, src_frame) in clip_marker_instances(p, c) {
                    if color.is_some_and(|want| k.color != want) {
                        continue;
                    }
                    let tl_end = tl_at + tl_dur;
                    let media_frame = media_frame_of(p, c, src_frame);
                    out.push((
                        tl_at,
                        group,
                        tnum,
                        MarkerRow {
                            number: 0,
                            id: k.id.clone(),
                            name: k.name.clone(),
                            color: k.color.clone(),
                            note: k.note.clone(),
                            keywords: k.keywords.clone(),
                            at: tl_at,
                            end: tl_end,
                            duration: tl_dur,
                            start_tc: p.timecode(tl_at),
                            end_tc: p.timecode(tl_end),
                            duration_tc: p.length_timecode(tl_dur),
                            track: Some(t.id.clone()),
                            clip: Some(c.id.clone()),
                            media: media_frame.map(|_| c.media.clone()),
                            source_frame: media_frame,
                        },
                    ));
                }
            }
        }
    }
    out.sort_by(|a, b| (a.0, a.1, a.2, &a.3.id).cmp(&(b.0, b.1, b.2, &b.3.id)));
    out.into_iter()
        .enumerate()
        .map(|(i, (_, _, _, mut r))| {
            r.number = i + 1;
            r
        })
        .collect()
}

pub fn clip_marker_instances<'a>(p: &'a Project, c: &'a Clip) -> Vec<(&'a Marker, i64, i64, i64)> {
    let (lo, hi) = c.shown();
    let mut out = Vec::new();
    let mut push_one = |k: &'a Marker, src_a: i64, src_b: i64| {
        if src_a >= hi || src_b <= lo {
            return;
        }
        let a = src_a.clamp(lo, hi - 1);
        let b = (src_b - 1).clamp(lo, hi - 1);
        let t_a = clip_timeline_frame(c, a);
        let t_b = clip_timeline_frame(c, b);
        let tl_at = t_a.min(t_b);
        let tl_end = t_a.max(t_b) + 1;
        let tl_dur = (tl_end - tl_at).max(1);
        let src_frame = if t_a <= t_b { a } else { b };
        out.push((k, tl_at, tl_dur, src_frame));
    };
    if !p.open_compound().is_some_and(|k| k.multicam)
        && let Some(m) = p.media(&c.media)
    {
        let fps = p.fps();
        for k in &m.markers {
            let ((a, b), _) = p.on_rate(m, (k.at, k.at + k.duration.max(1)), fps);
            push_one(k, a, b.max(a + 1));
        }
    }
    for k in &c.markers {
        let a = k.at;
        let b = a + k.duration.max(1);
        push_one(k, a, b);
    }
    out
}

fn media_frame_of(p: &Project, c: &Clip, frame: i64) -> Option<i64> {
    let m = p.media(&c.media)?;
    let per = crate::render::per_frame(m, p.settings.fps, p.fps());
    Some(crate::render::shown_frame(per, frame as f64 + c.phase))
}

fn clip_timeline_frame(c: &Clip, source: i64) -> i64 {
    if c.speed.is_none() {
        return (c.start + (source - c.source_in)).clamp(c.start, c.end() - 1);
    }
    if let Some(spd) = c.constant_speed()
        && spd.abs() > f64::EPSILON
    {
        let off = ((source - c.source_in) as f64 / spd).round() as i64;
        return (c.start + off).clamp(c.start, c.end() - 1);
    }
    (c.start..c.end())
        .min_by_key(|&t| (c.source_at(t) - source).abs())
        .unwrap_or(c.start)
}

fn keeps_transitions(t: TrackView<'_>, f: &IndexFilter) -> bool {
    match f {
        IndexFilter::All => true,
        IndexFilter::Video => t.kind == TrackKind::Video,
        IndexFilter::Audio => t.kind == TrackKind::Audio,
        _ => false,
    }
}

fn admits(p: &Project, t: TrackView<'_>, c: &Clip, f: &IndexFilter, gone: &[&str]) -> bool {
    let picture = c.picture.as_ref();
    let media = p.media(&c.media);
    let filtered = |x: ClipFilter| super::clip_filter::admits(p, c, &x);
    match f {
        IndexFilter::All => true,
        IndexFilter::Video => t.kind == TrackKind::Video,
        IndexFilter::Audio => t.kind == TrackKind::Audio,
        IndexFilter::Flags { color } => filtered(ClipFilter::Flagged {
            color: color.clone(),
        }),
        IndexFilter::Markers { color } => filtered(ClipFilter::Marked {
            color: color.clone(),
        }),
        IndexFilter::ClipColors { color } => filtered(ClipFilter::ClipColor {
            color: color.clone(),
        }),
        IndexFilter::ThroughEdits => through(t, c),
        IndexFilter::Offline => {
            c.is_offline()
                || !gone.is_empty() && p.files_played([c]).iter().any(|id| gone.contains(id))
        }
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

fn through(t: TrackView<'_>, c: &Clip) -> bool {
    let Some(i) = t.index_of(&c.id) else {
        return false;
    };
    let before = i
        .checked_sub(1)
        .is_some_and(|b| super::joined(t, &t.clips[b], c).is_some());
    let after = (t.clips.get(i + 1)).is_some_and(|n| super::joined(t, c, n).is_some());
    before || after
}

fn transition_span(t: TrackView<'_>, x: &Transition) -> Option<(i64, i64)> {
    let end_of = |id: &String| t.clip(id).map(Clip::end);
    let start_of = |id: &String| t.clip(id).map(|c| c.start);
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

fn clip_row(p: &Project, t: TrackView<'_>, c: &Clip) -> IndexRow {
    let m = p.media(&c.media);
    let record_in = p.timecode(c.start);
    let record_out = p.timecode(c.end());
    let record_duration = p.length_timecode(c.duration);
    let synthetic = c.generator.is_some() || c.title.is_some() || c.adjustment;
    let (
        source_in,
        source_out,
        source_start,
        source_end,
        source_duration,
        codec,
        source_fps,
        resolution,
    ) = if synthetic {
        (
            record_in.clone(),
            record_out.clone(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            "0.000".to_string(),
            String::new(),
        )
    } else if let Some(m) = m {
        let (lo, hi) = c.shown();
        let video = m.info.video.as_ref();
        let length = p.clip_frames(m);
        let codec = video.map(|v| v.codec_display()).unwrap_or_default();
        let resolution = (t.kind == TrackKind::Video)
            .then(|| video.map(|v| format!("{}x{}", v.width, v.height)))
            .flatten()
            .unwrap_or_default();
        let fps = format!("{:.3}", m.rate(p.fps()).as_f64());
        (
            source_timecode(p, c, lo),
            source_timecode(p, c, hi),
            source_timecode(p, c, 0),
            source_timecode(p, c, length),
            p.length_timecode(length),
            codec,
            fps,
            resolution,
        )
    } else if c.compound.is_some() {
        let (lo, hi) = c.shown();
        (
            source_timecode(p, c, lo),
            source_timecode(p, c, hi),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            format!("{:.3}", p.fps().as_f64()),
            String::new(),
        )
    } else {
        (
            record_in.clone(),
            record_out.clone(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            "0.000".to_string(),
            String::new(),
        )
    };
    IndexRow {
        clip: Some(c.id.clone()),
        start: c.start,
        end: c.end(),
        track: t.id.clone(),
        kind: "C",
        source_in,
        source_out,
        record_duration,
        record_in,
        record_out,
        name: p.clip_name(c).unwrap_or_default(),
        source_start,
        source_end,
        source_duration,
        codec,
        source_fps,
        resolution,
        color: colors(p, c),
        notes: notes(p, c),
        keywords: keywords(p, c),
        ..IndexRow::default()
    }
}

fn clip_markers<'a>(p: &'a Project, c: &'a Clip) -> Vec<&'a Marker> {
    clip_marker_instances(p, c)
        .into_iter()
        .map(|(k, _, _, _)| k)
        .collect()
}

fn colors(p: &Project, c: &Clip) -> String {
    let flags = (p.media(&c.media).into_iter()).flat_map(|m| m.flags.iter());
    let mut out: Vec<&str> = Vec::new();
    for color in flags.chain(clip_markers(p, c).into_iter().map(|k| &k.color)) {
        if !out.contains(&color.as_str()) {
            out.push(color);
        }
    }
    out.join(", ")
}

fn notes(p: &Project, c: &Clip) -> String {
    let of_timeline =
        (p.markers.iter()).filter(|k| k.at < c.end() && k.at + k.duration.max(1) > c.start);
    (clip_markers(p, c).into_iter().chain(of_timeline))
        .map(|k| k.note.trim())
        .filter(|n| !n.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

fn keywords(p: &Project, c: &Clip) -> String {
    let of_timeline =
        (p.markers.iter()).filter(|k| k.at < c.end() && k.at + k.duration.max(1) > c.start);
    let mut out: Vec<&str> = Vec::new();
    for kw in clip_markers(p, c)
        .into_iter()
        .chain(of_timeline)
        .flat_map(|k| k.keywords.iter())
    {
        if !out.contains(&kw.as_str()) {
            out.push(kw);
        }
    }
    out.join(", ")
}

fn transition_row(p: &Project, t: TrackView<'_>, x: &Transition) -> IndexRow {
    let (a, b) = transition_span(t, x).unwrap_or_default();
    let record_in = p.timecode(a);
    let record_out = p.timecode(b);
    IndexRow {
        transition: Some(x.id.clone()),
        start: a,
        end: b,
        track: t.id.clone(),
        kind: "D",
        frames: Some(b - a),
        source_in: record_in.clone(),
        source_out: record_out.clone(),
        record_duration: p.length_timecode(b - a),
        record_in,
        record_out,
        name: crate::otio::transitions::name(x),
        source_fps: "0.000".to_string(),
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
