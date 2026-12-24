use eframe::egui::{self, Color32, CursorIcon, PointerButton, Pos2, Rect, Response, Stroke, Ui};
use vidcut_project::model::{QualifierPickOp, QualifierStroke};

const ADDS: Color32 = Color32::from_rgb(70, 150, 255);
const TAKES: Color32 = Color32::from_rgb(240, 75, 75);
const OFF: f32 = 0.35;
const LINE: f32 = 2.0;
const DOT: f32 = 3.0;
const LEAST_MOVE: f32 = 2.0;

fn on_screen(picture: Rect, [x, y]: [f64; 2]) -> Pos2 {
    picture.min + egui::vec2(x as f32, y as f32) * picture.size()
}

fn on_picture(picture: Rect, p: Pos2) -> [f64; 2] {
    let at = (p - picture.min) / picture.size();
    [at.x, at.y].map(|v| f64::from(v.clamp(0.0, 1.0)))
}

pub(crate) fn paint_strokes(ui: &Ui, picture: Rect, strokes: &[QualifierStroke]) {
    let painter = ui.painter_at(picture);
    for s in strokes {
        let color = if s.add { ADDS } else { TAKES };
        let color = match s.enabled {
            true => color,
            false => color.gamma_multiply(OFF),
        };
        let points: Vec<Pos2> = s.points.iter().map(|p| on_screen(picture, *p)).collect();
        match points[..] {
            [] => {}
            [one] => {
                painter.circle_filled(one, DOT, color);
            }
            _ => {
                painter.add(egui::Shape::line(points, Stroke::new(LINE, color)));
            }
        }
    }
}

pub(crate) fn stroke_drawn(
    ui: &Ui,
    resp: &Response,
    picture: Rect,
    drag: &mut Option<Vec<[f64; 2]>>,
    op: QualifierPickOp,
) -> Option<(Vec<[f64; 2]>, QualifierPickOp)> {
    let (hover, shift, alt) = ui.input(|i| {
        let m = i.modifiers;
        (i.pointer.hover_pos(), m.shift, m.alt)
    });
    if hover.is_some_and(|p| picture.contains(p)) {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }
    let op = match (alt, shift) {
        (true, _) => QualifierPickOp::Subtract,
        (_, true) => QualifierPickOp::Add,
        _ => op,
    };
    let pointer = resp.interact_pointer_pos();
    let inside = pointer.filter(|p| picture.contains(*p));
    if resp.drag_started_by(PointerButton::Primary)
        && let Some(p) = inside
    {
        *drag = Some(vec![on_picture(picture, p)]);
    }
    if resp.dragged_by(PointerButton::Primary)
        && let (Some(points), Some(p)) = (drag.as_mut(), pointer)
    {
        let next = on_picture(picture, p);
        let to = on_screen(picture, next);
        let far = |last: &[f64; 2]| on_screen(picture, *last).distance(to) >= LEAST_MOVE;
        if points.last().is_none_or(far) {
            points.push(next);
        }
        let color = match op {
            QualifierPickOp::Subtract | QualifierPickOp::SubtractSoft => TAKES,
            _ => ADDS,
        };
        let line: Vec<Pos2> = points.iter().map(|p| on_screen(picture, *p)).collect();
        if line.len() >= 2 {
            let shape = egui::Shape::line(line, Stroke::new(LINE, color));
            ui.painter_at(picture).add(shape);
        }
    }
    if resp.drag_stopped_by(PointerButton::Primary)
        && let Some(points) = drag.take()
    {
        return Some((points, op));
    }
    if resp.clicked_by(PointerButton::Primary)
        && let Some(p) = inside
    {
        *drag = None;
        return Some((vec![on_picture(picture, p)], op));
    }
    None
}

pub(crate) fn stroke_list(
    ui: &mut Ui,
    strokes: &[QualifierStroke],
) -> Option<Vec<QualifierStroke>> {
    let mut next = strokes.to_vec();
    let mut changed = false;
    let mut remove = None;
    for (i, s) in next.iter_mut().enumerate() {
        let sign = if s.add { "+" } else { "-" };
        let [r, g, b] = s.average.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        let swatch = Color32::from_rgb(r, g, b);
        let fill = match s.enabled {
            true => swatch,
            false => swatch.gamma_multiply(OFF),
        };
        let button = egui::Button::new(format!("{sign} {}", i + 1)).fill(fill);
        if ui.add(button).clicked() {
            s.enabled = !s.enabled;
            changed = true;
        }
        if ui
            .small_button("×")
            .on_hover_text("Remove Stroke")
            .clicked()
        {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        next.remove(i);
        changed = true;
    }
    if ui.small_button("Clear").clicked() {
        next.clear();
        changed = true;
    }
    changed.then_some(next)
}
