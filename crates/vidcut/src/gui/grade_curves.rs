use egui::{
    Color32, CursorIcon, DragValue, Label, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2,
    pos2,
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

const LUMA: usize = 3;

const CHANNELS: [(CurveEdit, &str, usize); 4] = [
    (CurveEdit::Luma, "Y", LUMA),
    (CurveEdit::Red, "R", 0),
    (CurveEdit::Green, "G", 1),
    (CurveEdit::Blue, "B", 2),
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

fn edited(edit: CurveEdit) -> usize {
    CHANNELS
        .iter()
        .find(|(e, ..)| *e == edit)
        .map_or(LUMA, |(.., i)| *i)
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
    let mut out = CurvesOut::default();
    ui.horizontal_top(|ui| {
        out.curves = editor(ui, curves, edit);
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                for (e, text, _) in CHANNELS {
                    let on = edit == e;
                    if ui.selectable_label(on, text).clicked() && !on {
                        out.edit = Some(e);
                    }
                }
                let gang = edit == CurveEdit::All;
                let link = ui.selectable_label(gang, icon::LINK).on_hover_text("Gang");
                if link.clicked() && !gang {
                    out.edit = Some(CurveEdit::All);
                }
            });
            ui.add_space(6.0);
            let mut values = intensity;
            let mut reset = None;
            for (_, text, i) in CHANNELS {
                let (changed, back) = intensity_row(ui, text, &mut values[i]);
                if changed {
                    out.intensity = Some(values);
                }
                if back {
                    reset = Some(i);
                }
            }
            if let Some(i) = reset {
                let mut c = out.curves.take().unwrap_or_else(|| curves.clone());
                c[i] = NEUTRAL_CURVE.to_vec();
                out.curves = Some(c);
            }
        });
    });
    out
}

fn intensity_row(ui: &mut Ui, text: &str, v: &mut f64) -> (bool, bool) {
    let mut changed = false;
    let mut back = false;
    ui.horizontal(|ui| {
        let n = name(ui, text);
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
            .on_hover_text("Reset Curve")
            .clicked();
    });
    (changed, back)
}

fn name(ui: &mut Ui, text: &str) -> Response {
    ui.add(Label::new(text).sense(Sense::click_and_drag()))
        .on_hover_cursor(CursorIcon::ResizeHorizontal)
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
    let at = edited(edit);
    let order: Vec<usize> = match edit {
        CurveEdit::All => vec![LUMA],
        _ => (0..4).filter(|i| *i != at).chain([at]).collect(),
    };
    for i in order {
        let line: Vec<Pos2> = (0..=DRAWN)
            .map(|k| {
                let x = k as f64 / DRAWN as f64;
                f.screen([x, curves::at(&all[i], x)])
            })
            .collect();
        let width = if i == at { 1.5 } else { 1.0 };
        painter.add(Shape::line(line, Stroke::new(width, color(i, i == at))));
    }
    for p in &all[at] {
        painter.circle_filled(f.screen(*p), KNOT, color(at, true));
    }
    let id = resp.id.with("knot");
    let mut points = all[at].clone();
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
    let near =
        |points: &[[f64; 2]], q: Pos2| points.iter().position(|p| f.screen(*p).distance(q) <= GRAB);
    let (alt, shift) = ui.input(|i| (i.modifiers.alt, i.modifiers.shift));
    let mut changed = false;
    let origin = ui.input(|i| i.pointer.press_origin());
    if resp.drag_started()
        && let Some(q) = origin.or(pointer)
    {
        let k = near(&points, q).or_else(|| curves::added(&mut points, f.point(q)));
        changed |= points.len() != all[at].len();
        ui.data_mut(|d| d.insert_temp(id, k));
    }
    let held = ui.data(|d| d.get_temp::<Option<usize>>(id)).flatten();
    if resp.dragged()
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
    if resp.drag_stopped() {
        ui.data_mut(|d| d.remove::<Option<usize>>(id));
    }
    if resp.clicked()
        && let Some(q) = pointer
        && near(&points, q).is_none()
    {
        let mut p = f.point(q);
        if shift {
            p[1] = curves::at(&points, p[0]);
        }
        changed |= curves::added(&mut points, p).is_some();
    }
    if resp.secondary_clicked()
        && let Some(k) = pointer.and_then(|q| near(&points, q))
        && k > 0
        && k + 1 < points.len()
    {
        points.remove(k);
        changed = true;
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
