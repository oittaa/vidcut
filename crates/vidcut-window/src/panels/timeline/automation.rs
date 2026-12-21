use std::collections::BTreeMap;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, pos2, vec2};
use vidcut_commands::{
    AutomationClear, AutomationPaste, AutomationRemove, AutomationRow, AutomationSet,
    AutomationTrim, OneOrMany, Page, ProjectCommand, ProjectSet, Request, SoundCommand,
    TrackOrVcaRef,
};
use vidcut_project::automation::{Param, Point, line_at};
use vidcut_project::model::{Project, TrackId, TrackOrVca};
use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};
use vidcut_settings::shortcuts::Action;

use super::Layout;
use super::board::{Item, Of, Spot, Stage};
use super::geometry::{Hit, Rows, Scale};
use crate::controls::mixer::fader_text;
use crate::controls::theme;
use vidcut_project::fader::{FADER_TRAVEL, fader_db, fader_px};
use vidcut_project::lookup::automation::{Lift, Strip, nudged, shift_range, trimmed, with_drawn};

const INSET: f32 = 8.0;
const GRAB: f32 = 6.0;

#[derive(Debug, Clone, Default)]
pub(super) struct AutomationView {
    pub(super) rows: BTreeMap<TrackOrVca, Param>,
    pub(super) pencil: bool,
    pub(super) picked: Vec<(TrackOrVca, Param, i64)>,
    pub(super) range: Option<Span>,
    drag: Option<Moving>,
    clear: Option<(TrackOrVca, bool)>,
    pub(super) focus: Option<(TrackOrVca, Param)>,
}

impl AutomationView {
    pub(super) fn clear_project_state(&mut self) {
        let pencil = self.pencil;
        *self = Self {
            pencil,
            ..Self::default()
        };
    }

    pub(super) fn unpick(&mut self) {
        self.picked.clear();
        self.range = None;
    }

    pub(super) fn picked_on(&self, track: &TrackOrVca, param: Param) -> Vec<i64> {
        let mut frames: Vec<i64> = (self.picked.iter())
            .filter(|(t, p, _)| t == track && *p == param)
            .map(|x| x.2)
            .collect();
        frames.sort_unstable();
        frames.dedup();
        frames
    }

    fn picked_row(&self) -> Option<(TrackOrVca, Param)> {
        if let Some(s) = &self.range {
            return Some((s.track, s.param));
        }
        self.picked.first().map(|(t, p, _)| (*t, *p))
    }

    pub(super) fn shifted(&mut self, track: &TrackOrVca, param: Param, by: i64) {
        for (t, p, f) in &mut self.picked {
            if t == track && *p == param {
                *f += by;
            }
        }
        if let Some(s) = (self.range.as_mut()).filter(|s| &s.track == track && s.param == param) {
            s.from = (s.from + by).max(0);
            s.to = (s.to + by).max(0);
        }
    }

    pub(super) fn in_range(&self, track: &TrackOrVca, param: Param, frame: f64) -> bool {
        self.range.as_ref().is_some_and(|s| {
            &s.track == track && s.param == param && (s.from as f64..=s.to as f64).contains(&frame)
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Span {
    pub(super) track: TrackOrVca,
    pub(super) param: Param,
    pub(super) from: i64,
    pub(super) to: i64,
}

impl Span {
    pub(super) fn range(&self) -> RangeSpec {
        RangeSpec {
            start: TimeSpec::Frames(self.from),
            end: RangeEnd::At(TimeSpec::Frames(self.to)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    Point,
    Line,
    Trim(f64),
    Select(i64),
    Draw,
    Group(i64, f64),
    Whole(f64),
}

#[derive(Debug, Clone)]
struct Moving {
    track: TrackOrVca,
    param: Param,
    how: How,
    from: Vec<Point>,
    to: Vec<Point>,
    shown: Option<Vec<Point>>,
}

impl Moving {
    fn new(lane: &Lane<'_>, how: How) -> Self {
        Self {
            track: lane.id,
            param: lane.param,
            how,
            from: Vec::new(),
            to: Vec::new(),
            shown: None,
        }
    }
}

fn level(param: Param, v: f64) -> f64 {
    match param {
        Param::Fader => 1.0 - fader_px(v) / FADER_TRAVEL,
        Param::Pan => (v + 100.0) / 200.0,
        Param::Mute => v,
    }
}

fn value(param: Param, level: f64) -> f64 {
    let level = level.clamp(0.0, 1.0);
    match param {
        Param::Fader => (fader_db((1.0 - level) * FADER_TRAVEL) * 10.0).round() / 10.0,
        Param::Pan => (level * 200.0 - 100.0).round(),
        Param::Mute => f64::from(u8::from(level >= 0.5)),
    }
}

pub(super) fn value_text(param: Param, v: f64) -> String {
    match param {
        Param::Fader => fader_text(v),
        Param::Pan if v < 0.0 => format!("L {:.0}", -v),
        Param::Pan if v > 0.0 => format!("R {v:.0}"),
        Param::Pan => "C".into(),
        Param::Mute if v == 1.0 => "Muted".into(),
        Param::Mute => "Not Muted".into(),
    }
}

fn change_text(param: Param, d: f64) -> String {
    match param {
        Param::Fader => format!("{d:+.1} dB"),
        _ => format!("{d:+.0}"),
    }
}

struct PointsFrom {
    param: Param,
    points: Vec<Point>,
    chosen: Vec<i64>,
}

fn edge_at(scale: &Scale, x: f32) -> i64 {
    scale.frame(x).round().max(0.0) as i64
}

fn tip(ui: &egui::Ui, text: String) {
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        egui::Id::unique("automation-tip"),
        egui::PopupAnchor::Pointer,
    )
    .gap(12.0)
    .show(|ui| ui.label(text));
}

fn released(ui: &egui::Ui, resp: &egui::Response) -> bool {
    resp.drag_stopped() || !ui.input(|i| i.pointer.any_down())
}

pub(crate) struct Lane<'a> {
    id: TrackOrVca,
    strip: Strip<'a>,
    param: Param,
    rect: Rect,
    scale: Scale,
    points: &'a [Point],
}

impl<'a> Lane<'a> {
    pub(super) fn new(strip: Strip<'a>, param: Param, rect: Rect, scale: Scale) -> Self {
        Self {
            id: strip.id(),
            strip,
            param,
            rect,
            scale,
            points: strip.automation().points(param),
        }
    }

    pub(super) fn param(&self) -> Param {
        self.param
    }

    fn band(&self) -> Rect {
        let r = self.rect;
        r.shrink2(vec2(0.0, INSET.min(r.height() / 4.0)))
    }

    fn y_of(&self, v: f64) -> f32 {
        let band = self.band();
        band.bottom() - band.height() * level(self.param, v) as f32
    }

    fn level_at(&self, y: f32) -> f64 {
        let band = self.band();
        f64::from((band.bottom() - y) / band.height().max(1.0))
    }

    fn shown_at(&self, points: &[Point], frame: f64) -> f64 {
        line_at(points, self.param.ramp(), frame)
            .unwrap_or_else(|| self.strip.value_at(self.param, frame))
    }

    pub(super) fn pos_of(&self, k: &Point) -> Pos2 {
        pos2(self.scale.xf(k.frame), self.y_of(k.value))
    }

    fn near_point(&self, pos: Pos2) -> Option<Point> {
        let d = |k: &Point| (self.pos_of(k) - pos).length();
        (self.points.iter())
            .filter(|k| d(k) <= GRAB)
            .min_by(|a, b| d(a).total_cmp(&d(b)))
            .copied()
    }

    fn on_line(&self, pos: Pos2) -> bool {
        let shown = self.shown_at(self.points, self.scale.frame(pos.x));
        (self.y_of(shown) - pos.y).abs() <= GRAB
    }

    fn part_at(&self, frame: f64) -> Option<&[Point]> {
        (self.points.windows(2)).find(|w| (w[0].frame as f64) < frame && frame < w[1].frame as f64)
    }

    fn drawn_point(&self, pos: Pos2) -> Point {
        Point {
            frame: self.scale.under(pos.x).max(0),
            value: value(self.param, self.level_at(pos.y)),
        }
    }

    fn held_by<'m>(&self, moving: Option<&'m Moving>) -> Option<&'m Moving> {
        moving.filter(|m| m.track == self.id && m.param == self.param)
    }

    fn moved_points(&self, moving: Option<&Moving>) -> Vec<Point> {
        let mut points = self.points.to_vec();
        if let Some(m) = self.held_by(moving) {
            if let Some(shown) = &m.shown {
                return shown.clone();
            }
            for (from, to) in m.from.iter().zip(&m.to) {
                if let Some(k) = points.iter_mut().find(|k| k.frame == from.frame) {
                    *k = *to;
                }
            }
        }
        points
    }

    fn line_of(&self, points: &[Point], shown: Rect) -> Vec<Pos2> {
        let (x0, x1) = (shown.left().floor(), shown.right().ceil());
        let mut line = Vec::new();
        let mut x = x0;
        while x <= x1 {
            line.push(pos2(
                x,
                self.y_of(self.shown_at(points, self.scale.frame(x))),
            ));
            x += 2.0;
        }
        match self.param.switched() {
            true => stepped(&line),
            false => line,
        }
    }

    fn travel_by(&self, fine: bool, from: f64, (origin, now): (Pos2, Pos2)) -> f64 {
        match fine {
            true => {
                let range = self.param.range();
                let step = f64::from((origin.y - now.y).round()) * 0.1;
                let to = (from + step).clamp(*range.start(), *range.end());
                level(self.param, to) - level(self.param, from)
            }
            false => f64::from((origin.y - now.y) / self.band().height().max(1.0)),
        }
    }

    fn within(&self, points: &[Point], travel: f64) -> f64 {
        let levels = points.iter().map(|k| level(self.param, k.value));
        let low = levels.clone().fold(f64::INFINITY, f64::min);
        let high = levels.fold(f64::NEG_INFINITY, f64::max);
        match points.is_empty() {
            true => travel,
            false => travel.clamp(-low, (1.0 - high).max(-low)),
        }
    }

    fn follow(
        &self,
        (p, frames, range): (&Project, &[i64], Option<&Span>),
        m: &mut Moving,
        fine: bool,
        (origin, now): (Pos2, Pos2),
    ) -> (String, egui::CursorIcon) {
        let param = self.param;
        let at = self.scale.frame(origin.x);
        let old = self.shown_at(self.points, at);
        let change = |new: f64| {
            let by = change_text(param, new - old);
            format!("{}  {by}", value_text(param, new))
        };
        let timed = |k: Point| format!("{}  {}", value_text(param, k.value), p.timecode(k.frame));
        let lifted = |k: &Point, shift: i64, by: f64| Point {
            frame: k.frame + shift,
            value: Lift::Travel(by).moved(param, k.value),
        };
        let shift = |frames: &[i64]| {
            let (low, high) = shift_range(self.points, frames);
            let moved = (now.x - origin.x) / self.scale.ppf.max(1e-9) as f32;
            (moved.round() as i64).clamp(low, high.max(low))
        };
        match m.how {
            How::Point => {
                let from = m.from[0];
                let frame = from.frame + shift(&[from.frame]);
                let value = match fine && !param.switched() {
                    true => {
                        let range = param.range();
                        let step = f64::from((origin.y - now.y).round()) * 0.1;
                        (from.value + step).clamp(*range.start(), *range.end())
                    }
                    false => value(param, self.level_at(now.y)),
                };
                m.to = vec![Point { frame, value }];
                (timed(m.to[0]), egui::CursorIcon::Grabbing)
            }
            How::Line => {
                let up = self.travel_by(fine, old, (origin, now));
                for (to, from) in m.to.iter_mut().zip(&m.from) {
                    to.value = match up == 0.0 {
                        true => from.value,
                        false => value(param, level(param, from.value) + up),
                    };
                }
                let new = self.shown_at(&self.moved_points(Some(m)), at);
                (change(new), egui::CursorIcon::Grabbing)
            }
            How::Trim(_) => {
                let Some(s) = range else {
                    return (change(old), egui::CursorIcon::ResizeVertical);
                };
                let ends = [s.from, s.to].map(|frame| Point {
                    frame,
                    value: self.shown_at(self.points, frame as f64),
                });
                let inside = |k: &&Point| s.from < k.frame && k.frame < s.to;
                let held: Vec<Point> = (self.points.iter().filter(inside).copied())
                    .chain(ends)
                    .collect();
                let by = self.within(&held, self.travel_by(fine, old, (origin, now)));
                let own = self.strip.own(param);
                let span = (s.from, s.to);
                m.how = How::Trim(by);
                m.shown = trimmed(self.points, own, param, span, Lift::Travel(by)).ok();
                let new = (m.shown.as_deref()).map_or(old, |k| self.shown_at(k, at));
                (change(new), egui::CursorIcon::ResizeVertical)
            }
            How::Draw => {
                let k = self.drawn_point(now);
                match m.to.last_mut() {
                    Some(last) if last.frame == k.frame => *last = k,
                    _ => m.to.push(k),
                }
                m.shown = with_drawn(self.points, param, &m.to).ok();
                (timed(k), egui::CursorIcon::Crosshair)
            }
            How::Group(..) => {
                let picked = |k: &Point| frames.binary_search(&k.frame).is_ok();
                let chosen: Vec<Point> = (self.points.iter().copied())
                    .filter(|k| picked(k))
                    .collect();
                let shift = shift(frames);
                let grabbed = m.from[0];
                let by = match (param.switched(), fine) {
                    (true, _) => 0.0,
                    (false, true) => {
                        self.within(&chosen, self.travel_by(true, grabbed.value, (origin, now)))
                    }
                    (false, false) => {
                        self.within(&chosen, self.level_at(now.y) - level(param, grabbed.value))
                    }
                };
                m.how = How::Group(shift, by);
                let moved = self.points.iter().map(|k| match picked(k) {
                    true => lifted(k, shift, by),
                    false => *k,
                });
                m.shown = Some(moved.collect());
                let text = timed(lifted(&grabbed, shift, by));
                (text, egui::CursorIcon::Grabbing)
            }
            How::Whole(_) => {
                let travel = self.travel_by(fine, old, (origin, now));
                let by = self.within(self.points, travel);
                m.how = How::Whole(by);
                let moved: Vec<Point> = self.points.iter().map(|k| lifted(k, 0, by)).collect();
                let new = self.shown_at(&moved, at);
                m.shown = Some(moved);
                (change(new), egui::CursorIcon::ResizeVertical)
            }
            How::Select(_) => (String::new(), egui::CursorIcon::Text),
        }
    }
}

impl AutomationView {
    fn whole_picked(&self, lane: &Lane<'_>) -> bool {
        let picked = self.picked_on(&lane.id, lane.param);
        !lane.points.is_empty()
            && (lane.points.iter()).all(|k| picked.binary_search(&k.frame).is_ok())
    }

    pub(super) fn hover_icon(
        &self,
        ui: &egui::Ui,
        lane: &Lane<'_>,
        pos: Pos2,
        selects: impl Fn() -> bool,
    ) -> Option<egui::CursorIcon> {
        let mods = ui.input(|i| i.modifiers);
        let frame = lane.scale.frame(pos.x);
        let on_line = lane.on_line(pos);
        let free = self.picked.is_empty() && self.range.is_none();
        let part = free && lane.part_at(frame).is_some();
        if self.pencil || (mods.alt && mods.shift) {
            Some(egui::CursorIcon::Crosshair)
        } else if lane.near_point(pos).is_some() {
            Some(egui::CursorIcon::Grab)
        } else if on_line
            && !lane.param.switched()
            && (part || self.in_range(&lane.id, lane.param, frame) || self.whole_picked(lane))
        {
            Some(egui::CursorIcon::ResizeVertical)
        } else {
            (!on_line && selects()).then_some(egui::CursorIcon::Text)
        }
    }

    pub(super) fn paint_line(
        &self,
        painter: &egui::Painter,
        lane: &Lane<'_>,
        recorded: Option<Vec<Point>>,
        shade: u8,
    ) -> (Vec<Point>, Vec<i64>) {
        let (r, param) = (lane.rect, lane.param);
        painter.rect_filled(r, 0.0, Color32::from_black_alpha(shade));
        if let Some(s) = (self.range.as_ref()).filter(|s| s.track == lane.id && s.param == param) {
            let (from, to) = (lane.scale.xf(s.from), lane.scale.xf(s.to));
            let span = Rect::from_x_y_ranges(from..=to, r.y_range());
            painter.rect_filled(span, 0.0, theme::colors().accent.gamma_multiply(0.25));
        }
        let moving = lane.held_by(self.drag.as_ref());
        let red = recorded.is_some();
        let points = recorded.unwrap_or_else(|| lane.moved_points(moving));
        let color = match (red, points.is_empty()) {
            (true, _) => theme::RECORDING,
            (false, true) => Color32::from_gray(190),
            (false, false) => theme::AUTOMATION,
        };
        let shown = r.intersect(painter.clip_rect());
        let line = |points: &[Point], color| {
            let line = lane.line_of(points, shown);
            painter.add(egui::Shape::line(line, Stroke::new(1.5, color)));
        };
        if moving.is_some_and(|m| !matches!(m.how, How::Select(_))) {
            line(lane.points, Color32::from_gray(150));
        }
        line(&points, color);
        let shift = match moving.map(|m| m.how) {
            Some(How::Group(shift, _)) => shift,
            _ => 0,
        };
        let mut chosen = self.picked_on(&lane.id, param);
        chosen.iter_mut().for_each(|frame| *frame += shift);
        (points, chosen)
    }

    fn select_range(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        lane: &Lane<'_>,
        m: Moving,
        anchor: i64,
    ) {
        if let Some(now) = ui.input(|i| i.pointer.latest_pos()) {
            let f = edge_at(&lane.scale, now.x);
            self.range = Some(Span {
                track: m.track,
                param: m.param,
                from: anchor.min(f),
                to: anchor.max(f),
            });
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if !released(ui, resp) {
            self.drag = Some(m);
            return;
        }
        self.drag = None;
        let Some(s) = self.range.clone().filter(|s| s.to > s.from) else {
            self.range = None;
            return;
        };
        self.picked = (lane.points.iter())
            .filter(|k| (s.from..=s.to).contains(&k.frame))
            .map(|k| (s.track, s.param, k.frame))
            .collect();
    }

    pub(super) fn row_menu(&mut self, ui: &mut egui::Ui, strip: Strip<'_>, width: f32) {
        let id = strip.id();
        let current = (self.rows.get(&id).copied()).filter(|x| strip.params().contains(x));
        let mut chosen = current;
        egui::ComboBox::from_id_salt(("automation-row", &id))
            .width(width)
            .selected_text(current.map_or("None", Param::title))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut chosen, None, "None");
                for &param in strip.params() {
                    ui.selectable_value(&mut chosen, Some(param), param.title());
                }
            });
        if chosen != current {
            match chosen {
                Some(param) => self.rows.insert(id, param),
                None => self.rows.remove(&id),
            };
            self.unpick();
            if self.focus.as_ref().is_some_and(|(t, _)| *t == id) {
                self.focus = chosen.map(|param| (id, param));
            }
        }
    }

    pub(super) fn clear_item(&mut self, ui: &mut egui::Ui, strip: Strip<'_>) {
        let any = !strip.automation().is_empty();
        if ui
            .add_enabled(any, egui::Button::new("Clear Track Automation"))
            .clicked()
        {
            self.clear = Some((strip.id(), false));
            ui.close();
        }
    }
}

pub(crate) type AutomationClipboard = Option<(TrackOrVca, Param, Vec<Param>)>;

impl crate::panels::timeline::TimelineView {
    pub(crate) fn automation_row(
        &self,
        project: Option<&Project>,
        page: Page,
        track: &TrackOrVca,
    ) -> Option<Param> {
        let on = project.is_some_and(|p| p.automation_on());
        let shown = on && page == Page::Audio;
        let is_vca = track.is_vca();
        shown
            .then(|| self.automation.rows.get(track).copied())
            .flatten()
            .filter(|&param| !is_vca || param != Param::Pan)
    }

    pub(crate) fn set_automation(
        &mut self,
        project: Option<&Project>,
        tracks: BTreeMap<TrackOrVca, AutomationRow>,
        pencil: Option<bool>,
    ) -> Result<(), String> {
        let p = project.ok_or("Open a project first")?;
        let sheet = p.open_sheet();
        for (&id, row) in &tracks {
            let pan = row.param() == Some(Param::Pan);
            let label = id.place(p.tracks(&sheet));
            let track = id.track().and_then(|tid| p.tracks(&sheet).by_id(tid));
            match (Strip::of(p, &sheet, id), track) {
                (Some(Strip::Vca(_)), _) if pan => {
                    return Err(format!(
                        "{label} has no pan: a VCA automates fader and mute"
                    ));
                }
                (_, Some(t)) if !t.has_sound() => {
                    return Err(format!("{label} is a video track: it has no sound"));
                }
                (Some(_), _) => {}
                (None, _) => return Err(format!("there is no {label}")),
            }
        }
        for (id, row) in tracks {
            match row.param() {
                Some(param) => self.automation.rows.insert(id, param),
                None => self.automation.rows.remove(&id),
            };
        }
        if let Some(on) = pencil {
            self.automation.pencil = on;
        }
        self.automation.unpick();
        Ok(())
    }

    pub(crate) fn toggle_automation(
        &mut self,
        project: Option<&Project>,
        page: Page,
        playhead: i64,
    ) -> Option<Request> {
        let on = project.map(|p| p.automation_on())?;
        if page == Page::Audio {
            let at = TimeSpec::Frames(playhead);
            self.automation.unpick();
            return Some(Request::Sound(SoundCommand::AutomationButton {
                on: Some(!on),
                at: Some(at),
            }));
        }
        None
    }

    pub(crate) fn clear_automation_window(
        &mut self,
        project: Option<&Project>,
        playhead: i64,
        ctx: &egui::Context,
    ) -> Option<Request> {
        let (track, mut hold) = self.automation.clear.take()?;
        let (mut open, mut clear, mut cancel) = (true, false, false);
        crate::controls::dialog::window(ctx, "Clear Track Automation", &mut open, |ui| {
            crate::controls::dialog::form(ui, "clear-automation-form", |ui| {
                crate::controls::dialog::row(ui, "Controls", |ui| {
                    crate::controls::dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut hold, false, "Reset");
                        ui.selectable_value(&mut hold, true, "Hold");
                    })
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                clear = crate::controls::dialog::main_button(ui, "Clear", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if clear {
            let mode = if hold {
                AutomationClear::Hold
            } else {
                AutomationClear::Reset
            };
            let at = TimeSpec::Frames(playhead);
            let req = project
                .and_then(|p| Strip::of(p, &p.open_sheet(), track))
                .map(|_| {
                    Request::Sound(SoundCommand::AutomationClear {
                        track: TrackOrVcaRef::Id(track),
                        mode,
                        at: Some(at),
                    })
                });
            self.automation.picked.retain(|(t, _, _)| *t != track);
            self.automation.range = None;
            req
        } else {
            if open && !cancel {
                self.automation.clear = Some((track, hold));
            }
            None
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_automation(
        &self,
        page: Page,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
        sheet_id: &SheetId,
        stage: &mut Stage<'_>,
        recorded: impl Fn(Strip<'_>, Param) -> Option<Vec<Point>>,
    ) {
        for row in &rows.rows {
            let Some(t) = row
                .track
                .track()
                .and_then(|id| p.tracks(sheet_id).by_id(id))
            else {
                continue;
            };
            let key = TrackOrVca::Track(t.id);
            let Some(param) = self.automation_row(Some(p), page, &key) else {
                continue;
            };
            let lane = Lane::new(t.into(), param, row.rect.rect, *scale);
            let rec = recorded(lane.strip, param);
            let (points, chosen) = self.automation.paint_line(painter, &lane, rec, 130);
            let spot = Spot {
                painter,
                tr: &row.rect,
                scale,
                trims: false,
                flags: 0,
            };
            let same = |was: &PointsFrom| {
                was.param == param && was.chosen == chosen && was.points == points
            };
            stage.items(spot, Of::Automation(t.clips.order().row()), same, || {
                let dots = points.iter().map(|k| {
                    let color = match chosen.binary_search(&k.frame) {
                        Ok(_) => theme::colors().accent,
                        Err(_) => Color32::WHITE,
                    };
                    Item::dot(k.frame, level(param, k.value), color)
                });
                let items = dots.collect();
                let from = PointsFrom {
                    param,
                    points: points.clone(),
                    chosen: chosen.clone(),
                };
                (from, items)
            });
        }
    }

    fn selects_range(
        &self,
        page: Page,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
    ) -> bool {
        let Some(row) = rows.at(pos.y) else {
            return false;
        };
        let on_clip_part = matches!(
            super::geometry::hit_rows(p, sheet_id, rows, scale, pos).1,
            Hit::Edge(..) | Hit::Roll { .. } | Hit::AudioEdit { .. } | Hit::Slip(_)
        );
        let on_volume = row
            .track
            .track()
            .and_then(|id| p.tracks(sheet_id).by_id(id))
            .is_some_and(|t| {
                super::geometry::volume_target(t, scale, &row.rect, pos, &self.keys).is_some()
            });
        let on_fade = matches!(page, Page::Audio | Page::Edit)
            && row
                .track
                .track()
                .and_then(|id| p.tracks(sheet_id).by_id(id))
                .and_then(|t| super::geometry::fade_target(t, scale, &row.rect, pos))
                .is_some();
        pos.y < row.rect.rect.center().y && !on_clip_part && !on_volume && !on_fade
    }

    fn lane<'a>(
        &self,
        p: &'a Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        track: TrackId,
        param: Param,
    ) -> Option<Lane<'a>> {
        let t = p.tracks(sheet_id).by_id(track)?;
        let row = rows.get_track(track)?;
        Some(Lane::new(t.into(), param, row.rect.rect, *scale))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn automation_hover(
        &self,
        page: Page,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
    ) -> bool {
        let shown = rows.at(pos.y).filter(|_| rows.audio_page).and_then(|row| {
            let tid = row.track.track()?;
            let param = self.automation_row(Some(p), page, &TrackOrVca::Track(tid))?;
            self.lane(p, sheet_id, rows, scale, tid, param)
        });
        let icon = shown.and_then(|lane| {
            let selects = || self.selects_range(page, p, sheet_id, rows, scale, pos);
            self.automation.hover_icon(ui, &lane, pos, selects)
        });
        if let Some(icon) = icon {
            ui.ctx().set_cursor_icon(icon);
        }
        icon.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn automation_pointer(
        &mut self,
        page: Page,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        layout: &Layout,
    ) -> (bool, Option<Request>) {
        let (rows, scale) = (&layout.lower, &layout.lower_scale);
        let drag = self.automation.drag.clone();
        if let Some(m) = drag.filter(|m| !m.track.is_vca()) {
            let TrackOrVca::Track(id) = m.track else {
                unreachable!();
            };
            let send = match self.lane(p, sheet_id, rows, scale, id, m.param) {
                Some(lane) => self.follow_automation(ui, resp, p, &lane, m),
                None => {
                    self.automation.drag = None;
                    None
                }
            };
            return (true, send);
        }
        let Some(pos) = ui
            .input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos())
        else {
            return (false, None);
        };
        let shown = rows.at(pos.y).and_then(|row| {
            let t = p.tracks(sheet_id).by_id(row.track.track()?)?;
            let param = self.automation_row(Some(p), page, &TrackOrVca::Track(t.id))?;
            Some((row, t, self.lane(p, sheet_id, rows, scale, t.id, param)?))
        });
        let Some((row, t, lane)) = shown else {
            if resp.clicked() {
                self.automation.unpick();
                self.automation.focus = None;
            }
            return (false, None);
        };
        if !resp.clicked() && !resp.drag_started() {
            return (false, None);
        }
        let on_volume =
            super::geometry::volume_target(t, scale, &row.rect, pos, &self.keys).is_some();
        let selects = !on_volume && self.selects_range(page, p, sheet_id, rows, scale, pos);
        self.press_automation(ui, resp, &lane, pos, (on_volume, selects))
    }

    pub(crate) fn lane_pointer(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        lane: &Lane<'_>,
    ) -> Option<Request> {
        let moving = lane.held_by(self.automation.drag.as_ref());
        if let Some(m) = moving.cloned() {
            return self.follow_automation(ui, resp, p, lane, m);
        }
        let origin = ui.input(|i| i.pointer.press_origin());
        if let Some(pos) = origin.or(resp.interact_pointer_pos())
            && (resp.clicked() || resp.drag_started())
        {
            return self.press_automation(ui, resp, lane, pos, (false, true)).1;
        }
        None
    }

    fn press_automation(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        lane: &Lane<'_>,
        pos: Pos2,
        (on_volume, selects): (bool, bool),
    ) -> (bool, Option<Request>) {
        let (id, param, points) = (&lane.id, lane.param, lane.points);
        let track = TrackOrVcaRef::Id(*id);
        let view = &mut self.automation;
        view.focus = Some((*id, param));
        let hit = lane.near_point(pos);
        let mods = ui.input(|i| i.modifiers);
        let dragged = resp.drag_started();
        if view.pencil || (mods.alt && mods.shift) {
            let k = lane.drawn_point(pos);
            view.unpick();
            if resp.clicked() {
                return (
                    true,
                    Some(Request::Sound(SoundCommand::AutomationDraw {
                        track,
                        param,
                        points: vec![k],
                    })),
                );
            }
            let mut m = Moving::new(lane, How::Draw);
            m.to = vec![k];
            m.shown = with_drawn(points, param, &m.to).ok();
            view.drag = Some(m);
            return (true, None);
        }
        if resp.clicked() && mods.alt {
            let send = match (mods.command, hit) {
                (true, Some(k)) => Some(Request::Sound(SoundCommand::AutomationRemove(
                    AutomationRemove {
                        at: Some(OneOrMany::One(TimeSpec::Frames(k.frame))),
                        ..AutomationRemove::new(track, param)
                    },
                ))),
                (true, None) => None,
                (false, _) => {
                    let frame = lane.scale.under(pos.x).max(0);
                    Some(Request::Sound(SoundCommand::AutomationAdd {
                        track,
                        param,
                        at: Some(TimeSpec::Frames(frame)),
                        value: None,
                    }))
                }
            };
            return (true, send);
        }
        let Some(k) = hit else {
            if resp.clicked() {
                view.unpick();
            }
            let on_line = lane.on_line(pos);
            let frame = lane.scale.frame(pos.x);
            let part =
                (lane.part_at(frame)).filter(|_| view.picked.is_empty() && view.range.is_none());
            if on_line && dragged && !param.switched() {
                let held = if view.in_range(id, param, frame) {
                    Some(Moving::new(lane, How::Trim(0.0)))
                } else if view.whole_picked(lane) {
                    Some(Moving::new(lane, How::Whole(0.0)))
                } else {
                    part.map(|ends| Moving {
                        from: ends.to_vec(),
                        to: ends.to_vec(),
                        ..Moving::new(lane, How::Line)
                    })
                };
                if held.is_some() {
                    view.drag = held;
                    return (true, None);
                }
            }
            if on_volume || on_line {
                return (true, None);
            }
            if dragged && selects {
                let from = edge_at(&lane.scale, pos.x);
                view.picked.clear();
                view.range = Some(Span {
                    track: *id,
                    param,
                    from,
                    to: from,
                });
                view.drag = Some(Moving::new(lane, How::Select(from)));
                return (true, None);
            }
            return (false, None);
        };
        let pick = (*id, param, k.frame);
        let held = |how| Moving {
            from: vec![k],
            to: vec![k],
            ..Moving::new(lane, how)
        };
        let group = view.picked_on(id, param);
        if dragged && group.len() > 1 && group.contains(&k.frame) {
            view.drag = Some(held(How::Group(0, 0.0)));
            return (true, None);
        }
        view.range = None;
        if resp.clicked() {
            match mods.command || mods.shift {
                true if view.picked.contains(&pick) => view.picked.retain(|x| *x != pick),
                true => view.picked.push(pick),
                false => view.picked = vec![pick],
            }
            return (true, None);
        }
        view.picked = vec![pick];
        view.drag = Some(held(How::Point));
        (true, None)
    }

    fn follow_automation(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        lane: &Lane<'_>,
        mut m: Moving,
    ) -> Option<Request> {
        let (id, param) = (&lane.id, lane.param);
        let view = &mut self.automation;
        let range = view.range.clone();
        match (m.how, &range) {
            (How::Select(anchor), _) => {
                view.select_range(ui, resp, lane, m, anchor);
                return None;
            }
            (How::Trim(_), None) => {
                view.drag = None;
                return None;
            }
            _ => {}
        }
        let frames = view.picked_on(id, param);
        let (origin, now) = ui.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos()));
        let origin = origin.or(now.filter(|_| m.how == How::Draw));
        if let Some(way) = origin.zip(now) {
            let fine = ui.input(|i| i.modifiers.shift);
            let (text, icon) = lane.follow((p, &frames, range.as_ref()), &mut m, fine, way);
            tip(ui, text);
            ui.ctx().set_cursor_icon(icon);
        }
        if !released(ui, resp) {
            view.drag = Some(m);
            return None;
        }
        view.drag = None;
        let track = TrackOrVcaRef::Id(*id);
        let times = |frames: &mut dyn Iterator<Item = i64>| {
            OneOrMany::Many(frames.map(TimeSpec::Frames).collect())
        };
        let req = match m.how {
            How::Point if m.to != m.from => {
                let (from, to) = (m.from[0], m.to[0]);
                view.picked = vec![(*id, param, to.frame)];
                Request::Sound(SoundCommand::AutomationSet(AutomationSet {
                    value: Some(to.value),
                    to: (to.frame != from.frame).then_some(TimeSpec::Frames(to.frame)),
                    ..AutomationSet::new(track, param, OneOrMany::One(TimeSpec::Frames(from.frame)))
                }))
            }
            How::Line if m.to != m.from => {
                let commands = m
                    .from
                    .iter()
                    .zip(&m.to)
                    .map(|(from, to)| {
                        Request::Sound(SoundCommand::AutomationSet(AutomationSet {
                            value: Some(to.value),
                            ..AutomationSet::new(
                                track.clone(),
                                param,
                                OneOrMany::One(TimeSpec::Frames(from.frame)),
                            )
                        }))
                    })
                    .collect();
                let label = format!("Move {} Line on {}", param.title(), lane.strip.label());
                Request::Project(ProjectCommand::Apply {
                    commands,
                    label: Some(label),
                })
            }
            How::Trim(by) if by != 0.0 && m.shown.is_some() => {
                Request::Sound(SoundCommand::AutomationTrim(AutomationTrim {
                    range: range.as_ref().map(Span::range),
                    travel: Some(by),
                    ..AutomationTrim::new(track, param)
                }))
            }
            How::Draw => Request::Sound(SoundCommand::AutomationDraw {
                track,
                param,
                points: m.to,
            }),
            How::Group(shift, by) if shift != 0 || by != 0.0 => {
                view.shifted(id, param, shift);
                Request::Sound(SoundCommand::AutomationSet(AutomationSet {
                    shift: (shift != 0).then_some(shift),
                    travel: (by != 0.0).then_some(by),
                    ..AutomationSet::new(track, param, times(&mut frames.iter().copied()))
                }))
            }
            How::Whole(by) if by != 0.0 => {
                Request::Sound(SoundCommand::AutomationSet(AutomationSet {
                    travel: Some(by),
                    ..AutomationSet::new(
                        track,
                        param,
                        times(&mut lane.points.iter().map(|k| k.frame)),
                    )
                }))
            }
            _ => return None,
        };
        Some(req)
    }

    pub(crate) fn select_automation(
        &mut self,
        project: Option<&Project>,
        page: Page,
        sheet_id: &SheetId,
        all: bool,
    ) -> bool {
        let Some((track, param)) = self.automation.focus else {
            return false;
        };
        if self.automation_row(project, page, &track) != Some(param) {
            return false;
        }
        self.automation.range = None;
        self.automation.picked = match all {
            true => project
                .and_then(|p| target_points(p, sheet_id, &track, param))
                .map(|pts| pts.iter().map(|k| (track, param, k.frame)).collect())
                .unwrap_or_default(),
            false => Vec::new(),
        };
        true
    }

    pub(crate) fn nudge_automation(
        &mut self,
        project: Option<&Project>,
        page: Page,
        sheet_id: &SheetId,
        by: i64,
    ) -> (bool, Option<Request>) {
        if page != Page::Audio {
            return (false, None);
        }
        let Some((track, param)) = self.automation.picked_row() else {
            return (false, None);
        };
        if self.automation_row(project, page, &track) != Some(param) {
            return (false, None);
        }
        let frames = self.automation.picked_on(&track, param);
        let Some(points) = project.and_then(|p| target_points(p, sheet_id, &track, param)) else {
            return (false, None);
        };
        let track_ref = TrackOrVcaRef::Id(track);
        if let Some(s) = self.automation.range.clone() {
            let Ok((points, (from, to))) = nudged(points, (s.from, s.to), by) else {
                return (true, None);
            };
            let send = ((from, to) != (s.from, s.to)).then(|| {
                Request::Sound(SoundCommand::AutomationNudge {
                    track: track_ref,
                    param,
                    range: s.range(),
                    by,
                })
            });
            self.automation.range = Some(Span { from, to, ..s });
            self.automation.picked = (points.iter())
                .filter(|k| (from..=to).contains(&k.frame))
                .map(|k| (track, param, k.frame))
                .collect();
            return (true, send);
        }
        if frames.is_empty() {
            return (false, None);
        }
        let (low, high) = shift_range(points, &frames);
        let by = by.clamp(low, high.max(low));
        let send = (by != 0).then(|| {
            let at = OneOrMany::Many(frames.into_iter().map(TimeSpec::Frames).collect());
            self.automation.shifted(&track, param, by);
            Request::Sound(SoundCommand::AutomationSet(AutomationSet {
                shift: Some(by),
                ..AutomationSet::new(track_ref, param, at)
            }))
        });
        (true, send)
    }

    pub(crate) fn copy_automation(
        &mut self,
        project: Option<&Project>,
        page: Page,
        cut: bool,
    ) -> (bool, Option<Request>) {
        if page != Page::Audio {
            return (false, None);
        }
        let Some((track, param)) = self.automation.picked_row() else {
            return (false, None);
        };
        if self.automation_row(project, page, &track) != Some(param) {
            return (false, None);
        }
        if project
            .and_then(|p| Strip::of(p, &p.open_sheet(), track))
            .is_none()
        {
            return (false, None);
        }
        let track_ref = TrackOrVcaRef::Id(track);
        let range = self.automation.range.as_ref().map(Span::range);
        let at = range.is_none().then(|| {
            OneOrMany::Many(
                self.automation
                    .picked_on(&track, param)
                    .into_iter()
                    .map(TimeSpec::Frames)
                    .collect(),
            )
        });
        let cmd = if cut {
            SoundCommand::AutomationCut {
                track: track_ref,
                param,
                at,
                range,
            }
        } else {
            SoundCommand::AutomationCopy {
                track: track_ref,
                param,
                at,
                range,
            }
        };
        if cut {
            self.automation.unpick();
        }
        (true, Some(Request::Sound(cmd)))
    }

    pub(crate) fn paste_automation(
        &mut self,
        project: Option<&Project>,
        page: Page,
        sheet_id: &SheetId,
        playhead: i64,
        clipboard: AutomationClipboard,
    ) -> (bool, Option<Request>) {
        if page != Page::Audio {
            return (false, None);
        }
        let Some((copied, own, held)) = clipboard else {
            return (false, None);
        };
        let Some(p) = project else {
            return (false, None);
        };
        let target = self.target(p, sheet_id).map(|t| TrackOrVca::Track(t.id));
        let Some((track, param)) = paste_target(
            p,
            sheet_id,
            self.automation.focus.as_ref().map(|(id, _)| id),
            target.as_ref(),
            &copied,
            own,
            |id| self.automation_row(Some(p), page, id),
        ) else {
            return (false, None);
        };
        if !held.contains(&param) || (track.is_vca() && param == Param::Pan) {
            return (true, None);
        }
        let at = TimeSpec::Frames(playhead);
        self.automation.unpick();
        (
            true,
            Some(Request::Sound(SoundCommand::AutomationPaste(
                AutomationPaste {
                    at: Some(at),
                    param: Some(param),
                    ..AutomationPaste::new(TrackOrVcaRef::Id(track))
                },
            ))),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn automation_edit_menu(
        &mut self,
        project: Option<&Project>,
        page: Page,
        sheet_id: &SheetId,
        playhead: i64,
        bindings: &vidcut_settings::shortcuts::Bindings,
        clipboard: AutomationClipboard,
        ui: &mut egui::Ui,
    ) -> Vec<Request> {
        let on = project.is_some_and(|p| p.automation_on() && p.compound_path.is_empty());
        let audio = on && page == Page::Audio;
        let picked = audio
            && (self.automation.picked_row())
                .is_some_and(|(t, param)| self.automation_row(project, page, &t) == Some(param));
        let pasted = audio && clipboard.is_some();
        let mut send = Vec::new();
        for (label, action, can) in [
            ("Copy", Action::Copy, picked),
            ("Cut", Action::Cut, picked),
            ("Paste", Action::Paste, pasted),
            ("Erase", Action::Delete, picked),
        ] {
            if (ui.add_enabled(can, egui::Button::new(bindings.named(label, action)))).clicked() {
                match action {
                    Action::Copy => send.extend(self.copy_automation(project, page, false).1),
                    Action::Cut => send.extend(self.copy_automation(project, page, true).1),
                    Action::Paste => {
                        send.extend(
                            self.paste_automation(
                                project,
                                page,
                                sheet_id,
                                playhead,
                                clipboard.clone(),
                            )
                            .1,
                        );
                    }
                    _ => {
                        send.extend(
                            self.delete_automation_points(project, page, sheet_id, false)
                                .1,
                        );
                    }
                }
                ui.close();
            }
        }
        ui.separator();
        let mut follows = project.is_some_and(|p| p.settings.automation_follows_edit);
        if ui.checkbox(&mut follows, "Follows Edit").clicked() {
            send.push(Request::Project(ProjectCommand::ProjectSet(ProjectSet {
                automation_follows_edit: Some(follows),
                ..ProjectSet::default()
            })));
            ui.close();
        }
        send
    }

    pub(crate) fn delete_automation_points(
        &mut self,
        project: Option<&Project>,
        page: Page,
        sheet_id: &SheetId,
        ripple: bool,
    ) -> (bool, Vec<Request>) {
        if page != Page::Audio {
            return (false, Vec::new());
        }
        if let Some(s) = self.automation.range.take() {
            self.automation.picked.clear();
            if project
                .and_then(|p| Strip::of(p, sheet_id, s.track))
                .is_none()
            {
                return (false, Vec::new());
            }
            return (
                true,
                vec![Request::Sound(SoundCommand::AutomationRemove(
                    AutomationRemove {
                        range: Some(s.range()),
                        ripple,
                        ..AutomationRemove::new(TrackOrVcaRef::Id(s.track), s.param)
                    },
                ))],
            );
        }
        if self.automation.picked.is_empty() {
            return (false, Vec::new());
        }
        let picked = std::mem::take(&mut self.automation.picked);
        let Some(p) = project else {
            return (false, Vec::new());
        };
        let mut by: BTreeMap<(TrackOrVca, &'static str), (Param, Vec<TimeSpec>)> = BTreeMap::new();
        let found = |(track, param, frame): &(TrackOrVca, Param, i64)| {
            followed_target_points(p, sheet_id, track, *param)
                .is_some_and(|pts| pts.binary_search_by_key(frame, |k| k.frame).is_ok())
        };
        for (track, param, frame) in picked.into_iter().filter(found) {
            by.entry((track, param.title()))
                .or_insert((param, Vec::new()))
                .1
                .push(TimeSpec::Frames(frame));
        }
        let any = !by.is_empty();
        let send = by
            .into_iter()
            .map(|((track, _), (param, at))| {
                Request::Sound(SoundCommand::AutomationRemove(AutomationRemove {
                    at: Some(OneOrMany::Many(at)),
                    ..AutomationRemove::new(TrackOrVcaRef::Id(track), param)
                }))
            })
            .collect();
        (any, send)
    }

    pub(crate) fn automation_rows_state(
        &self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> BTreeMap<String, Param> {
        self.automation
            .rows
            .iter()
            .filter_map(|(&id, &param)| Some((Strip::of(p, sheet_id, id)?.label(), param)))
            .collect()
    }
}

fn target_points<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    id: &TrackOrVca,
    param: Param,
) -> Option<&'a [Point]> {
    match id {
        TrackOrVca::Track(id) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| t.head.automation.points(param)),
        TrackOrVca::Vca(id) => (param != Param::Pan)
            .then(|| p.vca(*id).map(|v| v.automation.points(param)))
            .flatten(),
    }
}

fn followed_target_points<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    id: &TrackOrVca,
    param: Param,
) -> Option<&'a [Point]> {
    match id {
        TrackOrVca::Track(id) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| p.followed(t).points(param)),
        TrackOrVca::Vca(id) => (param != Param::Pan)
            .then(|| p.vca(*id).map(|v| p.followed_vca(v).points(param)))
            .flatten(),
    }
}

fn paste_target(
    p: &Project,
    sheet_id: &SheetId,
    focus: Option<&TrackOrVca>,
    target: Option<&TrackOrVca>,
    copied: &TrackOrVca,
    own: Param,
    row: impl Fn(&TrackOrVca) -> Option<Param>,
) -> Option<(TrackOrVca, Param)> {
    let valid = |id: &TrackOrVca| match id {
        TrackOrVca::Track(id) => p
            .tracks(sheet_id)
            .by_id(*id)
            .is_some_and(|t| t.kind == vidcut_project::model::TrackKind::Audio),
        TrackOrVca::Vca(id) => p.vca(*id).is_some(),
    };
    let track = *focus
        .filter(|id| valid(id))
        .or_else(|| target.filter(|id| valid(id)))
        .or_else(|| valid(copied).then_some(copied))?;
    let param = row(&track).unwrap_or(own);
    Some((track, param))
}

fn stepped(line: &[Pos2]) -> Vec<Pos2> {
    let mut out = Vec::with_capacity(line.len() * 2);
    for w in line.windows(2) {
        out.push(w[0]);
        if w[0].y != w[1].y {
            out.push(pos2(w[1].x, w[0].y));
        }
    }
    out.extend(line.last());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{FIRST_VCA, Settings, Track, TrackKind, Vca};

    #[test]
    fn target_points_and_paste_target_cover_audio_tracks_and_vcas() {
        let mut p = Project::new(Settings::default());
        let tl = p.new_timeline("T1".into(), String::new());
        p.add_timeline(tl);
        let id = p.alloc_track_id();
        let mut a1 = Track::new(id, TrackKind::Audio);
        a1.automation.points_mut(Param::Fader).push(Point {
            frame: 10,
            value: -3.0,
        });
        p.tracks_mut(&p.open_sheet()).push(a1);
        let mut v = Vca::new(FIRST_VCA);
        v.automation.points_mut(Param::Fader).push(Point {
            frame: 20,
            value: -6.0,
        });
        p.vcas_mut().unwrap().push(v);
        let a1_id = TrackOrVca::Track(id);
        let vca1_id = TrackOrVca::Vca(FIRST_VCA);
        assert_eq!(
            target_points(&p, &p.open_sheet(), &a1_id, Param::Fader)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            target_points(&p, &p.open_sheet(), &vca1_id, Param::Fader)
                .unwrap()
                .len(),
            1
        );
        assert!(target_points(&p, &p.open_sheet(), &vca1_id, Param::Pan).is_none());
        assert_eq!(
            paste_target(
                &p,
                &p.open_sheet(),
                Some(&vca1_id),
                Some(&a1_id),
                &a1_id,
                Param::Fader,
                |_| None
            ),
            Some((vca1_id, Param::Fader))
        );
        assert_eq!(
            paste_target(
                &p,
                &p.open_sheet(),
                None,
                Some(&a1_id),
                &vca1_id,
                Param::Mute,
                |_| Some(Param::Fader)
            ),
            Some((a1_id, Param::Fader))
        );
        assert_eq!(
            paste_target(
                &p,
                &p.open_sheet(),
                None,
                None,
                &vca1_id,
                Param::Mute,
                |_| None
            ),
            Some((vca1_id, Param::Mute))
        );
    }
}
