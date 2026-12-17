use crate::model::SheetId;
use serde::Serialize;

use crate::lookup::clip_markers;
use crate::model::{
    Clip, ClipId, Marker, MarkerId, MediaId, Project, Timed, TrackKind, TransitionId,
};
use schemars::JsonSchema;
use serde::Deserialize;

/// A column of the Edit Index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexColumn {
    /// `#`: the number of the event.
    Number,
    /// `V`: the track.
    Track,
    /// `C`: C for a clip, D for a transition.
    Kind,
    /// `Dur`: the frames of a transition.
    Frames,
    SourceIn,
    SourceOut,
    RecordDuration,
    RecordIn,
    RecordOut,
    Name,
    /// The first frame of the media of the clip.
    SourceStart,
    /// The end of the media of the clip.
    SourceEnd,
    /// The length of the media of the clip.
    SourceDuration,
    Codec,
    SourceFps,
    Resolution,
    /// The colors of the flags of the clip, then those of the markers in it.
    Color,
    /// The notes of the markers in the clip: those of its media, then
    /// those of the timeline.
    Notes,
    /// The keywords of the markers in the clip.
    MarkerKeywords,
}

impl IndexColumn {
    pub const ALL: [IndexColumn; 19] = [
        IndexColumn::Number,
        IndexColumn::Track,
        IndexColumn::Kind,
        IndexColumn::Frames,
        IndexColumn::SourceIn,
        IndexColumn::SourceOut,
        IndexColumn::RecordDuration,
        IndexColumn::RecordIn,
        IndexColumn::RecordOut,
        IndexColumn::Name,
        IndexColumn::SourceStart,
        IndexColumn::SourceEnd,
        IndexColumn::SourceDuration,
        IndexColumn::Codec,
        IndexColumn::SourceFps,
        IndexColumn::Resolution,
        IndexColumn::Color,
        IndexColumn::Notes,
        IndexColumn::MarkerKeywords,
    ];

    pub fn title(self) -> &'static str {
        match self {
            IndexColumn::Number => "#",
            IndexColumn::Track => "V",
            IndexColumn::Kind => "C",
            IndexColumn::Frames => "Dur",
            IndexColumn::SourceIn => "Source In",
            IndexColumn::SourceOut => "Source Out",
            IndexColumn::RecordDuration => "Record Duration",
            IndexColumn::RecordIn => "Record In",
            IndexColumn::RecordOut => "Record Out",
            IndexColumn::Name => "Name",
            IndexColumn::SourceStart => "Source Start",
            IndexColumn::SourceEnd => "Source End",
            IndexColumn::SourceDuration => "Source Duration",
            IndexColumn::Codec => "Codec",
            IndexColumn::SourceFps => "Source FPS",
            IndexColumn::Resolution => "Resolution",
            IndexColumn::Color => "Color",
            IndexColumn::Notes => "Notes",
            IndexColumn::MarkerKeywords => "Marker Keywords",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct IndexRow {
    pub number: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition: Option<TransitionId>,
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
    pub id: MarkerId,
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
    pub clip: Option<ClipId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_frame: Option<i64>,
}

pub fn marker_rows(
    p: &Project,
    sheet_id: &SheetId,
    color: Option<&str>,
    include_clips: bool,
) -> Vec<MarkerRow> {
    let mut out: Vec<(i64, u8, usize, MarkerRow)> = Vec::new();
    for k in p.markers(sheet_id) {
        if color.is_some_and(|c| k.color != c) {
            continue;
        }
        let dur = k.duration.max(1);
        let end = k.at + dur;
        let media_at = p
            .shown_clip(sheet_id, k.at)
            .and_then(|c| Some((c.media()?, clip_markers::media_frame(p, c, k.at)?)));
        out.push((
            k.at,
            0,
            0,
            MarkerRow {
                number: 0,
                id: k.id,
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
                media: media_at.as_ref().map(|(m, _)| *m),
                source_frame: media_at.as_ref().map(|(_, f)| *f),
                track: None,
                clip: None,
            },
        ));
    }
    if include_clips {
        for t in p.tracks(sheet_id) {
            let group = if t.kind == TrackKind::Video { 1 } else { 2 };
            let tnum = t.number();
            for c in t.every_clip() {
                for (k, on) in clip_markers::placed(p, c) {
                    if color.is_some_and(|want| k.color != want) {
                        continue;
                    }
                    let media_frame = clip_markers::media_frame(p, c, on.start);
                    let duration = on.end - on.start;
                    out.push((
                        on.start,
                        group,
                        tnum,
                        MarkerRow {
                            number: 0,
                            id: k.id,
                            name: k.name.clone(),
                            color: k.color.clone(),
                            note: k.note.clone(),
                            keywords: k.keywords.clone(),
                            at: on.start,
                            end: on.end,
                            duration,
                            start_tc: p.timecode(on.start),
                            end_tc: p.timecode(on.end),
                            duration_tc: p.length_timecode(duration),
                            track: Some(t.place()),
                            clip: Some(c.id),
                            media: media_frame.and(c.media()),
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

pub fn media_timecode(p: &Project, m: &crate::model::Media, frame: i64) -> String {
    let rate = m.rate(p.settings.fps);
    let start = m.timecode_at(rate).round() as i64;
    let drop = m.info.timecode.as_ref().is_some_and(|tc| tc.drop_frame);
    crate::time::format_timecode(frame, rate, start, drop)
}

pub fn source_timecode(p: &Project, c: &Clip, frame: i64) -> String {
    let Some(m) = p.clip_media(c) else {
        return crate::time::format_timecode(frame, p.fps(), 0, false);
    };
    let rate = m.rate(p.settings.fps);
    let per = rate.over(p.fps());
    let first = (crate::pace::at_rate(frame as f64, per) + crate::pace::TIME_EPS).floor() as i64;
    media_timecode(p, m, first)
}

fn markers_over<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    c: Timed<&'a Clip>,
) -> impl Iterator<Item = &'a Marker> {
    let of_timeline = (p.markers(sheet_id).iter())
        .filter(move |k| k.at < c.end() && k.at + k.duration.max(1) > c.start);
    clip_markers::shown(p, c).chain(of_timeline)
}

pub fn notes(p: &Project, sheet_id: &SheetId, c: Timed<&Clip>) -> String {
    markers_over(p, sheet_id, c)
        .map(|k| k.note.trim())
        .filter(|n| !n.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn keywords(p: &Project, sheet_id: &SheetId, c: Timed<&Clip>) -> String {
    let mut out: Vec<&str> = Vec::new();
    for kw in markers_over(p, sheet_id, c).flat_map(|k| k.keywords.iter()) {
        if !out.contains(&kw.as_str()) {
            out.push(kw);
        }
    }
    out.join(", ")
}
