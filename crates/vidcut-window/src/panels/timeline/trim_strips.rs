use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Painter, Rect, Sense, Stroke,
    StrokeKind, pos2, vec2,
};
use vidcut_commands::{EditCommand, Request};
use vidcut_project::model::{Clip, ClipId, Project, SheetId, Timed, TrackId};

use crate::bridge;
use crate::bridge::{TileKey, Tiled};
use crate::controls::theme;
use crate::controls::theme::fit;
use crate::controls::tiles;
use crate::frame::workspace::Workspace;
use crate::panels::timeline::{EditSel, Side};
use vidcut_project::lookup::filmstrip;
use vidcut_project::model::{Edge, Media};

const GAP: f32 = 18.0;
const BAR: f32 = 5.0;
pub(crate) const ROLL_GRAB: f32 = 24.0;
const FADE_GRAB: f32 = 8.0;

pub(crate) fn band_height(area: Rect) -> f32 {
    2.0 * strip_height(area) + GAP
}

fn strip_height(area: Rect) -> f32 {
    (area.height() * 0.14).clamp(36.0, 72.0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TrimAnchor {
    track: TrackId,
    out: Option<(ClipId, i64)>,
    inc: Option<(ClipId, i64)>,
}

impl TrimAnchor {
    fn of(track: TrackId, out: Option<Timed<&Clip>>, inc: Option<Timed<&Clip>>) -> Self {
        let held = |c: Option<Timed<&Clip>>| c.map(|c| (c.id, c.duration));
        Self {
            track,
            out: held(out),
            inc: held(inc),
        }
    }

    fn holds(&self, track: TrackId, out: Option<Timed<&Clip>>, inc: Option<Timed<&Clip>>) -> bool {
        let id = |h: Option<(ClipId, i64)>| h.map(|(id, _)| id);
        self.track == track
            && id(self.out) == out.map(|c| c.id)
            && id(self.inc) == inc.map(|c| c.id)
    }

    fn moved(&self, out: Option<Timed<&Clip>>, inc: Option<Timed<&Clip>>) -> (i64, i64) {
        let since = |h: &Option<(ClipId, i64)>, c: Option<Timed<&Clip>>| {
            h.as_ref().zip(c).map_or(0, |((_, d), c)| c.duration - d)
        };
        (since(&self.out, out), -since(&self.inc, inc))
    }
}

struct FadeBar<'a> {
    x: &'a vidcut_project::model::Transition,
    sound: bool,
    room: (i64, i64),
    roll: bool,
    ppf: f32,
}

struct Strip<'a> {
    rect: Rect,
    clip: Timed<&'a Clip>,
    outgoing: bool,
    shift: i64,
    moved: i64,
    step: i64,
}

pub(super) fn fade_step(frames: i64, cells: f32) -> i64 {
    ((frames as f32 * 1.6 / cells.max(1.0)).ceil() as i64).max(1)
}

pub(super) fn grown(before: i64, after: i64, grow: i64, room: (i64, i64)) -> (i64, i64) {
    let side = |s: i64, room: i64| {
        if s == 0 {
            0
        } else {
            (s + grow).max(1).min(room)
        }
    };
    (side(before, room.0), side(after, room.1))
}

fn beside_roll(cut: f32, at: f32, toward: f32) -> f32 {
    let clear = (ROLL_GRAB + FADE_GRAB) / 2.0;
    cut + toward * (toward * (at - cut)).max(clear)
}

pub(crate) type Ends<'a> = (Option<Timed<&'a Clip>>, Option<Timed<&'a Clip>>);

pub(super) type Held = Option<(Side, i64, bool)>;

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

impl Workspace {
    fn reach(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        side: Side,
        (out, inc): Ends,
    ) -> Option<(i64, i64)> {
        let alone = !self.linked_selection();
        let trim = |c: &Clip, edge| {
            let ripple = self.trim_ripple().rippling(p, sheet_id, c.id);
            filmstrip::trim_reach(p, sheet_id, &[c.id], edge, alone, ripple)
        };
        match (side, out, inc) {
            (Side::Out, Some(o), _) => Some(trim(&o, Edge::Tail)),
            (Side::In, _, Some(i)) => Some(trim(&i, Edge::Head)),
            (Side::Both, Some(o), Some(_)) => {
                Some(bridge::ask().roll_reach(p, sheet_id, o.id, alone))
            }
            _ => None,
        }
    }

    pub(crate) fn anchored(&mut self, track: TrackId, (out, inc): Ends) -> (i64, i64) {
        if !self
            .timeline
            .trim_anchor
            .as_ref()
            .is_some_and(|a| a.holds(track, out, inc))
        {
            self.timeline.trim_anchor = Some(TrimAnchor::of(track, out, inc));
        }
        self.timeline
            .trim_anchor
            .as_ref()
            .map_or((0, 0), |a| a.moved(out, inc))
    }

    pub(crate) fn trim_held(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        e: EditSel,
        handles: &[(Side, Option<egui::Response>)],
    ) -> Held {
        let ppf = self.timeline.options.ppf.max(0.01) as f32;
        let held = handles.iter().find_map(|(side, r)| {
            let r = r.as_ref().filter(|r| r.dragged() || r.drag_stopped())?;
            let (lo, hi) = self.reach(p, sheet_id, *side, ends(p, sheet_id, e))?;
            let by = match r.total_drag_delta() {
                Some(d) => {
                    let by = ((d.x / ppf).round() as i64).clamp(lo, hi);
                    ui.data_mut(|m| m.insert_temp(r.id, by));
                    by
                }
                None => ui.data_mut(|m| m.remove_temp::<i64>(r.id)).unwrap_or(0),
            };
            Some((*side, by, r.drag_stopped()))
        });
        self.timeline.strip_drag = match held {
            Some((side, by, false)) if by != 0 => Some((EditSel { side, ..e }, by)),
            _ => None,
        };
        held
    }

    pub(crate) fn trim_dropped(&mut self, sheet_id: &SheetId, e: EditSel, held: Held) {
        if let Some((side, by, true)) = held
            && by != 0
        {
            self.timeline.edit = Some(EditSel {
                at: e.at,
                side,
                track: e.track,
            });
            self.nudge_edit(sheet_id, side, by);
        }
    }

    pub(crate) fn trim_strips(
        &mut self,
        ui: &mut egui::Ui,
        band: Rect,
        p: &Project,
        sheet_id: &SheetId,
        e: EditSel,
    ) {
        ui.allocate_rect(band, Sense::hover());
        let (out, inc) = ends(p, sheet_id, e);
        if p.tracks(sheet_id).by_id(e.track).is_none() {
            return;
        }
        let (out_moved, in_moved) = self.anchored(e.track, (out, inc));
        let row = (band.height() - GAP) / 2.0;
        let h = (row - BAR).max(8.0);
        let aspect = p.width() as f32 / p.height().max(1) as f32;
        let w = (h * aspect).max(8.0);
        let cut = band.center().x.round();
        let fade = self.trim_transition(p, sheet_id, e);
        let step = fade
            .as_ref()
            .map_or(1, |x| fade_step(x.before + x.after, band.width() / w));
        let fx = |d: i64| cut + d as f32 / step as f32 * w;
        let top = Rect::from_min_size(band.min, vec2(band.width(), row));
        let bottom = Rect::from_min_size(
            pos2(band.left(), band.bottom() - row),
            vec2(band.width(), row),
        );
        let gap = Rect::from_x_y_ranges(band.x_range(), top.bottom()..=bottom.top());
        let grab = |rect: Rect, width: f32, label: &str| {
            let at = Rect::from_center_size(pos2(cut, rect.center().y), vec2(width, rect.height()));
            let r = ui
                .interact(at, ui.scope_id().with(("trim-strip", label)), Sense::drag())
                .on_hover_cursor(CursorIcon::ResizeHorizontal);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Unknown, true, label));
            r
        };
        let handles = [
            (Side::Out, out.map(|_| grab(top, 12.0, "Trim the Out"))),
            (Side::In, inc.map(|_| grab(bottom, 12.0, "Trim the In"))),
            (
                Side::Both,
                out.and(inc).map(|_| grab(gap, ROLL_GRAB, "Roll the edit")),
            ),
        ];
        let active = self.trim_held(ui, p, sheet_id, e, &handles);
        let reach = |side: Side| self.reach(p, sheet_id, side, (out, inc));
        let shift = |side: Side| shift_of(active, side);
        let painter = ui.painter_at(band);
        let ppp = ui.ctx().pixels_per_point();
        for strip in [
            out.map(|clip| Strip {
                rect: top,
                clip,
                outgoing: true,
                shift: shift(Side::Out),
                moved: out_moved,
                step,
            }),
            inc.map(|clip| Strip {
                rect: bottom,
                clip,
                outgoing: false,
                shift: shift(Side::In),
                moved: in_moved,
                step,
            }),
        ]
        .into_iter()
        .flatten()
        {
            self.paint_strip(&painter, p, &strip, cut, w, ppp);
        }
        let (ok, stop) = (theme::colors().ok, theme::colors().error);
        let mark = |rect: Rect, width: f32, color: Color32| {
            let r = Rect::from_center_size(pos2(cut, rect.center().y), vec2(width, rect.height()));
            painter.rect_filled(r, CornerRadius::same(1), color);
        };
        if let Some((_, hi)) = reach(Side::Out) {
            mark(top, 3.0, if shift(Side::Out) >= hi { stop } else { ok });
        }
        if let Some((lo, _)) = reach(Side::In) {
            mark(bottom, 3.0, if shift(Side::In) <= lo { stop } else { ok });
        }
        if let Some(x) = &fade {
            let sound = bridge::ask().sound_paired(p, sheet_id, x.from, x.to);
            let room = bridge::ask()
                .dissolve_room(p, sheet_id, e.track, e.at)
                .unwrap_or((x.before, x.after));
            let bar = FadeBar {
                x,
                sound,
                room,
                roll: out.is_some() && inc.is_some(),
                ppf: w / step as f32,
            };
            self.fade_bar(ui, &painter, [gap, top, bottom], e, &bar, &fx);
        }
        if out.is_some() && inc.is_some() {
            mark(gap.shrink2(vec2(0.0, 4.0)), 3.0, Color32::WHITE);
        }
        self.trim_dropped(sheet_id, e, active);
    }

    fn fade_bar(
        &mut self,
        ui: &mut egui::Ui,
        painter: &Painter,
        [gap, top, bottom]: [Rect; 3],
        e: EditSel,
        bar: &FadeBar,
        fx: &dyn Fn(i64) -> f32,
    ) {
        let FadeBar {
            x,
            sound,
            room,
            roll,
            ppf,
        } = *bar;
        let edges = [
            (false, "The dissolve's start"),
            (true, "The dissolve's end"),
        ]
        .map(|(end, label)| {
            let (at, toward) = match (end, x.before, x.after) {
                (false, 0, _) => (fx(0), 1.0),
                (false, b, _) => (fx(-b), -1.0),
                (true, _, 0) => (fx(0), -1.0),
                (true, _, a) => (fx(a), 1.0),
            };
            let at = if roll {
                beside_roll(fx(0), at, toward)
            } else {
                at
            };
            let r = ui
                .interact(
                    Rect::from_center_size(pos2(at, gap.center().y), vec2(FADE_GRAB, gap.height())),
                    ui.scope_id().with(("trim-fade", end)),
                    Sense::drag(),
                )
                .on_hover_cursor(CursorIcon::ResizeHorizontal);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Unknown, true, label));
            (end, r)
        });
        let grow = edges.iter().find_map(|(end, r)| {
            if !(r.dragged() || r.drag_stopped()) {
                return None;
            }
            let grow = match r.total_drag_delta() {
                Some(d) => {
                    let frames = (d.x / ppf).round() as i64;
                    let grow = if *end { frames } else { -frames };
                    ui.data_mut(|m| m.insert_temp(r.id, grow));
                    grow
                }
                None => ui.data_mut(|m| m.remove_temp::<i64>(r.id)).unwrap_or(0),
            };
            Some((grow, r.drag_stopped()))
        });
        let (before, after) = grow.map_or((x.before, x.after), |(g, _)| {
            grown(x.before, x.after, g, room)
        });
        let bar = Rect::from_x_y_ranges(
            fx(-before)..=fx(after),
            gap.shrink2(vec2(0.0, 2.0)).y_range(),
        );
        painter.rect_filled(bar, CornerRadius::same(2), Color32::from_white_alpha(40));
        painter.rect_stroke(
            bar,
            CornerRadius::same(2),
            Stroke::new(1.0, Color32::from_white_alpha(190)),
            StrokeKind::Inside,
        );
        let name = if x.name.is_empty() {
            "Cross Dissolve"
        } else {
            &x.name
        };
        painter.text(
            bar.left_center() + vec2(4.0, 0.0),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(11.0),
            Color32::WHITE,
        );
        for (at, row) in [(fx(-before), top), (fx(after), bottom)] {
            let r = Rect::from_center_size(pos2(at, row.bottom() - BAR / 2.0), vec2(2.0, BAR));
            painter.rect_filled(r, CornerRadius::ZERO, Color32::WHITE);
        }
        if let Some((_, true)) = grow
            && (before, after) != (x.before, x.after)
        {
            self.send_request(Request::Edit(EditCommand::EditDissolve(
                crate::panels::timeline::fades::resized(
                    e.track,
                    e.at,
                    (before, after),
                    sound,
                    &crate::panels::timeline::fades::kind(x),
                ),
            )));
        }
    }

    fn paint_strip(&self, painter: &Painter, p: &Project, s: &Strip, cut: f32, w: f32, ppp: f32) {
        let c = s.clip;
        let step = s.step.max(1);
        let h = (s.rect.height() - BAR).max(8.0);
        let left = ((cut - s.rect.left()) / w).ceil() as i64 + 1;
        let right = ((s.rect.right() - cut) / w).ceil() as i64 + 1;
        let middle = (s.shift as f32 / step as f32).round() as i64;
        let media = p
            .clip_media(&c)
            .filter(|m| m.info.video.is_some() && c.video);
        let aspect = media.and_then(Media::aspect).unwrap_or(w / h);
        let height = tiles::tile_height(h * ppp);
        let width = (height as f32 * aspect).round().max(1.0) as u32;
        let (first, last) = if s.outgoing {
            (1 - c.duration, s.shift)
        } else {
            (s.shift, c.duration - 1)
        };
        let tint = c
            .shown_color(p.clip_media(&c))
            .and_then(theme::clip_color)
            .unwrap_or(theme::colors().clip);
        let base = if s.outgoing { 1.0 } else { 0.0 };
        let numbers = ((middle - left)..=(middle + right)).map(|k| k * step);
        for f in filmstrip::strip(p, c, s.outgoing, numbers) {
            let inside = (first..=last).contains(&f.number);
            if f.source.is_none() && !inside {
                continue;
            }
            let x = cut + ((f.number - s.shift) as f32 / step as f32 - base) * w;
            let cell = Rect::from_min_size(pos2(x, s.rect.top()), vec2(w, h));
            painter.rect_filled(cell.shrink(0.5), CornerRadius::ZERO, Color32::from_gray(18));
            let texture = media.zip(f.source).and_then(|(m, frame)| {
                let key = TileKey {
                    of: Tiled::Media(m.id),
                    frame,
                    height,
                };
                let t = self.desk.tiles.as_ref()?;
                t.want(p, m, &key, width)
                    .or_else(|| t.nearest(m.id, height, frame, 2))
            });
            if let Some(texture) = texture {
                let rect = fit(cell.shrink(1.0), aspect);
                tiles::paint(&texture, painter, rect, Color32::WHITE);
            }
            let bar = Rect::from_min_size(pos2(x, cell.bottom()), vec2(w, BAR));
            let color = if inside { tint } else { Color32::from_gray(90) };
            painter.rect_filled(bar.shrink2(vec2(0.0, 1.0)), CornerRadius::ZERO, color);
            let number = f.number + s.moved;
            let label = if number == 0 {
                "0".to_string()
            } else {
                format!("{number:+}")
            };
            for (offset, color) in [
                (vec2(1.0, 1.0), Color32::BLACK),
                (vec2(0.0, 0.0), Color32::WHITE),
            ] {
                painter.text(
                    cell.center() + offset,
                    Align2::CENTER_CENTER,
                    &label,
                    FontId::proportional(11.0),
                    color,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(id: &str, duration: i64) -> Timed {
        serde_json::from_value(serde_json::json!({
            "id": id, "media": "m1", "start": 0, "duration": duration,
            "source_in": 0, "video": true, "enabled": true
        }))
        .unwrap()
    }

    #[test]
    fn a_one_second_dissolve_shows_three_frames_a_cell_across_sixteen_cells() {
        assert_eq!(fade_step(30, 16.0), 3);
    }

    #[test]
    fn a_dissolve_starting_on_the_edit_grows_only_after_it() {
        assert_eq!(grown(0, 30, 5, (100, 100)), (0, 35));
    }

    #[test]
    fn dragging_an_uneven_dissolves_end_two_frames_out_grows_the_side_with_media() {
        assert_eq!(grown(10, 15, 2, (10, 300)), (10, 17));
    }

    #[test]
    fn a_dissolve_edge_on_the_cut_is_grabbed_beside_the_roll_handle() {
        assert_eq!(beside_roll(100.0, 100.0, 1.0), 116.0);
    }

    #[test]
    fn numbers_count_from_where_the_edit_was_when_the_editor_opened() {
        let mut ids = vidcut_project::model::NextIds::first();
        let anchor = TrimAnchor::of(
            ids.alloc_track(),
            Some(clip("c1", 50).view()),
            Some(clip("c2", 40).view()),
        );
        let moved = anchor.moved(Some(clip("c1", 21).view()), Some(clip("c2", 40).view()));
        assert_eq!(moved, (-29, 0));
    }
}
