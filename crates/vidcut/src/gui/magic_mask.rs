use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, PointerButton, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, Vec2,
};
use egui_phosphor::regular as icon;
use serde_json::{Map, Value, json};
use vidcut_core::model::{Clip, Grade, MagicMask, MaskClick, MaskQuality, Project};
use vidcut_core::ops::grade::GradeOf;
use vidcut_core::ops::grade_masks::time_at;
use vidcut_core::request::{Envelope, GradePalette, Page, Request};

use super::inspector::Wanted;
use super::theme;
use super::workspace::Workspace;

const DOT: f32 = 4.0;
const DOT_PICKED: f32 = 6.0;
const REACH: f32 = 10.0;
const POSITIVE: Color32 = Color32::from_rgb(51, 173, 219);
const NEGATIVE: Color32 = Color32::from_rgb(242, 0, 33);
const OFF: Color32 = Color32::from_rgb(140, 140, 140);
const TRACKED: Color32 = Color32::from_rgb(51, 173, 220);
const STALE: Color32 = Color32::from_rgb(255, 0, 0);
const DONE: Color32 = Color32::from_rgb(90, 190, 90);
const LINE: Color32 = Color32::from_rgb(90, 90, 90);
const BAR: Vec2 = Vec2::new(160.0, 8.0);
const STRIP: f32 = 2.0;
const LANDING: Duration = Duration::from_secs(2);
const MASK_TRACK: &str = "mask_track";

type Asks = Vec<(&'static str, Value)>;
type Spans = [([i64; 2], Color32)];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Add,
    Subtract,
}

#[derive(Debug, Default)]
pub(super) struct MaskPalette {
    tool: Tool,
    picked: Option<Picked>,
    held: Option<Held>,
    pub(super) hide_settings: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Picked {
    of: GradeOf,
    node: u32,
    click: usize,
}

#[derive(Debug, Clone)]
struct Held {
    pick: Picked,
    at: [f64; 2],
    moved: bool,
    sent: Option<Instant>,
}

enum Go {
    Track(&'static str, Option<i64>, Option<i64>),
    Seek(i64),
    Stop,
}

struct Rows<'a> {
    p: &'a Project,
    of: &'a GradeOf,
    n: u32,
    frame: i64,
    frames: (i64, i64),
    locked: bool,
    picked: Option<usize>,
}

fn mask_in(grade: &Grade, n: u32) -> MagicMask {
    (grade.node(n))
        .and_then(|d| d.magic_mask.clone())
        .unwrap_or_default()
}

fn trackable(mask: &MagicMask) -> bool {
    (mask.reference).is_some_and(|r| mask.clicks.iter().any(|c| c.on && c.frame == r))
}

fn whole(mask: &MagicMask, (first, last): (i64, i64)) -> bool {
    mask.current.is_some_and(|[a, b]| a <= first && b >= last)
}

fn stop(mask: &MagicMask, frame: i64, forward: bool) -> Option<i64> {
    let clicks = mask.clicks.iter().map(|c| c.frame);
    match forward {
        true => (clicks.chain(mask.current.map(|v| v[1])))
            .filter(|f| *f > frame)
            .min(),
        false => (clicks.chain(mask.current.map(|v| v[0])))
            .filter(|f| *f < frame)
            .max(),
    }
}

fn one_frame(
    mask: &MagicMask,
    (first, last): (i64, i64),
    frame: i64,
    forward: bool,
) -> Option<(Option<i64>, i64)> {
    let r = mask.reference?;
    let step = if forward { 1 } else { -1 };
    let inside = |f: i64| (first..=last).contains(&f);
    Some(match mask.current {
        Some([lo, hi]) => {
            let (edge, next) = if forward { (hi, hi + 1) } else { (lo, lo - 1) };
            match inside(next) {
                true => (Some((next - r).abs()), next),
                false => (None, edge),
            }
        }
        None if frame == r && inside(r + step) => (Some(1), r + step),
        None => (Some(0), r),
    })
}

fn track_end(mask: &MagicMask, (first, last): (i64, i64), way: &str) -> i64 {
    match way {
        "forward" => last,
        "backward" => first,
        _ => match mask.current {
            Some([lo, _]) if lo <= first => last,
            _ => first,
        },
    }
}

fn overall(mask: &MagicMask) -> Vec<([i64; 2], Color32)> {
    let Some([a, b]) = mask.tracked else {
        return Vec::new();
    };
    let Some([c, d]) = mask.current else {
        return vec![([a, b], STALE)];
    };
    let mut out = Vec::new();
    if a < c {
        out.push(([a, c - 1], STALE));
    }
    out.push(([c, d], TRACKED));
    if d < b {
        out.push(([d + 1, b], STALE));
    }
    out
}

fn color_of(c: &MaskClick) -> Color32 {
    match (c.on, c.negative) {
        (false, _) => OFF,
        (true, false) => POSITIVE,
        (true, true) => NEGATIVE,
    }
}

fn dot(painter: &egui::Painter, at: Pos2, c: &MaskClick, picked: bool) {
    let radius = match picked {
        true => DOT_PICKED,
        false => DOT,
    };
    painter.circle_filled(at, radius, color_of(c));
}

fn clip_frames(c: &Clip) -> (i64, i64) {
    (c.content_at(c.start), c.content_at(c.end() - 1))
}

fn track_bar(
    ui: &mut Ui,
    (lo, hi): (i64, i64),
    now: i64,
    (spans, mark): (&Spans, Option<(i64, Color32)>),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(BAR, Sense::click());
    let painter = ui.painter_at(rect);
    let span = (hi - lo + 1).max(1) as f32;
    let x = |f: f32| rect.left() + (f - lo as f32) / span * rect.width();
    let mid = rect.center().y;
    painter.hline(rect.x_range(), mid, Stroke::new(1.0, LINE));
    let strip = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), STRIP));
    for &([a, b], color) in spans {
        let r = Rect::from_x_y_ranges(x(a as f32)..=x(b as f32 + 1.0), strip.y_range());
        painter.rect_filled(r, 0.0, color);
    }
    if let Some((f, color)) = mark {
        painter.circle_filled(Pos2::new(x(f as f32 + 0.5), mid), STRIP / 2.0, color);
    }
    if (lo..=hi).contains(&now) {
        let line = Stroke::new(1.0, theme::colors().playhead);
        painter.vline(x(now as f32 + 0.5), rect.y_range(), line);
    }
    resp
}

fn click_list(ui: &mut Ui, mask: &MagicMask, rows: &Rows, sends: &mut Vec<Asks>) -> Option<usize> {
    let (bright, dim) = (theme::colors().text, theme::colors().text_dim);
    if mask.clicks.is_empty() {
        ui.label(RichText::new("No Mask").color(bright));
        ui.label(RichText::new("Draw a Point in the Viewer to Create a Mask").color(dim));
        return None;
    }
    let mut pick = None;
    egui::Grid::new("magic-mask-clicks").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("Overall Track");
            if whole(mask, rows.frames) {
                ui.label(RichText::new(icon::CHECK).color(DONE));
            }
        });
        ui.label("");
        track_bar(ui, rows.frames, rows.frame, (&overall(mask), None));
        ui.end_row();
        for (i, c) in mask.clicks.iter().enumerate() {
            let k = i + 1;
            let color = if rows.picked == Some(k) { bright } else { dim };
            let name = RichText::new(format!("Click {k}")).color(color);
            let name = ui.add(egui::Label::new(name).sense(Sense::click()));
            if name.clicked() {
                pick = Some(k);
            }
            let target = Workspace::mask_target(rows.of, rows.n, json!({ "click": k }));
            let trash = egui::Button::new(icon::TRASH).frame(false);
            if ui
                .add_enabled(!rows.locked, trash)
                .on_hover_text("Delete Click")
                .clicked()
            {
                let mut asks = vec![("grade.mask.clear", target.clone())];
                if let Some(t) = time_of(rows.p, rows.of, c.frame) {
                    asks.push(("player.seek", json!({ "at": t })));
                }
                sends.push(asks);
            }
            let mark = Some((c.frame, color_of(c)));
            let bar = track_bar(ui, rows.frames, rows.frame, (&[], mark));
            for r in [&name, &bar] {
                r.context_menu(|ui| {
                    let delete = egui::Button::new("Delete Stroke");
                    if ui.add_enabled(!rows.locked, delete).clicked() {
                        sends.push(vec![("grade.mask.clear", target.clone())]);
                        ui.close();
                    }
                });
            }
            ui.end_row();
        }
    });
    pick
}

fn mask_settings(ui: &mut Ui, mask: &MagicMask, rows: &Rows, sends: &mut Vec<Asks>) {
    ui.horizontal(|ui| {
        ui.label("Quality");
        for (q, text) in [
            (MaskQuality::Faster, "Faster"),
            (MaskQuality::Better, "Better"),
        ] {
            let b = egui::Button::selectable(mask.quality == q, text);
            if ui.add_enabled(has_clicks(mask, rows.locked), b).clicked() && mask.quality != q {
                let params = Workspace::mask_target(rows.of, rows.n, json!({ "quality": q }));
                sends.push(vec![("grade.mask.set", params)]);
            }
        }
    });
}

fn tool_button(ui: &mut Ui, tool: &mut Tool, (t, sign, name): (Tool, &str, &str)) {
    let text = format!("{} {sign}", icon::EYEDROPPER);
    if (ui.add(egui::Button::selectable(*tool == t, text)))
        .on_hover_text(name)
        .clicked()
    {
        *tool = t;
    }
}

fn go_button(ui: &mut Ui, (glyph, name): (&str, &str), go: Option<Go>, out: &mut Option<Go>) {
    let b = egui::Button::new(glyph).frame(false);
    if ui
        .add_enabled(go.is_some(), b)
        .on_hover_text(name)
        .clicked()
    {
        *out = go;
    }
}

fn has_clicks(mask: &MagicMask, locked: bool) -> bool {
    !locked && !mask.clicks.is_empty()
}

fn time_of(p: &Project, of: &GradeOf, frame: i64) -> Option<i64> {
    time_at(p, of, frame).ok()
}

impl Workspace {
    fn mask_target(of: &GradeOf, n: u32, extra: Value) -> Value {
        let mut m: Map<String, Value> = of.fields("clip");
        m.insert("node".into(), json!(n));
        if let Value::Object(e) = extra {
            m.extend(e);
        }
        Value::Object(m)
    }

    fn mask_ask(&mut self, asks: Vec<(&'static str, Value)>) {
        let size = self.project().and_then(|p| {
            let (method, params) = asks.first()?;
            let call = json!({ "method": method, "params": params });
            let request = Envelope::from_json(call).ok()?.request;
            let at = Some(self.snap.timeline.position);
            let large = crate::preferences::load().is_ok_and(|p| p.color.magic_mask_large);
            match &request {
                Request::GradeMaskTrack { .. } => {
                    let looks = vidcut_core::editor::mask_track_looks(p, &request, at, large);
                    looks.first().map(|l| l.size)
                }
                _ => {
                    let looks = vidcut_core::editor::mask_looks(p, &request, at, large);
                    looks.first().map(|l| l.size)
                }
            }
        });
        match size {
            Some(size) => self.ask(asks, Wanted::Mask(size)),
            None => {
                for (method, params) in asks {
                    self.send(method, params);
                }
            }
        }
    }

    fn mask_click(&mut self, of: &GradeOf, n: u32, at: [f64; 2], negative: bool) {
        let extra = json!({ "place": at, "negative": negative });
        let params = Self::mask_target(of, n, extra);
        self.mask_ask(vec![("grade.mask.click", params)]);
    }

    fn mask_tracks_running(&self) -> Vec<String> {
        let jobs = self.snap.jobs.iter();
        let tracks = jobs.filter(|j| j.unfinished() && j.kind == MASK_TRACK);
        tracks.map(|j| j.id.clone()).collect()
    }

    fn picked_click(&self, of: &GradeOf, n: u32, count: usize) -> Option<usize> {
        (self.effects_page.mask.picked.as_ref())
            .filter(|p| p.of == *of && p.node == n && p.click <= count)
            .map(|p| p.click)
    }

    pub(super) fn magic_mask_body(
        &mut self,
        ui: &mut Ui,
        grade: &Grade,
        (of, n, frame): (&GradeOf, u32, i64),
    ) {
        let Some(id) = of.clip() else {
            ui.label("Clip Grades Only");
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = p.clip(id) else {
            return;
        };
        let frames = clip_frames(c);
        let mask = mask_in(grade, n);
        let locked = grade.node(n).is_some_and(|d| d.locked);
        let running = !self.mask_tracks_running().is_empty();
        let can = !locked && !running && trackable(&mask);
        let seek = |f: Option<i64>| time_of(&p, of, f?).map(Go::Seek);
        let track = |way: &'static str| {
            let end = time_of(&p, of, track_end(&mask, frames, way));
            can.then_some(Go::Track(way, None, end))
        };
        let one = |forward: bool| {
            let (length, to) = one_frame(&mask, frames, frame, forward).filter(|_| can)?;
            let to = time_of(&p, of, to)?;
            let way = if forward { "forward" } else { "backward" };
            Some(match length {
                None => Go::Seek(to),
                Some(l) => Go::Track(way, Some(l), Some(to)),
            })
        };
        let mut go = None;
        let mut tool = self.effects_page.mask.tool;
        let mut hide = self.effects_page.mask.hide_settings;
        let mut sends: Vec<Asks> = Vec::new();
        ui.horizontal(|ui| {
            let buttons = [
                (
                    (icon::CROSSHAIR_SIMPLE, "Go To Reference Frame"),
                    seek(mask.reference),
                ),
                (
                    (icon::ARROW_LINE_LEFT, "Go To First Frame of Tracked Area"),
                    seek(stop(&mask, frame, false)),
                ),
                ((icon::CARET_LEFT, "Track One Frame Reverse"), one(false)),
                ((icon::CARET_LINE_LEFT, "Track Reverse"), track("backward")),
                ((icon::STOP, "Stop Tracking"), Some(Go::Stop)),
                (
                    (icon::ARROWS_LEFT_RIGHT, "Track Forward and Reverse"),
                    track("both"),
                ),
                ((icon::CARET_LINE_RIGHT, "Track Forward"), track("forward")),
                ((icon::CARET_RIGHT, "Track One Frame Forward"), one(true)),
                (
                    (icon::ARROW_LINE_RIGHT, "Go To Last Frame of Tracked Area"),
                    seek(stop(&mask, frame, true)),
                ),
            ];
            for (face, act) in buttons {
                go_button(ui, face, act, &mut go);
            }
            ui.separator();
            tool_button(ui, &mut tool, (Tool::Add, "+", "Add Click"));
            tool_button(ui, &mut tool, (Tool::Subtract, "−", "Subtract Click"));
            ui.separator();
            let has = has_clicks(&mask, locked);
            let invert = egui::Button::selectable(mask.invert, "Invert Mask");
            if ui.add_enabled(has, invert).clicked() {
                let params = Self::mask_target(of, n, json!({ "invert": !mask.invert }));
                sends.push(vec![("grade.mask.set", params)]);
            }
            if ui
                .add(egui::Button::selectable(!hide, "Mask Settings"))
                .clicked()
            {
                hide = !hide;
            }
        });
        self.effects_page.mask.tool = tool;
        self.effects_page.mask.hide_settings = hide;
        let rows = Rows {
            p: &p,
            of,
            n,
            frame,
            frames,
            locked,
            picked: self.picked_click(of, n, mask.clicks.len()),
        };
        let mut pick = None;
        match hide {
            true => pick = click_list(ui, &mask, &rows, &mut sends),
            false => ui.columns(2, |cols| {
                pick = click_list(&mut cols[0], &mask, &rows, &mut sends);
                mask_settings(&mut cols[1], &mask, &rows, &mut sends);
            }),
        }
        if let Some(k) = pick {
            self.effects_page.mask.picked = Some(Picked {
                of: of.clone(),
                node: n,
                click: k,
            });
        }
        for asks in sends {
            self.mask_ask(asks);
        }
        match go {
            Some(Go::Track(way, length, then)) => {
                let mut extra = json!({ "way": way });
                if let Some(l) = length {
                    extra["length"] = json!(l);
                }
                let mut asks = vec![("grade.mask.track", Self::mask_target(of, n, extra))];
                if let Some(t) = then {
                    asks.push(("player.seek", json!({ "at": t })));
                }
                self.mask_ask(asks);
            }
            Some(Go::Seek(at)) => self.send("player.seek", json!({ "at": at })),
            Some(Go::Stop) => {
                for id in self.mask_tracks_running() {
                    self.send("jobs.cancel", json!({ "job": id }));
                }
            }
            None => {}
        }
    }

    pub(super) fn mask_controls(&mut self, ui: &egui::Ui, resp: &Response, picture: Rect) -> bool {
        if self.effects_page.page != Page::Color
            || self.effects_page.palette != GradePalette::MagicMask
        {
            self.effects_page.mask.held = None;
            return false;
        }
        let Some((of, _, stored)) = self.grade_shown() else {
            return true;
        };
        let Some(n) = self.current_grade_node(&stored) else {
            return true;
        };
        let grade = self.held_grade(&of, n).cloned().unwrap_or(stored);
        let Some(node) = grade.node(n) else {
            return true;
        };
        if of.clip().is_none() || node.tool.is_mixer() {
            return true;
        }
        let Some(framing) = self.window_framing(&of, picture) else {
            return true;
        };
        let mask = node.magic_mask.clone().unwrap_or_default();
        let locked = node.locked;
        let frame = self.grade_frame(&of);
        let [fw, fh] = framing.frame;
        let screen = |[x, y]: [f64; 2]| framing.screen([x * fw, y * fh]);
        let place = |p: Pos2| {
            let [x, y] = framing.window(p);
            [(x / fw).clamp(0.0, 1.0), (y / fh).clamp(0.0, 1.0)]
        };
        let state = &mut self.effects_page.mask;
        let here = |h: &Held| h.pick.of == of && h.pick.node == n;
        if state.held.as_ref().is_some_and(|h| !here(h)) {
            state.held = None;
        }
        let landed = |h: &Held| {
            h.sent.is_some_and(|t| {
                t.elapsed() > LANDING
                    || (mask.clicks.get(h.pick.click - 1)).is_some_and(|c| c.at == h.at)
            })
        };
        if state.held.as_ref().is_some_and(landed) {
            state.held = None;
        }
        let picked = (state.picked.as_ref())
            .filter(|p| p.of == of && p.node == n && p.click <= mask.clicks.len())
            .map(|p| p.click);
        let held = state.held.clone();
        let shown: Vec<(usize, Pos2, &MaskClick)> = (mask.clicks.iter().enumerate())
            .filter(|(_, c)| c.frame == frame)
            .map(|(i, c)| {
                let at = match &held {
                    Some(h) if h.pick.click == i + 1 => h.at,
                    _ => c.at,
                };
                (i + 1, screen(at), c)
            })
            .collect();
        let painter = ui.painter_at(resp.rect);
        for (k, at, c) in &shown {
            dot(&painter, *at, c, picked == Some(*k));
        }
        let hit = |p: Pos2| {
            (shown.iter())
                .map(|(k, at, _)| (*k, at.distance(p)))
                .filter(|(_, d)| *d <= REACH)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(k, _)| k)
        };
        let hover = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| resp.rect.contains(*p));
        if hover.and_then(hit).is_some() || held.as_ref().is_some_and(|h| h.sent.is_none()) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        } else if hover.is_some() && !locked {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        let press = ui.input(|i| i.pointer.press_origin());
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let down = ui.input(|i| i.pointer.primary_down());
        let pick_at = |k: usize| Picked {
            of: of.clone(),
            node: n,
            click: k,
        };
        let negative = self.effects_page.mask.tool == Tool::Subtract;
        if resp.drag_started_by(PointerButton::Primary)
            && let Some(p) = press
        {
            match hit(p) {
                Some(k) => {
                    let state = &mut self.effects_page.mask;
                    state.picked = Some(pick_at(k));
                    if !locked {
                        state.held = Some(Held {
                            pick: pick_at(k),
                            at: mask.clicks[k - 1].at,
                            moved: false,
                            sent: None,
                        });
                    }
                }
                None if !locked => self.mask_click(&of, n, place(p), negative),
                None => {}
            }
        }
        let state = &mut self.effects_page.mask;
        if let Some(h) = state.held.as_mut().filter(|h| h.sent.is_none()) {
            if down {
                if let Some(p) = pointer {
                    h.at = place(p);
                    h.moved = true;
                }
            } else {
                h.sent = Some(Instant::now());
                let (k, at, moved) = (h.pick.click, h.at, h.moved);
                if !moved {
                    state.held = None;
                } else {
                    let extra = json!({ "click": k, "place": at });
                    let params = Self::mask_target(&of, n, extra);
                    self.mask_ask(vec![("grade.mask.set", params)]);
                }
            }
            return true;
        }
        if resp.clicked_by(PointerButton::Primary)
            && let Some(p) = press
        {
            match hit(p) {
                Some(k) => state.picked = Some(pick_at(k)),
                None if !locked => {
                    state.picked = Some(pick_at(mask.clicks.len() + 1));
                    self.mask_click(&of, n, place(p), negative);
                }
                None => {}
            }
        }
        true
    }

    pub(super) fn delete_mask_click(&mut self) -> bool {
        if self.effects_page.palette != GradePalette::MagicMask {
            return false;
        }
        let Some(pick) = self.effects_page.mask.picked.take() else {
            return false;
        };
        let Some((of, _, stored)) = self.grade_shown() else {
            return false;
        };
        if pick.of != of || self.current_grade_node(&stored) != Some(pick.node) {
            return false;
        }
        let grade = self.held_grade(&of, pick.node).cloned().unwrap_or(stored);
        let Some(node) = grade.node(pick.node) else {
            return false;
        };
        let count = node.magic_mask.as_ref().map_or(0, |m| m.clicks.len());
        if pick.click > count {
            return false;
        }
        if !node.locked {
            let extra = json!({ "click": pick.click });
            self.mask_ask(vec![(
                "grade.mask.clear",
                Self::mask_target(&of, pick.node, extra),
            )]);
        }
        true
    }
}
