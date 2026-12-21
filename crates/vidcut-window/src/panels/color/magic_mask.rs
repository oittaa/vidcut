use crate::bridge::Model;
use std::time::{Duration, Instant};
use vidcut_project::model::SheetId;

use eframe::egui::{
    self, Color32, PointerButton, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, Vec2,
};
use egui_phosphor::regular as icon;
use vidcut_commands::{
    ColorCommand, ExportCommand, GradeMaskChange, GradeMaskClear, GradeMaskClick, GradeMaskPaint,
    GradeMaskTarget, GradePalette, JobId, JobKind, Page, Request, WindowCommand,
};
use vidcut_project::model::{
    Clip, ClipId, Grade, MagicMask, MaskClick, MaskFinesse, MaskQuality, MorphMode, MorphShape,
    Project, Timed, TrackWay,
};
use vidcut_project::time::TimeSpec;

use crate::bridge;
use crate::controls::number::{Number, slider};
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use crate::pages::color_page::grade_mask_target;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::lookup::grade_masks::{
    MOST_BLUR, MOST_ITERATIONS, MOST_POINTS, MOST_RADIUS, time_at,
};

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
const BRUSH_WIDTH: f64 = 0.0278;
const BAR: Vec2 = Vec2::new(160.0, 8.0);
const RULER: f32 = 16.0;
const RULER_BACK: Color32 = Color32::from_rgb(31, 32, 36);
const RULER_MARK: Color32 = Color32::from_rgb(114, 114, 114);
const LABEL_GAP: f32 = 3.0;
const PARTS_SHOWN: i64 = 3;
const PARTS_HIDDEN: i64 = 6;
const STRIP: f32 = 2.0;
const LANDING: Duration = Duration::from_secs(2);

type Asks = Vec<Request>;
type Spans = [([i64; 2], Color32)];
type ToScreen<'a> = dyn Fn([f64; 2]) -> Pos2 + 'a;
type ToFrame<'a> = dyn Fn(Pos2) -> [f64; 2] + 'a;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Add,
    Subtract,
    PaintAdd,
    PaintSubtract,
}

impl Tool {
    fn paints(self) -> bool {
        matches!(self, Self::PaintAdd | Self::PaintSubtract)
    }
}

fn brush_width(knob: f64) -> f64 {
    knob.clamp(0.0, 1.0).powi(3)
}

#[derive(Debug, Default)]
pub(crate) struct MaskPalette {
    tool: Tool,
    knob: Option<f64>,
    drawing: Option<Drawing>,
    picked: Option<Picked>,
    held: Option<Held>,
    finessing: Option<Finessing>,
    pub(crate) hide_settings: bool,
    pub(crate) overlay: bool,
    pub(crate) hide_strokes: bool,
}

#[derive(Debug, Clone)]
struct Finessing {
    of: GradeOf,
    node: u32,
    finesse: MaskFinesse,
    sent: Option<Instant>,
}

#[derive(Debug, Clone)]
struct Drawing {
    of: GradeOf,
    node: u32,
    points: Vec<[f64; 2]>,
}

impl MaskPalette {
    pub(crate) fn page_changed(&mut self) {
        self.tool = Tool::Add;
        self.drawing = None;
    }

    fn knob(&self) -> f64 {
        self.knob.unwrap_or_else(|| BRUSH_WIDTH.cbrt())
    }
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
    Track(TrackWay, Option<u32>, Option<i64>),
    Seek(i64),
    Stop,
    Idle,
}

struct Rows<'a> {
    p: &'a Project,
    clip: &'a Clip,
    hidden: bool,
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
) -> Option<(Option<u32>, i64)> {
    let r = mask.reference?;
    let step = if forward { 1 } else { -1 };
    let inside = |f: i64| (first..=last).contains(&f);
    Some(match mask.current {
        Some([lo, hi]) => {
            let (edge, next) = if forward { (hi, hi + 1) } else { (lo, lo - 1) };
            match inside(next) {
                true => (Some((next - r).unsigned_abs() as u32), next),
                false => (None, edge),
            }
        }
        None if frame == r && inside(r + step) => (Some(1), r + step),
        None => (Some(0), r),
    })
}

fn tracked_on(mask: &MagicMask, last: i64) -> bool {
    (mask.reference.zip(mask.current)).is_some_and(|(r, [a, b])| a <= r && b >= last)
}

fn track_end(mask: &MagicMask, (first, last): (i64, i64), way: TrackWay) -> i64 {
    match way {
        TrackWay::Forward => last,
        TrackWay::Backward => first,
        TrackWay::Both => match mask.current {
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

pub(crate) fn clip_frames(c: Timed<&Clip>) -> (i64, i64) {
    (c.content_at(c.start), c.content_at(c.end() - 1))
}

fn track_bar(
    ui: &mut Ui,
    (lo, hi): (i64, i64),
    now: i64,
    (spans, mark): (&Spans, Option<(i64, Color32)>),
) -> Response {
    let size = Vec2::new(ui.available_width().max(BAR.x), BAR.y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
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

fn label_step(frames: i64, parts: i64) -> i64 {
    ((frames - 1).max(1) + parts - 1) / parts
}

pub(crate) fn ruler(
    ui: &mut Ui,
    width: f32,
    (p, clip): (&Project, &Clip),
    (lo, hi): (i64, i64),
    (frame, parts, inset): (i64, i64, f32),
) -> (Rect, Option<i64>) {
    let size = Vec2::new(width, RULER);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, RULER_BACK);
    let count = hi - lo + 1;
    let span = count.max(1) as f32;
    let x = |f: f32| rect.left() + (f - lo as f32) / span * rect.width();
    let step = label_step(count, parts);
    let font = egui::TextStyle::Small.resolve(ui.style());
    for f in (lo..=hi).step_by(step as usize) {
        let at = x(f as f32);
        painter.vline(at, rect.y_range(), Stroke::new(1.0, RULER_MARK));
        let room = match f + step <= hi {
            true => x((f + step) as f32),
            false => rect.right(),
        };
        let text = crate::panels::export::thumbnail_timeline::source_timecode(p, clip, f);
        let galley = painter.layout_no_wrap(text, font.clone(), RULER_MARK);
        if at + LABEL_GAP + galley.size().x <= room {
            let top = rect.center().y - galley.size().y / 2.0;
            painter.galley(Pos2::new(at + LABEL_GAP, top), galley, RULER_MARK);
        }
    }
    if (lo..=hi).contains(&frame) {
        let at = x(frame as f32 + inset);
        let color = theme::colors().playhead;
        crate::panels::timeline::paint::playhead(&painter, at, rect, rect.bottom(), color);
    }
    let pointer = (resp.interact_pointer_pos()).filter(|_| resp.clicked() || resp.dragged());
    let to =
        pointer.map(|at| lo + ((at.x - rect.left()) / rect.width() * span - inset).round() as i64);
    (rect, to.map(|f| f.clamp(lo, hi)).filter(|f| *f != frame))
}

fn click_list(
    sheet_id: &SheetId,
    ui: &mut Ui,
    mask: &MagicMask,
    rows: &Rows,
    sends: &mut Vec<Asks>,
) -> Option<usize> {
    let (bright, dim) = (theme::colors().text, theme::colors().text_dim);
    if mask.clicks.is_empty() {
        ui.label(RichText::new("No Mask").color(bright));
        ui.label(RichText::new("Draw a Point in the Viewer to Create a Mask").color(dim));
        return None;
    }
    let mut pick = None;
    egui::Grid::new("magic-mask-clicks")
        .num_columns(3)
        .show(ui, |ui| {
            ui.label("");
            ui.label("");
            let parts = match rows.hidden {
                true => PARTS_HIDDEN,
                false => PARTS_SHOWN,
            };
            let width = ui.available_width().max(BAR.x);
            let (_, to) = ruler(
                ui,
                width,
                (rows.p, rows.clip),
                rows.frames,
                (rows.frame, parts, 0.5),
            );
            if let Some(t) = to.and_then(|f| time_of(rows.p, sheet_id, rows.of, f)) {
                sends.push(vec![Request::Window(WindowCommand::PlayerSeek {
                    at: TimeSpec::Frames(t),
                    viewer: None,
                    fast: false,
                })]);
            }
            ui.end_row();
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
                let clear = |target: GradeMaskTarget| {
                    Request::Color(ColorCommand::GradeMaskClear(GradeMaskClear {
                        target,
                        click: Some(k),
                        ..Default::default()
                    }))
                };
                let trash = egui::Button::new(icon::TRASH).frame(false);
                if ui
                    .add_enabled(!rows.locked, trash)
                    .on_hover_text("Delete Click")
                    .clicked()
                    && let Some(target) = grade_mask_target(rows.of, rows.n)
                {
                    let mut asks = vec![clear(target)];
                    if mask.clicks.len() > 1
                        && let Some(t) = time_of(rows.p, sheet_id, rows.of, c.frame)
                    {
                        asks.push(Request::Window(WindowCommand::PlayerSeek {
                            at: TimeSpec::Frames(t),
                            viewer: None,
                            fast: false,
                        }));
                    }
                    sends.push(asks);
                }
                let mark = Some((c.frame, color_of(c)));
                let bar = track_bar(ui, rows.frames, rows.frame, (&[], mark));
                for r in [&name, &bar] {
                    r.context_menu(|ui| {
                        let delete = egui::Button::new("Delete Stroke");
                        if ui.add_enabled(!rows.locked, delete).clicked()
                            && let Some(target) = grade_mask_target(rows.of, rows.n)
                        {
                            sends.push(vec![clear(target)]);
                            ui.close();
                        }
                    });
                }
                ui.end_row();
            }
        });
    pick
}

const MODES: [(MorphMode, &str); 4] = [
    (MorphMode::Shrink, "Shrink"),
    (MorphMode::Grow, "Grow"),
    (MorphMode::Opening, "Opening"),
    (MorphMode::Closing, "Closing"),
];

const SHAPES: [(MorphShape, &str); 3] = [
    (MorphShape::Square, "Square"),
    (MorphShape::Circle, "Circle"),
    (MorphShape::Diamond, "Diamond"),
];

fn named<T: PartialEq + Copy>(names: &[(T, &'static str)], v: T) -> &'static str {
    names.iter().find(|(x, _)| *x == v).map_or("", |(_, n)| n)
}

fn finesse_label(ui: &mut Ui, text: &str, on: bool) -> bool {
    let label = egui::Label::new(text).sense(Sense::click());
    ui.add_enabled(on, label).double_clicked()
}

fn choice<T: PartialEq + Copy>(
    ui: &mut Ui,
    (text, names, on): (&str, &[(T, &'static str)], bool),
    v: &mut T,
    usual: T,
) {
    if finesse_label(ui, text, on) {
        *v = usual;
    }
    ui.add_enabled_ui(on, |ui| {
        egui::ComboBox::from_id_salt(text)
            .selected_text(named(names, *v))
            .show_ui(ui, |ui| {
                for &(x, name) in names {
                    ui.selectable_value(v, x, name);
                }
            });
    });
}

fn count(ui: &mut Ui, (text, on): (&str, bool), v: &mut u32, (low, high, usual): (u32, u32, u32)) {
    if finesse_label(ui, text, on) {
        *v = usual;
    }
    ui.add_enabled(on, Number::new(v).range(low..=high).speed(0.05));
}

fn amount(ui: &mut Ui, (text, on): (&str, bool), v: &mut f64, (low, high, usual): (f64, f64, f64)) {
    if finesse_label(ui, text, on) {
        *v = usual;
    }
    let speed = (high - low) / 400.0;
    let d = Number::new(v)
        .range(low..=high)
        .speed(speed)
        .fixed_decimals(1)
        .update_while_editing(false);
    ui.add_enabled(on, d);
}

fn finesse_changes(from: &MaskFinesse, to: &MaskFinesse) -> GradeMaskChange {
    let mut out = GradeMaskChange::default();
    if from.mode != to.mode {
        out.mode = Some(to.mode);
    }
    if from.shape != to.shape {
        out.shape = Some(to.shape);
    }
    if from.radius != to.radius {
        out.radius = Some(to.radius);
    }
    if from.iterations != to.iterations {
        out.iterations = Some(to.iterations);
    }
    if from.blur_radius != to.blur_radius {
        out.blur_radius = Some(to.blur_radius);
    }
    if from.in_out_ratio != to.in_out_ratio {
        out.in_out_ratio = Some(to.in_out_ratio);
    }
    if from.black_clip != to.black_clip {
        out.black_clip = Some(to.black_clip);
    }
    if from.white_clip != to.white_clip {
        out.white_clip = Some(to.white_clip);
    }
    out
}

fn mask_settings(
    sheet_id: &SheetId,
    ui: &mut Ui,
    (mask, shown): (&MagicMask, MaskFinesse),
    rows: &Rows,
    sends: &mut Vec<Asks>,
) -> (Option<MaskFinesse>, bool) {
    let has = has_clicks(mask, rows.locked);
    let usual = MaskFinesse::default();
    let mut f = shown;
    let mut reset = false;
    egui::Grid::new("mask_settings")
        .num_columns(4)
        .show(ui, |ui| {
            ui.label("Quality");
            ui.horizontal(|ui| {
                for (q, text) in [
                    (MaskQuality::Faster, "Faster"),
                    (MaskQuality::Better, "Better"),
                ] {
                    let b = egui::Button::selectable(mask.quality == q, text);
                    if ui.add_enabled(has, b).clicked()
                        && mask.quality != q
                        && let Some(target) = grade_mask_target(rows.of, rows.n)
                    {
                        let mut asks = vec![Request::Color(ColorCommand::GradeMaskSet {
                            target,
                            reset: false,
                            change: Box::new(GradeMaskChange {
                                quality: Some(q),
                                ..Default::default()
                            }),
                            download: false,
                        })];
                        let to = mask
                            .reference
                            .and_then(|r| time_of(rows.p, sheet_id, rows.of, r));
                        if let Some(t) = to {
                            asks.push(Request::Window(WindowCommand::PlayerSeek {
                                at: TimeSpec::Frames(t),
                                viewer: None,
                                fast: false,
                            }));
                        }
                        sends.push(asks);
                    }
                }
                let back = egui::Button::new(icon::ARROW_COUNTER_CLOCKWISE).small();
                if ui.add_enabled(has, back).on_hover_text("Reset").clicked()
                    && let Some(target) = grade_mask_target(rows.of, rows.n)
                {
                    sends.push(vec![Request::Color(ColorCommand::GradeMaskSet {
                        target,
                        reset: true,
                        change: Box::default(),
                        download: false,
                    })]);
                    reset = true;
                }
            });
            ui.end_row();
            choice(ui, ("Mode", &MODES, has), &mut f.mode, usual.mode);
            choice(ui, ("Shape", &SHAPES, has), &mut f.shape, usual.shape);
            ui.end_row();
            let radius = (0, MOST_RADIUS, usual.radius);
            count(ui, ("Radius", has), &mut f.radius, radius);
            let iterations = (1, MOST_ITERATIONS, usual.iterations);
            count(ui, ("Iterations", has), &mut f.iterations, iterations);
            ui.end_row();
            let blur = (0.0, MOST_BLUR, usual.blur_radius);
            amount(ui, ("Blur Radius", has), &mut f.blur_radius, blur);
            let ratio = (-100.0, 100.0, usual.in_out_ratio);
            amount(ui, ("In/Out Ratio", has), &mut f.in_out_ratio, ratio);
            ui.end_row();
            ui.label("");
            ui.label("");
            let black = (0.0, 100.0, usual.black_clip);
            amount(ui, ("Black Clip", has), &mut f.black_clip, black);
            ui.end_row();
            ui.label("");
            ui.label("");
            let white = (0.0, 100.0, usual.white_clip);
            amount(ui, ("White Clip", has), &mut f.white_clip, white);
            ui.end_row();
        });
    ((f != shown && !reset).then_some(f), reset)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MaskMenu {
    ClearAll,
    ClearFrame,
    ClearRange,
    ClearPicked,
    Strokes,
}

pub(crate) fn mask_menu(
    ui: &mut Ui,
    (grade, n): (&Grade, u32),
    (marked, picked, strokes): (bool, bool, bool),
) -> Option<MaskMenu> {
    let locked = grade.node(n).is_some_and(|d| d.locked);
    let has = has_clicks(&mask_in(grade, n), locked);
    let mut out = None;
    ui.menu_button(icon::DOTS_THREE, |ui| {
        for (text, act, on) in [
            ("Clear All Strokes", MaskMenu::ClearAll, has),
            (
                "Clear All Strokes at Current Frame",
                MaskMenu::ClearFrame,
                has,
            ),
            (
                "Clear All Strokes from In to Out",
                MaskMenu::ClearRange,
                has && marked,
            ),
            (
                "Clear Selected Stroke from In to Out",
                MaskMenu::ClearPicked,
                has && marked && picked,
            ),
        ] {
            if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                out = Some(act);
                ui.close();
            }
        }
        ui.separator();
        if ui
            .add(egui::Button::new("Show Strokes").selected(strokes))
            .clicked()
        {
            out = Some(MaskMenu::Strokes);
            ui.close();
        }
    });
    out
}

fn tool_button(ui: &mut Ui, tool: &mut Tool, (t, glyph, sign, name): (Tool, &str, &str, &str)) {
    let text = format!("{glyph} {sign}");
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

pub(crate) fn time_of(p: &Project, sheet_id: &SheetId, of: &GradeOf, frame: i64) -> Option<i64> {
    time_at(p, sheet_id, of, frame).ok()
}

impl Workspace {
    fn mask_ask(&mut self, sheet_id: &SheetId, asks: Vec<Request>) {
        let gpu = bridge::ask().masks_on_gpu();
        let size = self.project().filter(|_| gpu).and_then(|p| {
            let request = asks.first()?;
            bridge::ask().mask_size(p, sheet_id, request, self.snap.timeline.position)
        });
        match size {
            Some(size) => self.ask_request(asks, Model::Mask(size)),
            None => {
                for request in asks {
                    self.send_request(request);
                }
            }
        }
    }

    fn mask_paint(&mut self, of: &GradeOf, n: u32, points: Vec<[f64; 2]>) {
        let Some(target) = grade_mask_target(of, n) else {
            return;
        };
        let state = &self.color.mask;
        let subtract = state.tool == Tool::PaintSubtract;
        let width = brush_width(state.knob());
        let mut cmd = GradeMaskPaint::new(points, width);
        cmd.target = target;
        cmd.subtract = subtract;
        self.send_request(Request::Color(ColorCommand::GradeMaskPaint(cmd)));
    }

    fn paint_controls(
        &mut self,
        (ui, resp): (&egui::Ui, &Response),
        (of, n, can): (&GradeOf, u32, bool),
        (screen, place): (&ToScreen<'_>, &ToFrame<'_>),
    ) {
        let painter = ui.painter_at(resp.rect);
        let width = brush_width(self.color.mask.knob());
        let across = screen([width, 0.0]).distance(screen([0.0, 0.0])).max(1.0);
        let hover = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| resp.rect.contains(*p));
        if let Some(h) = hover {
            painter.circle_stroke(h, across / 2.0, Stroke::new(1.0, DONE));
        }
        let press = ui.input(|i| i.pointer.press_origin());
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let down = ui.input(|i| i.pointer.primary_down());
        let state = &mut self.color.mask;
        if (state.drawing.as_ref()).is_some_and(|d| d.of != *of || d.node != n) {
            state.drawing = None;
        }
        if can
            && resp.drag_started_by(PointerButton::Primary)
            && let Some(p) = press
        {
            state.drawing = Some(Drawing {
                of: of.clone(),
                node: n,
                points: vec![place(p)],
            });
        }
        let mut done = None;
        if let Some(d) = state.drawing.as_mut() {
            if down {
                if let Some(p) = pointer
                    && d.points.len() < MOST_POINTS
                    && (d.points.last()).is_none_or(|v| screen(*v).distance(p) >= 1.0)
                {
                    d.points.push(place(p));
                }
                let line: Vec<Pos2> = d.points.iter().map(|v| screen(*v)).collect();
                let ink = Stroke::new(across, DONE.gamma_multiply(0.5));
                painter.add(egui::Shape::line(line, ink));
            } else {
                done = Some(std::mem::take(&mut d.points));
                state.drawing = None;
            }
        } else if can
            && resp.clicked_by(PointerButton::Primary)
            && let Some(p) = press
        {
            done = Some(vec![place(p)]);
        }
        if let Some(points) = done {
            self.mask_paint(of, n, points);
        }
    }

    fn mask_click(
        &mut self,
        sheet_id: &SheetId,
        of: &GradeOf,
        n: u32,
        at: [f64; 2],
        negative: bool,
    ) {
        let Some(target) = grade_mask_target(of, n) else {
            return;
        };
        let mut cmd = GradeMaskClick::new(at);
        cmd.target = target;
        cmd.negative = negative;
        self.mask_ask(
            sheet_id,
            vec![Request::Color(ColorCommand::GradeMaskClick(cmd))],
        );
    }

    fn mask_tracks_running(&self) -> Vec<JobId> {
        let jobs = self.snap.jobs.iter();
        let tracks = jobs.filter(|j| j.unfinished() && j.kind == JobKind::MaskTrack);
        tracks.map(|j| j.id).collect()
    }

    pub(crate) fn magic_mask_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut Ui,
        grade: &Grade,
        (of, n, frame): (&GradeOf, u32, i64),
    ) {
        let GradeOf::Clip(id, _) = *of else {
            ui.label("Clip Grades Only");
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = p.clip(sheet_id, id) else {
            return;
        };
        let frames = clip_frames(c);
        let mask = mask_in(grade, n);
        let locked = grade.node(n).is_some_and(|d| d.locked);
        let running = !self.mask_tracks_running().is_empty();
        let can = !locked && !running && trackable(&mask);
        let seek = |f: Option<i64>| time_of(&p, sheet_id, of, f?).map(Go::Seek);
        let track = |way: TrackWay| {
            if way == TrackWay::Forward && tracked_on(&mask, frames.1) {
                return can.then_some(Go::Idle);
            }
            let end = time_of(&p, sheet_id, of, track_end(&mask, frames, way));
            can.then_some(Go::Track(way, None, end))
        };
        let one = |forward: bool| {
            let (length, to) = one_frame(&mask, frames, frame, forward).filter(|_| can)?;
            let to = time_of(&p, sheet_id, of, to)?;
            let way = if forward {
                TrackWay::Forward
            } else {
                TrackWay::Backward
            };
            Some(match length {
                None => Go::Seek(to),
                Some(l) => Go::Track(way, Some(l), Some(to)),
            })
        };
        let mut go = None;
        let mut tool = self.color.mask.tool;
        let mut knob = self.color.mask.knob();
        let mut hide = self.color.mask.hide_settings;
        let mut overlay = self.color.mask.overlay;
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
                (
                    (icon::CARET_LINE_LEFT, "Track Reverse"),
                    track(TrackWay::Backward),
                ),
                ((icon::STOP, "Stop Tracking"), Some(Go::Stop)),
                (
                    (icon::ARROWS_LEFT_RIGHT, "Track Forward and Reverse"),
                    track(TrackWay::Both),
                ),
                (
                    (icon::CARET_LINE_RIGHT, "Track Forward"),
                    track(TrackWay::Forward),
                ),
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
            for (t, glyph, sign, name) in [
                (Tool::Add, icon::EYEDROPPER, "+", "Add Click"),
                (Tool::Subtract, icon::EYEDROPPER, "−", "Subtract Click"),
                (Tool::PaintAdd, icon::PAINT_BRUSH, "+", "Add Paint Stroke"),
                (
                    Tool::PaintSubtract,
                    icon::PAINT_BRUSH,
                    "−",
                    "Subtract Paint Stroke",
                ),
            ] {
                tool_button(ui, &mut tool, (t, glyph, sign, name));
            }
            ui.add_enabled_ui(tool.paints(), |ui| {
                let size = ui.menu_button(icon::CARET_DOWN, |ui| {
                    ui.add(slider(&mut knob, 0.0..=1.0).show_value(false));
                });
                size.response.on_hover_text("Brush Size");
            });
            ui.separator();
            let has = has_clicks(&mask, locked);
            let invert = egui::Button::selectable(mask.invert, "Invert Mask");
            if ui.add_enabled(has, invert).clicked()
                && let Some(target) = grade_mask_target(of, n)
            {
                sends.push(vec![Request::Color(ColorCommand::GradeMaskSet {
                    target,
                    reset: false,
                    change: Box::new(GradeMaskChange {
                        invert: Some(!mask.invert),
                        ..Default::default()
                    }),
                    download: false,
                })]);
            }
            if ui
                .add(egui::Button::selectable(overlay, "Mask Overlay"))
                .clicked()
            {
                overlay = !overlay;
            }
            if ui
                .add(egui::Button::selectable(!hide, "Mask Settings"))
                .clicked()
            {
                hide = !hide;
            }
        });
        self.color.mask.tool = tool;
        self.color.mask.knob = Some(knob);
        self.color.mask.hide_settings = hide;
        self.color.mask.overlay = overlay;
        let here = |h: &Finessing| h.of == *of && h.node == n;
        if !self.color.mask.finessing.as_ref().is_some_and(here) {
            self.color.mask.finessing = None;
        }
        let shown = (self.color.mask.finessing.as_ref()).map_or(mask.finesse, |h| h.finesse);
        let rows = Rows {
            p: &p,
            clip: &c,
            hidden: hide,
            of,
            n,
            frame,
            frames,
            locked,
            picked: self.color.picked_click(of, n, mask.clicks.len()),
        };
        let mut pick = None;
        let mut finessed = None;
        let mut reset = false;
        match hide {
            true => pick = click_list(sheet_id, ui, &mask, &rows, &mut sends),
            false => ui.columns(2, |cols| {
                pick = click_list(sheet_id, &mut cols[0], &mask, &rows, &mut sends);
                (finessed, reset) =
                    mask_settings(sheet_id, &mut cols[1], (&mask, shown), &rows, &mut sends);
            }),
        }
        if reset {
            self.color.mask.finessing = None;
        }
        if let Some(finesse) = finessed {
            self.color.mask.finessing = Some(Finessing {
                of: of.clone(),
                node: n,
                finesse,
                sent: None,
            });
        }
        let down = ui.input(|i| i.pointer.any_down());
        if let Some(h) = &mut self.color.mask.finessing {
            if h.sent.is_none() && !down {
                h.sent = Some(Instant::now());
                let change = finesse_changes(&mask.finesse, &h.finesse);
                if change != GradeMaskChange::default()
                    && let Some(target) = grade_mask_target(of, n)
                {
                    sends.push(vec![Request::Color(ColorCommand::GradeMaskSet {
                        target,
                        reset: false,
                        change: Box::new(change),
                        download: false,
                    })]);
                }
            }
            let landed = h
                .sent
                .is_some_and(|t| t.elapsed() > LANDING || mask.finesse == h.finesse);
            if landed {
                self.color.mask.finessing = None;
            }
        }
        if let Some(k) = pick {
            self.color.mask.picked = Some(Picked {
                of: of.clone(),
                node: n,
                click: k,
            });
        }
        for asks in sends {
            self.mask_ask(sheet_id, asks);
        }
        match go {
            Some(Go::Track(way, length, then)) => {
                let Some(target) = grade_mask_target(of, n) else {
                    return;
                };
                let mut asks = vec![Request::Color(ColorCommand::GradeMaskTrack {
                    target,
                    way,
                    length,
                    download: false,
                })];
                if let Some(t) = then {
                    asks.push(Request::Window(WindowCommand::PlayerSeek {
                        at: TimeSpec::Frames(t),
                        viewer: None,
                        fast: false,
                    }));
                }
                self.mask_ask(sheet_id, asks);
            }
            Some(Go::Seek(at)) => self.send_request(Request::Window(WindowCommand::PlayerSeek {
                at: TimeSpec::Frames(at),
                viewer: None,
                fast: false,
            })),
            Some(Go::Stop) => {
                for id in self.mask_tracks_running() {
                    self.send_request(Request::Export(ExportCommand::JobsCancel { job: id }));
                }
            }
            Some(Go::Idle) | None => {}
        }
    }

    pub(crate) fn mask_menu_act(
        &mut self,
        sheet_id: &SheetId,
        (of, grade): (&GradeOf, &Grade),
        n: u32,
        act: MaskMenu,
    ) {
        if matches!(act, MaskMenu::Strokes) {
            let hide = &mut self.color.mask.hide_strokes;
            *hide = !*hide;
            return;
        }
        let Some(target) = grade_mask_target(of, n) else {
            return;
        };
        let mask = mask_in(grade, n);
        let frame = self.grade_frame(sheet_id, of);
        let mut cmd = GradeMaskClear {
            target,
            ..Default::default()
        };
        match act {
            MaskMenu::Strokes => return,
            MaskMenu::ClearRange => {
                let Some((a, b)) = self
                    .project()
                    .and_then(|p| p.marks(sheet_id).mark_in.zip(p.marks(sheet_id).mark_out))
                else {
                    return;
                };
                let inside = |f: i64| {
                    self.project()
                        .and_then(|p| time_of(p, sheet_id, of, f))
                        .is_some_and(|t| a <= t && t < b)
                };
                if !mask.clicks.iter().any(|c| inside(c.frame)) {
                    return;
                }
                cmd.from = Some(TimeSpec::Frames(a));
                cmd.to = Some(TimeSpec::Frames(b));
            }
            MaskMenu::ClearPicked => {
                let Some(k) = self.color.picked_click(of, n, mask.clicks.len()) else {
                    return;
                };
                let Some(p) = self.project() else {
                    return;
                };
                let Some((a, b)) = p.marks(sheet_id).mark_in.zip(p.marks(sheet_id).mark_out) else {
                    return;
                };
                let t = time_of(p, sheet_id, of, mask.clicks[k - 1].frame);
                let mut asks = Vec::new();
                if t.is_some_and(|t| a <= t && t < b) {
                    cmd.click = Some(k);
                    asks.push(Request::Color(ColorCommand::GradeMaskClear(cmd)));
                }
                if mask.clicks.len() > 1
                    && let Some(t) = t
                {
                    asks.push(Request::Window(WindowCommand::PlayerSeek {
                        at: TimeSpec::Frames(t),
                        viewer: None,
                        fast: false,
                    }));
                }
                if !asks.is_empty() {
                    self.mask_ask(sheet_id, asks);
                }
                return;
            }
            MaskMenu::ClearAll => {}
            MaskMenu::ClearFrame
                if mask.clicks.iter().any(|c| c.frame == frame)
                    || mask.strokes.iter().any(|s| s.frame == frame) =>
            {
                let Some(t) = self.project().and_then(|p| time_of(p, sheet_id, of, frame)) else {
                    return;
                };
                cmd.at = Some(TimeSpec::Frames(t));
            }
            MaskMenu::ClearFrame => return,
        }
        self.mask_ask(
            sheet_id,
            vec![Request::Color(ColorCommand::GradeMaskClear(cmd))],
        );
    }

    pub(crate) fn mask_overlay(&self, sheet_id: &SheetId) -> Option<(ClipId, u32)> {
        let open = self.desk.page == Page::Color && self.color.palette == GradePalette::MagicMask;
        if !open || !self.color.mask.overlay {
            return None;
        }
        let (of, _, stored) = self.grade_shown(sheet_id)?;
        let n = self.color.current_grade_node(&stored)?;
        let GradeOf::Clip(id, layer) = &of else {
            return None;
        };
        let picture = self.project()?.clip(sheet_id, *id)?.picture.clone()?;
        let whole = picture.grade.as_ref()?;
        Some((*id, whole.stacked_node(*layer, n)))
    }

    pub(crate) fn mask_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &Response,
        picture: Rect,
    ) -> bool {
        if self.desk.page != Page::Color || self.color.palette != GradePalette::MagicMask {
            self.color.mask.held = None;
            return false;
        }
        if self.color.mask.hide_strokes {
            self.color.mask.held = None;
            return true;
        }
        let Some((of, _, stored)) = self.grade_shown(sheet_id) else {
            return true;
        };
        let Some(n) = self.color.current_grade_node(&stored) else {
            return true;
        };
        let grade = self.color.held_grade(&of, n).cloned().unwrap_or(stored);
        let Some(node) = grade.node(n) else {
            return true;
        };
        if !matches!(of, GradeOf::Clip(..)) || node.tool.is_mixer() {
            return true;
        }
        let Some(framing) = self.window_framing(sheet_id, &of, picture) else {
            return true;
        };
        let mask = node.magic_mask.clone().unwrap_or_default();
        let locked = node.locked;
        let frame = self.grade_frame(sheet_id, &of);
        let [fw, fh] = framing.frame;
        let screen = |[x, y]: [f64; 2]| framing.screen([x * fw, y * fh]);
        let place = |p: Pos2| {
            let [x, y] = framing.window(p);
            [(x / fw).clamp(0.0, 1.0), (y / fh).clamp(0.0, 1.0)]
        };
        let state = &mut self.color.mask;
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
        if self.color.mask.tool.paints() {
            self.color.mask.held = None;
            let can = has_clicks(&mask, locked);
            self.paint_controls((ui, resp), (&of, n, can), (&screen, &place));
            return true;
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
        let negative = self.color.mask.tool == Tool::Subtract;
        if resp.drag_started_by(PointerButton::Primary)
            && let Some(p) = press
        {
            match hit(p) {
                Some(k) => {
                    let state = &mut self.color.mask;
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
                None if !locked => self.mask_click(sheet_id, &of, n, place(p), negative),
                None => {}
            }
        }
        let state = &mut self.color.mask;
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
                } else if let Some(target) = grade_mask_target(&of, n) {
                    self.mask_ask(
                        sheet_id,
                        vec![Request::Color(ColorCommand::GradeMaskSet {
                            target,
                            reset: false,
                            change: Box::new(GradeMaskChange {
                                click: Some(k),
                                place: Some(at),
                                ..Default::default()
                            }),
                            download: false,
                        })],
                    );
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
                    self.mask_click(sheet_id, &of, n, place(p), negative);
                }
                None => {}
            }
        }
        true
    }

    pub(crate) fn delete_mask_click(&mut self, sheet_id: &SheetId) -> bool {
        if self.color.palette != GradePalette::MagicMask {
            return false;
        }
        let Some(pick) = self.color.mask.picked.take() else {
            return false;
        };
        let Some((of, _, stored)) = self.grade_shown(sheet_id) else {
            return false;
        };
        if pick.of != of || self.color.current_grade_node(&stored) != Some(pick.node) {
            return false;
        }
        let grade = self
            .color
            .held_grade(&of, pick.node)
            .cloned()
            .unwrap_or(stored);
        let Some(node) = grade.node(pick.node) else {
            return false;
        };
        let count = node.magic_mask.as_ref().map_or(0, |m| m.clicks.len());
        if pick.click > count {
            return false;
        }
        if !node.locked
            && let Some(target) = grade_mask_target(&of, pick.node)
        {
            self.mask_ask(
                sheet_id,
                vec![Request::Color(ColorCommand::GradeMaskClear(
                    GradeMaskClear {
                        target,
                        click: Some(pick.click),
                        ..Default::default()
                    },
                ))],
            );
        }
        true
    }
}

impl crate::pages::effects_page::EffectsPage {
    fn picked_click(&self, of: &GradeOf, n: u32, count: usize) -> Option<usize> {
        (self.mask.picked.as_ref())
            .filter(|p| p.of == *of && p.node == n && p.click <= count)
            .map(|p| p.click)
    }

    pub(crate) fn mask_choice(&self, of: &GradeOf, grade: &Grade, n: u32) -> Option<usize> {
        self.picked_click(of, n, mask_in(grade, n).clicks.len())
    }
}
