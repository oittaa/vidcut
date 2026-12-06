use eframe::egui::{self, Rect};
use serde_json::json;
use vidcut_core::model::{Project, TrackKind};
use vidcut_core::request::Page;

use super::geometry::{Hit, Rows, Scale, hit_rows};
use super::{Layout, Workspace};
use crate::gui::theme;

#[derive(Debug, Clone)]
pub struct RangeDrag {
    from: i64,
    to: i64,
    top: f32,
    tracks: Vec<String>,
}

fn frame_at(scale: &Scale, x: f32) -> i64 {
    scale.frame(x).round().max(0.0) as i64
}

fn crossed(p: &Project, rows: &Rows, a: f32, b: f32) -> Vec<String> {
    let (lo, hi) = (a.min(b), a.max(b));
    (rows.rows.iter())
        .filter(|r| r.rect.rect.bottom() > lo && r.rect.rect.top() <= hi)
        .filter(|r| {
            p.track(&r.track)
                .is_some_and(|t| t.kind == TrackKind::Audio)
        })
        .map(|r| r.track.clone())
        .collect()
}

impl Workspace {
    pub(crate) fn range_on(&self) -> bool {
        self.effects_page.page == Page::Audio
            && self.project().is_some_and(|p| p.settings.range_mode)
    }

    pub(crate) fn set_range_mode(&mut self, on: bool) {
        if self.project().is_some_and(|p| p.settings.range_mode != on) {
            self.send("project.set", json!({ "range_mode": on }));
        }
    }

    pub(crate) fn pick_track(&mut self, track: &str, add: bool) {
        match add {
            true if self.tracks.iter().any(|t| t == track) => self.tracks.retain(|t| t != track),
            true => self.tracks.push(track.to_string()),
            false => self.tracks = vec![track.to_string()],
        }
    }

    fn picked_tracks(&self, p: &Project) -> Vec<String> {
        (p.tracks.iter())
            .filter(|t| t.kind == TrackKind::Audio && self.tracks.contains(&t.id))
            .map(|t| t.id.clone())
            .collect()
    }

    pub(crate) fn top_track(&self) -> Option<String> {
        self.project()
            .and_then(|p| self.picked_tracks(p).into_iter().next())
    }

    fn picked_range(&self) -> Option<((i64, i64), Vec<String>)> {
        let p = self.project().filter(|_| self.range_on())?;
        let tracks = self.picked_tracks(p);
        if tracks.is_empty() {
            return None;
        }
        let span = match (p.marks.mark_in, p.marks.mark_out) {
            (Some(a), Some(b)) if b > a => (a, b),
            _ => {
                let at = self.snap.timeline.position;
                let under: Vec<(i64, i64)> = (tracks.iter())
                    .filter_map(|id| p.track(id))
                    .flat_map(|t| &t.clips)
                    .filter(|c| c.start <= at && at < c.end())
                    .map(|c| (c.start, c.end()))
                    .collect();
                (
                    under.iter().map(|s| s.0).min()?,
                    under.iter().map(|s| s.1).max()?,
                )
            }
        };
        Some((span, tracks))
    }

    pub(crate) fn copy_range_keys(&mut self, cut: bool) -> bool {
        let Some(((a, b), tracks)) = self.picked_range() else {
            return false;
        };
        let method = if cut { "edit.cut" } else { "edit.copy" };
        self.send(
            method,
            json!({ "range": format!("{a}f..{b}f"), "tracks": tracks }),
        );
        true
    }

    pub(crate) fn delete_range_keys(&mut self, ripple: bool) -> bool {
        let Some(((a, b), tracks)) = self.picked_range() else {
            return false;
        };
        self.send(
            "edit.delete_range",
            json!({
                "range": format!("{a}f..{b}f"),
                "tracks": tracks,
                "lift": !ripple,
                "across": ripple,
            }),
        );
        true
    }

    pub(crate) fn range_pointer(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        layout: &Layout,
    ) -> bool {
        if !self.range_on() {
            return false;
        }
        let (rows, scale) = (&layout.lower, &layout.lower_scale);
        if let Some(d) = self.timeline.range_drag.clone() {
            if let Some(now) = ui.input(|i| i.pointer.latest_pos()) {
                self.timeline.range_drag = Some(RangeDrag {
                    to: frame_at(scale, now.x),
                    tracks: crossed(p, rows, d.top, now.y),
                    ..d
                });
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
                let d = self.timeline.range_drag.take().unwrap_or(d);
                let (a, b) = (d.from.min(d.to), d.from.max(d.to));
                if b > a && !d.tracks.is_empty() {
                    self.tracks = d.tracks;
                    self.send("marks.set", json!({ "in": a, "out": b }));
                }
            }
            return true;
        }
        let Some(pos) = ui
            .input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos())
        else {
            return false;
        };
        let Some(row) = rows.at(pos.y) else {
            return false;
        };
        if p.track(&row.track)
            .is_none_or(|t| t.kind != TrackKind::Audio)
            || self.fade_on(p, rows, scale, pos, false).is_some()
        {
            return false;
        }
        let (_, what) = hit_rows(p, rows, scale, pos);
        let clip = match what {
            Hit::Clip(id) => Some(id),
            Hit::Empty => None,
            _ => return false,
        };
        if resp.drag_started() {
            let from = frame_at(scale, pos.x);
            self.timeline.range_drag = Some(RangeDrag {
                from,
                to: from,
                top: pos.y,
                tracks: vec![row.track.clone()],
            });
            return true;
        }
        if !resp.clicked() {
            return false;
        }
        let add = ui.input(|i| i.modifiers.command);
        self.pick_track(&row.track, add);
        if let Some(c) = clip.and_then(|id| p.clip(&id)) {
            let (a, b) = match (add, p.marks.mark_in, p.marks.mark_out) {
                (true, Some(i), Some(o)) => (i.min(c.start), o.max(c.end())),
                _ => (c.start, c.end()),
            };
            self.send("marks.set", json!({ "in": a, "out": b }));
        }
        true
    }

    pub(crate) fn paint_range(&self, painter: &egui::Painter, rows: &Rows, scale: &Scale) {
        if !self.range_on() {
            return;
        }
        let Some(p) = self.project() else {
            return;
        };
        let (span, tracks) = match &self.timeline.range_drag {
            Some(d) => ((d.from.min(d.to), d.from.max(d.to)), d.tracks.clone()),
            None => match self.picked_range() {
                Some(r) => r,
                None => ((0, 0), self.picked_tracks(p)),
            },
        };
        let accent = theme::colors().accent;
        for row in rows.rows.iter().filter(|r| tracks.contains(&r.track)) {
            let r = row.rect.rect;
            painter.rect_filled(r, 0.0, accent.gamma_multiply(0.06));
            if span.1 > span.0 {
                let x = scale.xf(span.0)..=scale.xf(span.1);
                let band = Rect::from_x_y_ranges(x, r.y_range());
                painter.rect_filled(band, 0.0, accent.gamma_multiply(0.22));
            }
        }
    }
}
