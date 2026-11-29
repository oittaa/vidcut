use egui::{
    Color32, CursorIcon, DragValue, PointerButton, Pos2, Rect, Response, Sense, Shape, Stroke, Ui,
    Vec2, pos2,
};
use egui_phosphor::regular as icon;
use vidcut_core::curves;
use vidcut_core::model::{CustomCurves, FULL_INTENSITY, NEUTRAL_CURVE};
use vidcut_core::request::CurveEdit;

const EDITOR: f32 = 240.0;

const GRAB: f32 = 7.0;

const KNOT: f32 = 3.5;

const DRAWN: usize = 160;

const STEP: f64 = 0.5;

const DOT: f32 = 4.0;

const LUMA: usize = 3;

const CHANNELS: [(CurveEdit, &str, usize); 4] = [
    (CurveEdit::Luma, "Y", LUMA),
    (CurveEdit::Red, "R", 0),
    (CurveEdit::Green, "G", 1),
    (CurveEdit::Blue, "B", 2),
];

const COPIES: [(&str, Option<usize>); 5] = [
    ("Copy to Lum", Some(LUMA)),
    ("Copy to Red", Some(0)),
    ("Copy to Green", Some(1)),
    ("Copy to Blue", Some(2)),
    ("Copy to All", None),
];

fn color(i: usize, bright: bool) -> Color32 {
    let full = match i {
        0 => Color32::from_rgb(230, 70, 70),
        1 => Color32::from_rgb(70, 200, 90),
        2 => Color32::from_rgb(80, 130, 240),
        _ => Color32::from_gray(225),
    };
    match bright {
        true => full,
        false => full.gamma_multiply(0.45),
    }
}

fn shown(edit: CurveEdit) -> usize {
    CHANNELS
        .iter()
        .find(|(e, ..)| *e == edit)
        .map_or(LUMA, |(.., i)| *i)
}

fn channel(i: usize) -> CurveEdit {
    CHANNELS
        .iter()
        .find(|(.., c)| *c == i)
        .map_or(CurveEdit::Luma, |(e, ..)| *e)
}

#[derive(Debug, Default)]
pub(super) struct CurvesOut {
    pub(super) curves: Option<CustomCurves>,
    pub(super) intensity: Option<[f64; 4]>,
    pub(super) edit: Option<CurveEdit>,
}

pub(super) fn custom(
    ui: &mut Ui,
    (curves, intensity): (&CustomCurves, [f64; 4]),
    edit: CurveEdit,
) -> CurvesOut {
    let linked = edit == CurveEdit::All;
    let at = shown(edit);
    let mut out = CurvesOut::default();
    let mut now = curves.clone();
    let mut values = intensity;
    ui.horizontal_top(|ui| {
        if let Some(c) = editor(ui, curves, edit) {
            now = c;
            out.curves = Some(now.clone());
        }
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let tip = if linked { "Unlink" } else { "Link" };
                let link = ui.selectable_label(linked, icon::LINK).on_hover_text(tip);
                if link.clicked() {
                    out.edit = Some(match linked {
                        true => CurveEdit::Luma,
                        false => CurveEdit::All,
                    });
                }
                for (e, text, i) in CHANNELS {
                    let lit = linked || at == i;
                    if ui.selectable_label(lit, text).clicked() && !(lit && !linked) {
                        out.edit = Some(e);
                    }
                }
                if ui.button("Reset").clicked() {
                    now = std::array::from_fn(|_| NEUTRAL_CURVE.to_vec());
                    values = [FULL_INTENSITY; 4];
                    out.curves = Some(now.clone());
                    out.intensity = Some(values);
                }
                ui.menu_button(icon::DOTS_THREE, |ui| {
                    for (text, to) in COPIES {
                        let on = to != Some(at);
                        if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                            for i in (0..4).filter(|i| *i != at && to.is_none_or(|t| t == *i)) {
                                now[i] = now[at].clone();
                                values[i] = values[at];
                            }
                            out.curves = Some(now.clone());
                            out.intensity = Some(values);
                            ui.close();
                        }
                    }
                });
            });
            ui.add_space(6.0);
            for (_, _, i) in CHANNELS {
                let (changed, back) = intensity_row(ui, i, &mut values[i]);
                if back {
                    values[i] = FULL_INTENSITY;
                    for k in (0..4).filter(|k| linked || *k == i) {
                        now[k] = NEUTRAL_CURVE.to_vec();
                    }
                    out.curves = Some(now.clone());
                }
                if changed || back {
                    if linked {
                        values = [values[i]; 4];
                    } else if i != at {
                        out.edit = Some(channel(i));
                    }
                    out.intensity = Some(values);
                }
            }
        });
    });
    out
}

fn intensity_row(ui: &mut Ui, i: usize, v: &mut f64) -> (bool, bool) {
    let mut changed = false;
    let mut back = false;
    ui.horizontal(|ui| {
        let n = dot(ui, i);
        let dx = n.drag_delta().x;
        if n.double_clicked() {
            *v = FULL_INTENSITY;
            changed = true;
        } else if n.dragged() && dx != 0.0 {
            *v = (*v + f64::from(dx) * STEP).clamp(0.0, FULL_INTENSITY);
            changed = true;
        }
        let r = ui.add(
            DragValue::new(v)
                .speed(STEP)
                .range(0.0..=FULL_INTENSITY)
                .fixed_decimals(1)
                .update_while_editing(false),
        );
        changed |= r.changed();
        back = ui
            .small_button(icon::ARROW_COUNTER_CLOCKWISE)
            .on_hover_text("Reset")
            .clicked();
    });
    (changed, back)
}

fn dot(ui: &mut Ui, i: usize) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(4.0 * DOT), Sense::click_and_drag());
    ui.painter()
        .circle_filled(rect.center(), DOT, color(i, true));
    resp.on_hover_cursor(CursorIcon::ResizeHorizontal)
}

struct Frame {
    rect: Rect,
}

impl Frame {
    fn screen(&self, p: [f64; 2]) -> Pos2 {
        pos2(
            self.rect.left() + p[0] as f32 * self.rect.width(),
            self.rect.bottom() - p[1] as f32 * self.rect.height(),
        )
    }

    fn point(&self, q: Pos2) -> [f64; 2] {
        let x = (q.x - self.rect.left()) / self.rect.width();
        let y = (self.rect.bottom() - q.y) / self.rect.height();
        [f64::from(x.clamp(0.0, 1.0)), f64::from(y.clamp(0.0, 1.0))]
    }

    fn on_curve(&self, points: &[[f64; 2]], q: Pos2) -> bool {
        let p = self.point(q);
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return false;
        };
        p[0] > first[0]
            && p[0] < last[0]
            && (self.screen([p[0], curves::at(points, p[0])]).y - q.y).abs() <= GRAB
    }
}

fn line(f: &Frame, points: &[[f64; 2]]) -> Vec<Pos2> {
    let chain = curves::chain(points);
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    (0..=DRAWN)
        .map(|k| {
            let x = first[0] + (last[0] - first[0]) * k as f64 / DRAWN as f64;
            f.screen([x, curves::on_chain(&chain, x)])
        })
        .collect()
}

fn editor(ui: &mut Ui, all: &CustomCurves, edit: CurveEdit) -> Option<CustomCurves> {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(EDITOR), Sense::click_and_drag());
    let f = Frame { rect };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, Color32::from_gray(28));
    let grid = Stroke::new(1.0, Color32::from_gray(44));
    for k in 1..4 {
        let t = k as f32 / 4.0;
        painter.vline(rect.left() + t * rect.width(), rect.y_range(), grid);
        painter.hline(rect.x_range(), rect.bottom() - t * rect.height(), grid);
    }
    painter.line_segment(
        [rect.left_bottom(), rect.right_top()],
        Stroke::new(1.0, Color32::from_gray(60)),
    );
    let at = shown(edit);
    for i in (0..4).filter(|i| *i != at).chain([at]) {
        let width = if i == at { 1.5 } else { 1.0 };
        painter.add(Shape::line(
            line(&f, &all[i]),
            Stroke::new(width, color(i, i == at)),
        ));
    }
    let id = resp.id.with("knot");
    let picked = ui.data(|d| d.get_temp::<usize>(id.with("picked")));
    for (k, p) in all[at].iter().enumerate() {
        match picked == Some(k) {
            true => painter.circle_stroke(f.screen(*p), KNOT, Stroke::new(1.5, color(at, true))),
            false => painter.circle_filled(f.screen(*p), KNOT, color(at, true)),
        };
    }
    let mut points = all[at].clone();
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
    let near =
        |points: &[[f64; 2]], q: Pos2| points.iter().position(|p| f.screen(*p).distance(q) <= GRAB);
    let (alt, shift) = ui.input(|i| (i.modifiers.alt, i.modifiers.shift));
    let mut changed = false;
    let mut pick = None;
    let origin = ui.input(|i| i.pointer.press_origin());
    if resp.drag_started_by(PointerButton::Primary)
        && let Some(q) = origin.or(pointer)
    {
        let k = near(&points, q).or_else(|| match f.on_curve(&points, q) {
            true => curves::added(&mut points, f.point(q)),
            false => None,
        });
        changed |= points.len() != all[at].len();
        ui.data_mut(|d| d.insert_temp(id, k));
        pick = k;
    }
    let held = ui.data(|d| d.get_temp::<Option<usize>>(id)).flatten();
    if resp.dragged_by(PointerButton::Primary)
        && let (Some(k), Some(q)) = (held, pointer)
        && k < points.len()
    {
        let mut p = f.point(q);
        if alt {
            p[1] = p[0];
        }
        curves::moved(&mut points, k, p);
        changed = true;
    }
    if resp.drag_stopped_by(PointerButton::Primary) {
        ui.data_mut(|d| d.remove::<Option<usize>>(id));
    }
    if resp.clicked()
        && let Some(q) = pointer
    {
        pick = near(&points, q);
        if pick.is_none() && f.on_curve(&points, q) {
            let mut p = f.point(q);
            if shift {
                p[1] = curves::at(&points, p[0]);
            }
            pick = curves::added(&mut points, p);
            changed |= pick.is_some();
        }
    }
    if resp.secondary_clicked()
        && let Some(k) = pointer.and_then(|q| near(&points, q))
        && k > 0
        && k + 1 < points.len()
    {
        points.remove(k);
        changed = true;
    }
    if let Some(k) = pick {
        ui.data_mut(|d| d.insert_temp(id.with("picked"), k));
    }
    if !changed || points == all[at] {
        return None;
    }
    let mut out = all.clone();
    match edit {
        CurveEdit::All => out = std::array::from_fn(|_| points.clone()),
        _ => out[at] = points,
    }
    Some(out)
}
