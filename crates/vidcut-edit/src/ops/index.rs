use std::collections::HashSet;
use std::path::Path;
use vidcut_project::model::MediaId;
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::IndexFilter;
use vidcut_project::lookup::clip_markers;
use vidcut_project::lookup::index::{IndexRow, keywords, media_timecode, notes};
use vidcut_project::model::{
    Clip, ClipFilter, ClipId, Media, PictureTool, Project, Timed, TrackId, TrackKind, TrackView,
    Transition,
};
use vidcut_settings::preferences::IndexColumn;

pub fn check(p: &Project, sheet_id: &SheetId, f: &IndexFilter, tracks: &[TrackId]) -> Result<()> {
    if let Some(&id) = tracks
        .iter()
        .find(|&&id| p.tracks(sheet_id).index_of(id).is_none())
    {
        return Err(Error::not_found(format!("no track {id}")));
    }
    match f {
        IndexFilter::Flags { color: Some(c) } => super::check_flag(c),
        IndexFilter::ClipColors { color: Some(c) } => vidcut_project::lookup::check_clip_color(c),
        IndexFilter::Markers { color: Some(c) } => vidcut_project::lookup::check_marker_color(c),
        _ => Ok(()),
    }
}

pub fn rows(
    p: &Project,
    sheet_id: &SheetId,
    f: &IndexFilter,
    tracks: &[TrackId],
    present: &dyn Fn(&Media) -> bool,
) -> Vec<IndexRow> {
    let gone: Vec<MediaId> = match f {
        IndexFilter::Offline => (p.media.iter())
            .filter(|m| m.removed || !present(m))
            .map(|m| m.id)
            .collect(),
        _ => Vec::new(),
    };
    let mut events: Vec<(TrackView<'_>, _, Option<&Transition>, i64)> = Vec::new();
    for t in p.tracks(sheet_id) {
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
            c.map(|c| c.id),
            x.map(|x| x.id),
        )
    });
    let wanted: HashSet<TrackId> = tracks.iter().copied().collect();
    let mut out: Vec<IndexRow> = Vec::new();
    for (i, &(t, c, x, _)) in events.iter().enumerate() {
        if !(tracks.is_empty() || wanted.contains(&t.id)) {
            continue;
        }
        let row = match (c, x) {
            (Some(c), _) if admits(p, t, c, f, &gone) => clip_row(p, sheet_id, t, c),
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

fn keeps_transitions(t: TrackView<'_>, f: &IndexFilter) -> bool {
    match f {
        IndexFilter::All => true,
        IndexFilter::Video => t.kind == TrackKind::Video,
        IndexFilter::Audio => t.kind == TrackKind::Audio,
        _ => false,
    }
}

fn admits(
    p: &Project,
    t: TrackView<'_>,
    c: Timed<&Clip>,
    f: &IndexFilter,
    gone: &[MediaId],
) -> bool {
    let picture = c.clip.picture.as_ref();
    let media = p.clip_media(&c);
    let filtered = |x: ClipFilter| super::clip_filter::admits(p, c, &x, 0);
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
                || !gone.is_empty() && p.files_played([c.clip]).iter().any(|id| gone.contains(id))
        }
        IndexFilter::Speed => {
            c.is_frozen()
                || c.constant_speed()
                    .is_none_or(|s| (s - 1.0).abs() > f64::EPSILON)
        }
        IndexFilter::Composite => picture
            .is_some_and(|x| !x.mode().is_normal() || (x.opaque() - 1.0).abs() > f64::EPSILON),
        IndexFilter::Transform => picture
            .is_some_and(|x| vidcut_project::model::cleared(x, PictureTool::Transform) != **x),
        IndexFilter::Filters => filtered(ClipFilter::Effects),
        IndexFilter::Stills => c.is_frozen() || media.is_some_and(|m| m.is_still()),
        IndexFilter::Compounds => c.compound().is_some(),
    }
}

fn through(t: TrackView<'_>, c: Timed<&Clip>) -> bool {
    let Some(i) = t.index_of(c.id) else {
        return false;
    };
    let before = i
        .checked_sub(1)
        .is_some_and(|b| super::joined(t, t.clips.at(b), c).is_some());
    let after = (t.clips.get(i + 1)).is_some_and(|n| super::joined(t, c, n).is_some());
    before || after
}

fn transition_span(t: TrackView<'_>, x: &Transition) -> Option<(i64, i64)> {
    let end_of = |id: ClipId| t.clip(id).map(|c| c.end());
    let start_of = |id: ClipId| t.clip(id).map(|c| c.start);
    let cut = (x.from.and_then(end_of)).or_else(|| x.to.and_then(start_of))?;
    Some((cut - x.before, cut + x.after))
}

fn clip_row(p: &Project, sheet_id: &SheetId, t: TrackView<'_>, c: Timed<&Clip>) -> IndexRow {
    let m = p.clip_media(&c);
    let record_in = p.timecode(c.start);
    let record_out = p.timecode(c.end());
    let record_duration = p.length_timecode(c.duration);
    let synthetic = c.generator().is_some() || c.title().is_some() || c.is_adjustment();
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
        let h = c.heard();
        let rate = m.rate(p.settings.fps);
        let play =
            vidcut_project::pace::ClipPlay::new(h.source_in, h.phase, h.pace(), rate.over(p.fps()));
        let limit = (!m.is_still()).then(|| p.clip_frames(m));
        let (lo, hi) = play.shown_range(h.duration, limit);
        let video = m.info.video.as_ref();
        let length = p.clip_frames(m);
        let codec = video.map(|v| v.codec_display()).unwrap_or_default();
        let resolution = (t.kind == TrackKind::Video)
            .then(|| video.map(|v| format!("{}x{}", v.width, v.height)))
            .flatten()
            .unwrap_or_default();
        let fps = format!("{:.3}", rate.as_f64());
        let drop = m.info.timecode.as_ref().is_some_and(|tc| tc.drop_frame);
        (
            media_timecode(p, m, lo),
            media_timecode(p, m, hi),
            media_timecode(p, m, 0),
            media_timecode(p, m, length),
            vidcut_project::time::format_timecode(length, rate, 0, drop),
            codec,
            fps,
            resolution,
        )
    } else if let Some(k) = p.clip_played(&c) {
        let h = c.heard();
        let play = vidcut_project::pace::ClipPlay::of(p, &h);
        let (lo, hi) = play.shown_range(h.duration, Some(k.frames(p).max(1)));
        let inner_fps = k.sheet().fps;
        let drop = k.sheet().counts_drop_frame();
        (
            vidcut_project::time::format_timecode(lo, inner_fps, 0, drop),
            vidcut_project::time::format_timecode(hi, inner_fps, 0, drop),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            format!("{:.3}", inner_fps.as_f64()),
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
        clip: Some(c.id),
        start: c.start,
        end: c.end(),
        track: t.place(),
        kind: "C",
        source_in,
        source_out,
        record_duration,
        record_in,
        record_out,
        name: p.clip_name(&c).unwrap_or_default(),
        source_start,
        source_end,
        source_duration,
        codec,
        source_fps,
        resolution,
        color: colors(p, c),
        notes: notes(p, sheet_id, c),
        keywords: keywords(p, sheet_id, c),
        ..IndexRow::default()
    }
}

fn colors(p: &Project, c: Timed<&Clip>) -> String {
    let flags = (p.clip_media(&c).into_iter()).flat_map(|m| m.flags.iter());
    let mut out: Vec<&str> = Vec::new();
    for color in flags.chain(clip_markers::shown(p, c).map(|k| &k.color)) {
        if !out.contains(&color.as_str()) {
            out.push(color);
        }
    }
    out.join(", ")
}

fn transition_row(p: &Project, t: TrackView<'_>, x: &Transition) -> IndexRow {
    let (a, b) = transition_span(t, x).unwrap_or_default();
    let record_in = p.timecode(a);
    let record_out = p.timecode(b);
    IndexRow {
        transition: Some(x.id),
        start: a,
        end: b,
        track: t.place(),
        kind: "D",
        frames: Some(b - a),
        source_in: record_in.clone(),
        source_out: record_out.clone(),
        record_duration: p.length_timecode(b - a),
        record_in,
        record_out,
        name: vidcut_project::transitions::name(x),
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
