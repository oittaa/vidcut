use eframe::egui::{
    Align2, Color32, CornerRadius, Painter, Pos2, Rangef, Rect, Stroke, pos2, vec2,
};
use vidcut_project::model::{ClipId, Cue, CueId, Project, SheetId, SubtitleTrack, SubtitleTrackId};
use vidcut_project::shared::SharedVec;
use vidcut_project::speakers::Speakers;

use super::board::{Font, Item, Lane, Of, Spot, Stage};
use super::geometry::{Scale, TrackRect};
use crate::bridge::Picked;
use crate::controls::theme;
use vidcut_project::model::Edge;

pub(crate) const DESTINATION: f32 = 26.0;
const EDGE: f32 = 8.0;
const LEAST_TEXT: f32 = 24.0;
const FILL: Color32 = Color32::from_rgb(52, 98, 108);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CueHit {
    Body(CueId),
    Edge(CueId, Edge),
}

impl CueHit {
    pub(crate) fn cue(&self) -> CueId {
        match self {
            Self::Body(id) | Self::Edge(id, _) => *id,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CueMenu {
    pub(crate) upper: bool,
    pub(crate) track: SubtitleTrackId,
    pub(crate) cue: Option<CueId>,
}

fn lanes(cues: &[Cue]) -> Vec<(usize, usize)> {
    let mut out = vec![(0, 1); cues.len()];
    let mut i = 0;
    while i < cues.len() {
        let mut ends: Vec<i64> = Vec::new();
        let mut reach = i64::MIN;
        let mut j = i;
        while j < cues.len() && (j == i || cues[j].start < reach) {
            let c = &cues[j];
            let lane = match ends.iter().position(|&e| e <= c.start) {
                Some(l) => {
                    ends[l] = c.end();
                    l
                }
                None => {
                    ends.push(c.end());
                    ends.len() - 1
                }
            };
            out[j].0 = lane;
            reach = reach.max(c.end());
            j += 1;
        }
        for o in &mut out[i..j] {
            o.1 = ends.len();
        }
        i = j;
    }
    out
}

pub(super) fn placed<'a>(
    t: &'a SubtitleTrack,
    scale: &Scale,
    row: Rect,
) -> impl Iterator<Item = (&'a Cue, Rect)> + 'a {
    let scale = *scale;
    let (a, b) = scale.visible(row.left(), row.right());
    lanes(&t.cues)
        .into_iter()
        .zip(&t.cues)
        .filter(move |(_, c)| c.end() >= a && c.start <= b)
        .map(move |(lane, c)| (c, in_lane(&scale, row, c, lane)))
}

fn in_lane(scale: &Scale, row: Rect, c: &Cue, (lane, count): (usize, usize)) -> Rect {
    let x0 = scale.xf(c.start);
    let x1 = scale.xf(c.end()).max(x0 + 1.0);
    let h = (row.height() + 1.0) / count as f32;
    let top = (row.top() + h * lane as f32).round();
    let bottom = if lane + 1 == count {
        row.bottom()
    } else {
        (row.top() + h * (lane + 1) as f32).round() - 1.0
    };
    Rect::from_x_y_ranges(x0..=x1, Rangef::new(top, bottom))
}

struct CuesFrom {
    cues: SharedVec<Cue>,
    shown: bool,
    picked: Picked<CueId>,
    speakers: Speakers,
    lanes: Vec<(usize, usize)>,
    longest: i64,
}

impl CuesFrom {
    fn items(&self, fill: Color32) -> Vec<Item> {
        let mut items = Vec::with_capacity(self.cues.len());
        for (c, &(at, of)) in self.cues.iter().zip(&self.lanes) {
            let (span, lane) = ((c.start, c.end()), Lane { at, of });
            items.push(Item::cue(span, lane, fill));
            let color = self.speakers.color_of(c);
            if let Some([r, g, b]) = color.as_deref().and_then(vidcut_project::subtitles::rgb) {
                items.push(Item::speaker(span, lane, Color32::from_rgb(r, g, b)));
            }
            if self.picked.contains(&c.id) {
                items.push(Item::chosen(span, lane, theme::colors().accent));
            }
        }
        items
    }

    fn within(&self, (a, b): (i64, i64)) -> impl Iterator<Item = (usize, (usize, usize))> {
        let first = (self.cues).partition_point(|c| c.start.saturating_add(self.longest) < a);
        let cues = self.cues.iter().enumerate().skip(first);
        cues.take_while(move |(_, c)| c.start <= b)
            .filter(move |(_, c)| c.end() >= a)
            .map(|(at, _)| (at, self.lanes[at]))
    }
}

pub(crate) fn hit(t: &SubtitleTrack, scale: &Scale, row: Rect, pos: Pos2) -> Option<CueHit> {
    if !row.contains(pos) {
        return None;
    }
    let placed: Vec<(&Cue, Rect)> = placed(t, scale, row).collect();
    for (c, r) in placed.iter().rev() {
        if !r.y_range().contains(pos.y) || pos.x < r.left() - 2.0 || pos.x > r.right() + 2.0 {
            continue;
        }
        let edge = EDGE.min(r.width() / 3.0);
        if pos.x - r.left() <= edge {
            return Some(CueHit::Edge(c.id, Edge::Head));
        }
        if r.right() - pos.x <= edge {
            return Some(CueHit::Edge(c.id, Edge::Tail));
        }
        if r.x_range().contains(pos.x) {
            return Some(CueHit::Body(c.id));
        }
    }
    None
}

pub(crate) fn unlocked(p: &Project, sheet_id: &SheetId, cues: &[CueId]) -> Vec<CueId> {
    cues.iter()
        .copied()
        .filter(|&q| {
            p.find_cue(sheet_id, q)
                .is_some_and(|(t, _)| !p.subtitles(sheet_id)[t].locked)
        })
        .collect()
}

pub(crate) fn unlocked_clips(
    p: &Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    at: Option<i64>,
) -> Vec<ClipId> {
    clips
        .iter()
        .copied()
        .filter(|&id| {
            p.find_clip(sheet_id, id).is_some_and(|(t, c)| {
                let clip = p.tracks(sheet_id).at(t).clips.at(c);
                !p.tracks(sheet_id).at(t).locked
                    && at.is_none_or(|at| clip.start < at && at < clip.end())
            })
        })
        .collect()
}

pub(super) fn one_line(text: &str) -> String {
    vidcut_project::subtitles::plain(text)
        .lines()
        .collect::<Vec<_>>()
        .join(" / ")
}

fn hatch(painter: &Painter, rect: Rect) {
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        painter.line_segment(
            [pos2(x, rect.bottom()), pos2(x + rect.height(), rect.top())],
            Stroke::new(1.0, Color32::from_black_alpha(90)),
        );
        x += 8.0;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_track(
    painter: &Painter,
    tr: &TrackRect,
    scale: &Scale,
    t: &SubtitleTrack,
    speakers: &Speakers,
    selected: &Picked<CueId>,
    compact: bool,
    typing: &[(CueId, &str)],
    stage: &mut Stage<'_>,
) {
    let rect = tr.rect;
    painter.rect_filled(rect, CornerRadius::ZERO, theme::colors().track);
    let fill = if t.shown {
        FILL
    } else {
        let track = theme::colors().track;
        let mix = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
        Color32::from_rgb(
            mix(FILL.r(), track.r()),
            mix(FILL.g(), track.g()),
            mix(FILL.b(), track.b()),
        )
    };
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let spot = Spot {
        painter: &painter,
        tr,
        scale,
        trims: false,
        flags: 0,
    };
    let same = |was: &CuesFrom| {
        SharedVec::ptr_eq(&was.cues, &t.cues)
            && was.shown == t.shown
            && was.picked.same(selected)
            && was.speakers == *speakers
    };
    let from = stage.items(spot, Of::Cues(t.id), same, || {
        let from = CuesFrom {
            cues: t.cues.clone(),
            shown: t.shown,
            picked: selected.clone(),
            speakers: speakers.clone(),
            lanes: lanes(&t.cues),
            longest: t.cues.iter().map(|c| c.duration).max().unwrap_or(0),
        };
        let items = from.items(fill);
        (from, items)
    });
    let seen = scale.visible(rect.left(), rect.right());
    let wide = f64::from(LEAST_TEXT) / scale.ppf;
    let read = from.within(seen).filter(|_| !compact);
    let mut shown = Vec::new();
    let read = read.map(|(at, lane)| (&t.cues[at], lane));
    for (c, lane) in read.filter(|(c, _)| c.duration as f64 >= wide) {
        let r = in_lane(scale, rect, c, lane).shrink2(vec2(0.5, 0.0));
        if r.width() < LEAST_TEXT || r.height() < 10.0 {
            continue;
        }
        let text = typing
            .iter()
            .find(|(id, _)| *id == c.id)
            .map_or(c.text.as_str(), |(_, text)| *text);
        shown.push((r, text));
    }
    let seen = painter.clip_rect();
    stage.written(&painter, |pen| {
        for (r, text) in shown {
            let left = r.left().max(seen.left());
            let room = r.right() - left - 6.0;
            let font = Font::plain((r.height() - 4.0).clamp(8.0, 11.0));
            let line = (pen.texts).held(font, text, || (String::new(), one_line(text)));
            let run = pen.cut(&line, (room / 6.0).max(1.0) as usize);
            let at = pos2(left + 3.0, r.center().y);
            let at = Align2::LEFT_CENTER.anchor_size(at, run.size).min;
            pen.write(seen, run, at, Color32::WHITE);
        }
    });
    if t.locked {
        hatch(&painter, rect);
    }
}
