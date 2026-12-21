use eframe::egui::{Color32, Painter, Rect, Stroke, pos2};
use serde::{Deserialize, Serialize};
use vidcut_commands::{SourceParams, TimelineRef};
use vidcut_project::model::{
    Clip, ClipId, Media, MediaId, Project, SheetId, Timed, TimelineId, TrackId,
};

use crate::controls::theme;

pub(crate) const GAP: f32 = 18.0;
pub(crate) const ROLL_GRAB: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Side {
    Out,
    In,
    Both,
    Audio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditSel {
    pub(crate) at: i64,
    pub(crate) side: Side,
    pub(crate) track: TrackId,
}

impl EditSel {
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.track == other.track
            && self.at == other.at
            && (self.side == Side::Audio) == (other.side == Side::Audio)
    }
}

pub(crate) type Ends<'a> = (Option<Timed<&'a Clip>>, Option<Timed<&'a Clip>>);

pub(crate) type Held = Option<(Side, i64, bool)>;

pub(crate) fn ends<'a>(p: &'a Project, sheet_id: &SheetId, e: EditSel) -> Ends<'a> {
    p.tracks(sheet_id).by_id(e.track).map_or((None, None), |t| {
        (t.clips.ending(e.at), t.clips.starting(e.at))
    })
}

pub(crate) fn shift_of(held: Held, side: Side) -> i64 {
    match held {
        Some((s, by, _)) if s == side || s == Side::Both => by,
        _ => 0,
    }
}

pub(crate) fn band_height(area: Rect) -> f32 {
    2.0 * strip_height(area) + GAP
}

pub(crate) fn strip_height(area: Rect) -> f32 {
    (area.height() * 0.14).clamp(36.0, 72.0)
}

pub(crate) fn preview_mark(painter: &Painter, x: f32, top: f32, bottom: f32) {
    let color = theme::colors().clip.lerp_to_gamma(Color32::WHITE, 0.5);
    let stroke = Stroke::new(1.5, color);
    painter.line_segment([pos2(x, top), pos2(x, bottom)], stroke);
    for y in [top, bottom] {
        painter.line_segment([pos2(x - 3.0, y), pos2(x + 3.0, y)], stroke);
    }
}

pub(crate) fn first_clip<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
) -> Option<Timed<&'a Clip>> {
    ids.iter()
        .filter_map(|&id| p.clip(sheet_id, id))
        .min_by_key(|c| c.start)
}

pub(crate) fn split_whole(p: &Project, media: MediaId, range: (i64, i64)) -> Option<&Media> {
    p.media(media).filter(|m| {
        let v = m.marks.video();
        let whole = (
            v.mark_in.unwrap_or(0),
            v.mark_out.unwrap_or(p.clip_frames(m)),
        );
        m.marks.audio.is_some() && range == whole
    })
}

pub(crate) fn compound_source(compound: TimelineId, nested: bool) -> SourceParams {
    match nested {
        true => SourceParams {
            timeline: Some(TimelineRef::Id(compound)),
            ..Default::default()
        },
        false => SourceParams {
            compound: Some(TimelineRef::Id(compound)),
            ..Default::default()
        },
    }
}
