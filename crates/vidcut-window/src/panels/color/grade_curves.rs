use crate::controls::number::{Number, slider};
use egui::{
    Color32, CursorIcon, PointerButton, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, pos2,
};
use egui_phosphor::regular as icon;
use vidcut_commands::{CurveEdit, CurveHistogram, CurveMode, SoftClipEdit};
use vidcut_project::curves;
use vidcut_project::model::{
    CustomCurveHandles, CustomCurves, FULL_INTENSITY, HslCurve, MOST_CURVE_POINTS, NEUTRAL_CURVE,
    SoftClip,
};
use vidcut_project::scopes::{CURVE_HIST_BINS, CurveHistogramBins};

const EDITOR: f32 = 240.0;

const GRAB: f32 = 7.0;

const KNOT: f32 = 3.5;

const HANDLE_DOT: f32 = 2.8;

const HIST_SHARE: f32 = 0.85;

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

const SOFT_CLIP_CHANNELS: [(SoftClipEdit, &str, usize); 3] = [
    (SoftClipEdit::Red, "R", 0),
    (SoftClipEdit::Green, "G", 1),
    (SoftClipEdit::Blue, "B", 2),
];

fn soft_clip_shown(edit: SoftClipEdit) -> usize {
    SOFT_CLIP_CHANNELS
        .iter()
        .find(|(e, ..)| *e == edit)
        .map_or(0, |(.., i)| *i)
}

#[derive(Debug, Default)]
pub(crate) struct CurvesOut {
    pub(crate) curves: Option<(CustomCurves, CustomCurveHandles)>,
    pub(crate) join: bool,
    pub(crate) intensity: Option<[f64; 4]>,
    pub(crate) soft_clip: Option<SoftClip>,
    pub(crate) edit: Option<CurveEdit>,
    pub(crate) soft_clip_edit: Option<SoftClipEdit>,
    pub(crate) splines: Option<bool>,
    pub(crate) histogram: Option<CurveHistogram>,
}

pub(crate) struct CustomState<'a> {
    pub(crate) curves: &'a CustomCurves,
    pub(crate) handles: &'a CustomCurveHandles,
    pub(crate) intensity: [f64; 4],
    pub(crate) soft_clip: SoftClip,
    pub(crate) edit: CurveEdit,
    pub(crate) soft_clip_edit: SoftClipEdit,
    pub(crate) splines: bool,
    pub(crate) histogram: CurveHistogram,
    pub(crate) bins: Option<&'a CurveHistogramBins>,
}

fn histogram_menu(ui: &mut Ui, current: CurveHistogram) -> Option<CurveHistogram> {
    let mut out = None;
    ui.menu_button("Histograms", |ui| {
        for (h, text) in [
            (CurveHistogram::Off, "Off"),
            (CurveHistogram::Input, "Input"),
            (CurveHistogram::Output, "Output"),
        ] {
            if ui.selectable_label(current == h, text).clicked() {
                if current != h {
                    out = Some(h);
                }
                ui.close();
            }
        }
    });
    out
}

pub(crate) fn custom(ui: &mut Ui, state: CustomState<'_>) -> CurvesOut {
    let edit = state.edit;
    let linked = edit == CurveEdit::All;
    let at = shown(edit);
    let mut out = CurvesOut::default();
    let mut now = state.curves.clone();
    let mut handles = state.handles.clone();
    let mut values = state.intensity;
    let mut soft_clip = state.soft_clip;
    ui.horizontal_top(|ui| {
        if let Some((c, h, join)) = editor(
            ui,
            (state.curves, state.handles),
            edit,
            state.splines,
            (state.histogram, state.bins),
        ) {
            now = c;
            handles = h;
            out.curves = Some((now.clone(), handles.clone()));
            out.join = join;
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
                    handles = std::array::from_fn(|_| Vec::new());
                    values = [FULL_INTENSITY; 4];
                    out.curves = Some((now.clone(), handles.clone()));
                    out.intensity = Some(values);
                }
                ui.menu_button(icon::DOTS_THREE, |ui| {
                    for (text, to) in COPIES {
                        let on = to != Some(at);
                        if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                            for i in (0..4).filter(|i| *i != at && to.is_none_or(|t| t == *i)) {
                                now[i] = now[at].clone();
                                handles[i] = handles[at].clone();
                                values[i] = values[at];
                            }
                            out.curves = Some((now.clone(), handles.clone()));
                            out.intensity = Some(values);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui
                        .selectable_label(state.splines, "Editable Splines")
                        .clicked()
                    {
                        out.splines = Some(!state.splines);
                        ui.close();
                    }
                    if ui.button("Add Default Anchors").clicked() {
                        if curves::add_default_anchors(&mut now[at], &mut handles[at]) {
                            if linked {
                                let pts = now[at].clone();
                                let hs = handles[at].clone();
                                now = std::array::from_fn(|_| pts.clone());
                                handles = std::array::from_fn(|_| hs.clone());
                            }
                            out.curves = Some((now.clone(), handles.clone()));
                        }
                        ui.close();
                    }
                    if let Some(h) = histogram_menu(ui, state.histogram) {
                        out.histogram = Some(h);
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
                        handles[k].clear();
                    }
                    out.curves = Some((now.clone(), handles.clone()));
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
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(4.0);
        soft_clip_section(ui, &mut soft_clip, state.soft_clip_edit, &mut out);
    });
    out
}

fn soft_clip_section(
    ui: &mut Ui,
    soft_clip: &mut SoftClip,
    edit: SoftClipEdit,
    out: &mut CurvesOut,
) {
    let linked = edit == SoftClipEdit::All;
    let ch = soft_clip_shown(edit);
    let mut changed = false;
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.strong("Soft Clip");
            let tip = if linked { "Unlink" } else { "Link" };
            let link = ui.selectable_label(linked, icon::LINK).on_hover_text(tip);
            if link.clicked() {
                out.soft_clip_edit = Some(match linked {
                    true => SoftClipEdit::Red,
                    false => SoftClipEdit::All,
                });
            }
            for (e, text, i) in SOFT_CLIP_CHANNELS {
                let lit = linked || ch == i;
                if ui.selectable_label(lit, text).clicked() && !(lit && !linked) {
                    out.soft_clip_edit = Some(e);
                }
            }
            if ui.button("Reset").clicked() {
                *soft_clip = SoftClip::default();
                changed = true;
            }
        });
        ui.add_space(4.0);
        let mut row =
            |ui: &mut Ui, name: &str, vals: &mut [f64; 3], range: (f64, f64), def: f64| {
                let label = ui.add(egui::Label::new(name).sense(Sense::click()));
                if label.double_clicked() {
                    if linked {
                        *vals = [def; 3];
                    } else {
                        vals[ch] = def;
                    }
                    changed = true;
                }
                let mut v = vals[ch];
                let r = ui.add(slider(&mut v, range.0..=range.1).fixed_decimals(3));
                if r.changed() {
                    if linked {
                        *vals = [v; 3];
                    } else {
                        vals[ch] = v;
                    }
                    changed = true;
                }
                ui.end_row();
            };
        egui::Grid::new(ui.scope_id().with("soft_clip_grid"))
            .num_columns(2)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                row(
                    ui,
                    "Low",
                    &mut soft_clip.low,
                    (0.0, 1.0),
                    SoftClip::THRESHOLD_DEFAULT,
                );
                row(
                    ui,
                    "Low Soft",
                    &mut soft_clip.low_soft,
                    (0.0, SoftClip::SOFT_MOST),
                    0.0,
                );
                row(
                    ui,
                    "High",
                    &mut soft_clip.high,
                    (0.0, 1.0),
                    SoftClip::THRESHOLD_DEFAULT,
                );
                row(
                    ui,
                    "High Soft",
                    &mut soft_clip.high_soft,
                    (0.0, SoftClip::SOFT_MOST),
                    0.0,
                );
            });
    });
    if changed {
        out.soft_clip = Some(*soft_clip);
    }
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
            Number::new(v)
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

    fn point_unclamped(&self, q: Pos2) -> [f64; 2] {
        let x = (q.x - self.rect.left()) / self.rect.width();
        let y = (self.rect.bottom() - q.y) / self.rect.height();
        [f64::from(x), f64::from(y)]
    }

    fn on_curve(&self, points: &[[f64; 2]], handles: &[[[f64; 2]; 2]], q: Pos2) -> bool {
        let p = self.point(q);
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return false;
        };
        p[0] > first[0]
            && p[0] < last[0]
            && (self
                .screen([p[0], curves::at_with_handles(points, handles, p[0])])
                .y
                - q.y)
                .abs()
                <= GRAB
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragPart {
    Anchor(usize),
    HandleIn(usize),
    HandleOut(usize),
}

type Added<T> = (usize, T);

fn drop_added_on_press_elsewhere<T: Clone + Send + Sync + 'static>(
    ui: &Ui,
    id: egui::Id,
    point: impl Fn(Pos2) -> Option<usize>,
) {
    let pressed = ui.input(|i| match i.pointer.primary_pressed() {
        true => i.pointer.interact_pos(),
        false => None,
    });
    let Some(q) = pressed else {
        return;
    };
    let added = ui.data(|d| d.get_temp::<Added<T>>(id));
    if added.is_some_and(|(k, _)| point(q) != Some(k)) {
        ui.data_mut(|d| d.remove::<Added<T>>(id));
    }
}

fn takes_added<T: Clone + PartialEq + Send + Sync + 'static>(
    ui: &Ui,
    id: egui::Id,
    k: Option<usize>,
    now: &T,
) -> bool {
    let added = ui.data_mut(|d| {
        let added = d.get_temp::<Added<T>>(id);
        d.remove::<Added<T>>(id);
        added
    });
    added.is_some_and(|(at, then)| Some(at) == k && then == *now)
}

fn line(f: &Frame, points: &[[f64; 2]], handles: &[[[f64; 2]; 2]]) -> Vec<Pos2> {
    let chain = curves::chain_with_handles(points, handles);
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

fn hist_color(i: usize, alpha: u8) -> Color32 {
    match i {
        0 => Color32::from_rgba_unmultiplied(230, 70, 70, alpha),
        1 => Color32::from_rgba_unmultiplied(70, 200, 90, alpha),
        2 => Color32::from_rgba_unmultiplied(80, 130, 240, alpha),
        _ => Color32::from_rgba_unmultiplied(210, 210, 210, alpha),
    }
}

fn draw_hist_bars(
    painter: &egui::Painter,
    rect: Rect,
    bins: &[f32; CURVE_HIST_BINS],
    fill: Color32,
) {
    let step = rect.width() / CURVE_HIST_BINS as f32;
    let tall = rect.height() * HIST_SHARE;
    for (k, &v) in bins.iter().enumerate() {
        let h = v.clamp(0.0, 1.0) * tall;
        if h <= 0.5 {
            continue;
        }
        let x = rect.left() + step * k as f32;
        let bar = Rect::from_min_max(pos2(x, rect.bottom() - h), pos2(x + step, rect.bottom()));
        painter.rect_filled(bar, 0.0, fill);
    }
}

fn clamp_handles_after_move(points: &[[f64; 2]], handles: &mut [[[f64; 2]; 2]], k: usize) {
    if handles.len() != points.len() {
        return;
    }
    if let Some(prev) = k.checked_sub(1) {
        let dx = (points[k][0] - points[prev][0]).max(0.0);
        handles[prev][1][0] = handles[prev][1][0].clamp(0.0, dx);
        handles[k][0][0] = handles[k][0][0].clamp(-dx, 0.0);
    }
    if k + 1 < points.len() {
        let dx = (points[k + 1][0] - points[k][0]).max(0.0);
        handles[k][1][0] = handles[k][1][0].clamp(0.0, dx);
        handles[k + 1][0][0] = handles[k + 1][0][0].clamp(-dx, 0.0);
    }
}

fn handle_positions(
    points: &[[f64; 2]],
    handles: &[[[f64; 2]; 2]],
    k: usize,
) -> (Option<[f64; 2]>, Option<[f64; 2]>) {
    if k >= points.len() {
        return (None, None);
    }
    let eff = match handles.len() == points.len() {
        true => handles.to_vec(),
        false => curves::default_handles(points),
    };
    let a = points[k];
    let h_in = (k > 0).then(|| [a[0] + eff[k][0][0], a[1] + eff[k][0][1]]);
    let h_out = (k + 1 < points.len()).then(|| [a[0] + eff[k][1][0], a[1] + eff[k][1][1]]);
    (h_in, h_out)
}

fn editor(
    ui: &mut Ui,
    (all, all_handles): (&CustomCurves, &CustomCurveHandles),
    edit: CurveEdit,
    splines: bool,
    (histogram, bins): (CurveHistogram, Option<&CurveHistogramBins>),
) -> Option<(CustomCurves, CustomCurveHandles, bool)> {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(EDITOR), Sense::click_and_drag());
    let f = Frame { rect };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, Color32::from_gray(28));
    let at = shown(edit);
    if histogram != CurveHistogram::Off
        && let Some(bins) = bins
    {
        if edit == CurveEdit::All {
            for (i, ch) in bins.rgb_y.iter().enumerate().take(3) {
                draw_hist_bars(&painter, rect, ch, hist_color(i, 48));
            }
            draw_hist_bars(&painter, rect, &bins.rgb_y[LUMA], hist_color(LUMA, 58));
        } else {
            if at != LUMA {
                draw_hist_bars(&painter, rect, &bins.rgb_y[LUMA], hist_color(LUMA, 32));
            }
            draw_hist_bars(&painter, rect, &bins.rgb_y[at], hist_color(at, 80));
        }
    }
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
    for i in (0..4).filter(|i| *i != at).chain([at]) {
        let width = if i == at { 1.5 } else { 1.0 };
        painter.add(Shape::line(
            line(&f, &all[i], &all_handles[i]),
            Stroke::new(width, color(i, i == at)),
        ));
    }
    let id = resp.id.with("knot");
    let picked = ui
        .data(|d| d.get_temp::<usize>(id.with("picked")))
        .filter(|&k| k < all[at].len());
    if splines && let Some(k) = picked {
        let anchor = f.screen(all[at][k]);
        let (h_in, h_out) = handle_positions(&all[at], &all_handles[at], k);
        let stem = Stroke::new(1.0, color(at, false));
        let dot_stroke = Stroke::new(1.2, color(at, true));
        for h in [h_in, h_out].into_iter().flatten() {
            let hp = f.screen(h);
            painter.line_segment([anchor, hp], stem);
            painter.circle_filled(hp, HANDLE_DOT, Color32::from_gray(28));
            painter.circle_stroke(hp, HANDLE_DOT, dot_stroke);
        }
    }
    for (k, p) in all[at].iter().enumerate() {
        match picked == Some(k) {
            true => painter.circle_stroke(f.screen(*p), KNOT, Stroke::new(1.5, color(at, true))),
            false => painter.circle_filled(f.screen(*p), KNOT, color(at, true)),
        };
    }
    let mut points = all[at].clone();
    let mut handles = all_handles[at].clone();
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
    let near =
        |points: &[[f64; 2]], q: Pos2| points.iter().position(|p| f.screen(*p).distance(q) <= GRAB);
    let near_handle =
        |points: &[[f64; 2]], handles: &[[[f64; 2]; 2]], q: Pos2| -> Option<DragPart> {
            if !splines {
                return None;
            }
            let k = picked?;
            let (h_in, h_out) = handle_positions(points, handles, k);
            if let Some(h) = h_in
                && f.screen(h).distance(q) <= GRAB
            {
                return Some(DragPart::HandleIn(k));
            }
            if let Some(h) = h_out
                && f.screen(h).distance(q) <= GRAB
            {
                return Some(DragPart::HandleOut(k));
            }
            None
        };
    let (alt, shift) = ui.input(|i| (i.modifiers.alt, i.modifiers.shift));
    let mut changed = false;
    let mut pick = None;
    let mut added = false;
    let added_id = id.with("added");
    drop_added_on_press_elsewhere::<(CurveEdit, CustomCurves)>(ui, added_id, |q| near(&points, q));
    let origin = ui.input(|i| i.pointer.press_origin());
    if resp.drag_started_by(PointerButton::Primary)
        && let Some(q) = origin.or(pointer)
    {
        let part = near_handle(&points, &handles, q).or_else(|| {
            near(&points, q).map(DragPart::Anchor).or_else(|| {
                if !f.on_curve(&points, &handles, q) {
                    return None;
                }
                if splines && handles.is_empty() {
                    handles = curves::default_handles(&points);
                }
                curves::added_with_handles(&mut points, &mut handles, f.point(q), false)
                    .map(DragPart::Anchor)
            })
        });
        changed |= points.len() != all[at].len();
        if let Some(DragPart::Anchor(k)) = part {
            pick = Some(k);
        }
        let join = takes_added(ui, added_id, pick, &(edit, all.clone()));
        ui.data_mut(|d| d.insert_temp(id, part.map(|p| (p, join))));
    }
    let held = ui
        .data(|d| d.get_temp::<Option<(DragPart, bool)>>(id))
        .flatten();
    if resp.dragged_by(PointerButton::Primary)
        && let (Some((part, _)), Some(q)) = (held, pointer)
    {
        match part {
            DragPart::Anchor(k) if k < points.len() => {
                let mut p = f.point(q);
                if alt {
                    p[1] = p[0];
                }
                curves::moved(&mut points, k, p);
                clamp_handles_after_move(&points, &mut handles, k);
                changed = true;
            }
            DragPart::HandleIn(k) if k < points.len() => {
                curves::drag_handle(&points, &mut handles, k, false, f.point_unclamped(q));
                changed = true;
            }
            DragPart::HandleOut(k) if k < points.len() => {
                curves::drag_handle(&points, &mut handles, k, true, f.point_unclamped(q));
                changed = true;
            }
            _ => {}
        }
    }
    if resp.drag_stopped_by(PointerButton::Primary) {
        ui.data_mut(|d| d.remove::<Option<(DragPart, bool)>>(id));
    }
    if resp.clicked()
        && let Some(q) = pointer
        && near_handle(&points, &handles, q).is_none()
    {
        pick = near(&points, q);
        if pick.is_none() && f.on_curve(&points, &handles, q) {
            if splines && handles.is_empty() {
                handles = curves::default_handles(&points);
            }
            let mut p = f.point(q);
            if shift {
                p[1] = curves::at_with_handles(&points, &handles, p[0]);
            }
            pick = curves::added_with_handles(&mut points, &mut handles, p, shift);
            added = pick.is_some();
            changed |= added;
        }
    }
    if resp.secondary_clicked()
        && let Some(k) = pointer.and_then(|q| near(&points, q))
        && curves::removed_with_handles(&mut points, &mut handles, k)
    {
        changed = true;
    }
    if let Some(k) = pick {
        ui.data_mut(|d| d.insert_temp(id.with("picked"), k));
    }
    if !changed || (points == all[at] && handles == all_handles[at]) {
        return None;
    }
    let mut out_curves = all.clone();
    let mut out_handles = all_handles.clone();
    match edit {
        CurveEdit::All => {
            out_curves = std::array::from_fn(|_| points.clone());
            out_handles = std::array::from_fn(|_| handles.clone());
        }
        _ => {
            out_curves[at] = points;
            out_handles[at] = handles;
        }
    }
    if added && let Some(k) = pick {
        ui.data_mut(|d| d.insert_temp(added_id, (k, (edit, out_curves.clone()))));
    }
    Some((out_curves, out_handles, held.is_some_and(|(_, join)| join)))
}

const WIDE: f32 = 480.0;

const TALL: f32 = 180.0;

const HUE_SHOWN: f64 = 104.0;

const MOST_HUE: f64 = 359.99;

const SIXTH: f64 = 1.0 / 6.0;

const BAND: f32 = 6.0;

const BAND_STEPS: usize = 48;

const HUES: [(&str, f64, [u8; 3]); 6] = [
    ("Red", 0.0, [230, 60, 60]),
    ("Yellow", SIXTH, [230, 220, 60]),
    ("Green", 2.0 * SIXTH, [70, 200, 80]),
    ("Cyan", 3.0 * SIXTH, [60, 210, 220]),
    ("Blue", 4.0 * SIXTH, [70, 100, 240]),
    ("Magenta", 5.0 * SIXTH, [220, 70, 220]),
];

const LUM_PATCHES: [(&str, f64, u8); 2] = [("Black", 0.25, 20), ("White", 0.75, 235)];

const EDGE_INPUT: f64 = 0.02;

const MODES: [(CurveMode, &str); 7] = [
    (CurveMode::Custom, "Custom"),
    (CurveMode::HueVsHue, "Hue Vs Hue"),
    (CurveMode::HueVsSat, "Hue Vs Sat"),
    (CurveMode::HueVsLum, "Hue Vs Lum"),
    (CurveMode::LumVsSat, "Lum Vs Sat"),
    (CurveMode::SatVsSat, "Sat Vs Sat"),
    (CurveMode::SatVsLum, "Sat Vs Lum"),
];

#[derive(Debug, Default)]
pub(crate) struct ModesOut {
    pub(crate) mode: Option<CurveMode>,
    pub(crate) expanded: Option<bool>,
    pub(crate) histogram: Option<CurveHistogram>,
}

pub(crate) fn mode_title(mode: CurveMode) -> &'static str {
    match mode {
        CurveMode::Custom => "Curves - Custom",
        CurveMode::HueVsHue => "Curves - Hue Vs Hue",
        CurveMode::HueVsSat => "Curves - Hue Vs Sat",
        CurveMode::HueVsLum => "Curves - Hue Vs Lum",
        CurveMode::LumVsSat => "Curves - Lum Vs Sat",
        CurveMode::SatVsSat => "Curves - Sat Vs Sat",
        CurveMode::SatVsLum => "Curves - Sat Vs Lum",
    }
}

pub(crate) fn modes(
    ui: &mut Ui,
    mode: CurveMode,
    expanded: bool,
    histogram: CurveHistogram,
) -> ModesOut {
    let mut out = ModesOut::default();
    ui.horizontal(|ui| {
        for (m, text) in MODES {
            if ui.selectable_label(mode == m, text).clicked() && mode != m {
                out.mode = Some(m);
            }
        }
        ui.separator();
        let (glyph, tip) = match expanded {
            true => (icon::ARROWS_IN_SIMPLE, "Collapse"),
            false => (icon::ARROWS_OUT_SIMPLE, "Expand"),
        };
        if ui.button(glyph).on_hover_text(tip).clicked() {
            out.expanded = Some(!expanded);
        }
        if mode != CurveMode::Custom {
            ui.menu_button(icon::DOTS_THREE, |ui| {
                if let Some(h) = histogram_menu(ui, histogram) {
                    out.histogram = Some(h);
                }
            });
        }
    });
    out
}

fn names(c: HslCurve) -> (&'static str, &'static str) {
    match c {
        HslCurve::HueVsHue => ("Input Hue", "Hue Rotate"),
        HslCurve::HueVsSat => ("Input Hue", "Saturation"),
        HslCurve::HueVsLum => ("Input Hue", "Lum Gain"),
        HslCurve::LumVsSat => ("Input Lum", "Saturation"),
        HslCurve::SatVsSat => ("Input Sat", "Output Sat"),
        HslCurve::SatVsLum => ("Input Sat", "Lum"),
    }
}

fn shown_input(c: HslCurve, x: f64) -> f64 {
    match c {
        HslCurve::LumVsSat => x,
        HslCurve::SatVsSat | HslCurve::SatVsLum => x / 2.0,
        _ => (360.0 * x - HUE_SHOWN).rem_euclid(360.0),
    }
}

fn typed_input(c: HslCurve, v: f64) -> f64 {
    match c {
        HslCurve::LumVsSat => v,
        HslCurve::SatVsSat | HslCurve::SatVsLum => 2.0 * v,
        _ => ((v.clamp(0.0, MOST_HUE) + HUE_SHOWN) / 360.0).rem_euclid(1.0),
    }
}

fn input_range(c: HslCurve) -> (f64, f64) {
    match c {
        HslCurve::LumVsSat => (EDGE_INPUT, 1.0 - EDGE_INPUT),
        HslCurve::SatVsSat | HslCurve::SatVsLum => (EDGE_INPUT / 2.0, 0.5 - EDGE_INPUT / 2.0),
        _ => (0.0, MOST_HUE),
    }
}

struct Plot {
    rect: Rect,
    low: f64,
    high: f64,
}

impl Plot {
    fn screen(&self, p: [f64; 2]) -> Pos2 {
        let t = (p[1] - self.low) / (self.high - self.low);
        pos2(
            self.rect.left() + p[0] as f32 * self.rect.width(),
            self.rect.bottom() - t as f32 * self.rect.height(),
        )
    }

    fn point(&self, q: Pos2) -> [f64; 2] {
        let x = ((q.x - self.rect.left()) / self.rect.width()).clamp(0.0, 1.0);
        let t = ((self.rect.bottom() - q.y) / self.rect.height()).clamp(0.0, 1.0);
        [
            f64::from(x),
            self.low + f64::from(t) * (self.high - self.low),
        ]
    }
}

fn value_at(c: HslCurve, points: &[[f64; 2]], x: f64) -> f64 {
    match points.is_empty() {
        true => c.neutral(),
        false => curves::hsl_at(&curves::hsl_chain(points, c), x, c),
    }
}

fn inserted(c: HslCurve, points: &mut Vec<[f64; 2]>, p: [f64; 2]) -> Option<usize> {
    let x = match c.around() {
        true => p[0].min(1.0 - curves::LEAST_GAP),
        false => p[0],
    };
    if points.len() >= MOST_CURVE_POINTS
        || points.iter().any(|q| (q[0] - x).abs() < curves::LEAST_GAP)
        || (!c.around() && (x <= 0.0 || x >= 1.0))
    {
        return None;
    }
    let i = points.iter().position(|q| q[0] > x).unwrap_or(points.len());
    points.insert(i, [x, p[1]]);
    Some(i)
}

fn end_point(c: HslCurve, points: &[[f64; 2]], k: usize) -> bool {
    !c.around() && (k == 0 || k + 1 == points.len())
}

fn input_room(points: &[[f64; 2]], k: usize) -> (f64, f64) {
    let floor = k
        .checked_sub(1)
        .map_or(0.0, |i| points[i][0] + curves::LEAST_GAP);
    let top = points
        .get(k + 1)
        .map_or(1.0 - curves::LEAST_GAP, |q| q[0] - curves::LEAST_GAP);
    (floor, top.max(floor))
}

fn placed(c: HslCurve, points: &mut [[f64; 2]], k: usize, p: [f64; 2]) {
    let (low, high) = c.range();
    let value = p[1].clamp(low, high);
    if end_point(c, points, k) {
        points[k][1] = value;
        return;
    }
    let (floor, top) = input_room(points, k);
    points[k] = [p[0].clamp(floor, top), value];
}

fn band_color(c: HslCurve, t: f64) -> Color32 {
    let level = |v: f64| (v.clamp(0.0, 1.0) * 255.0) as u8;
    match c {
        HslCurve::LumVsSat => Color32::from_gray(level(t)),
        HslCurve::SatVsSat | HslCurve::SatVsLum => {
            let low = level(0.5 - 0.4 * t);
            Color32::from_rgb(level(0.5 + 0.4 * t), low, low)
        }
        _ => {
            let h = t * 6.0;
            let part = |n: f64| {
                let k = (n + h).rem_euclid(6.0);
                level(0.85 - 0.7 * k.min(4.0 - k).clamp(0.0, 1.0))
            };
            Color32::from_rgb(part(5.0), part(3.0), part(1.0))
        }
    }
}

fn band(ui: &Ui, c: HslCurve, rect: Rect) {
    let painter = ui.painter_at(rect);
    let width = rect.width() / BAND_STEPS as f32;
    for k in 0..BAND_STEPS {
        let left = rect.left() + width * k as f32;
        let cell = Rect::from_min_size(pos2(left, rect.bottom() - BAND), Vec2::new(width, BAND));
        let t = (k as f64 + 0.5) / BAND_STEPS as f64;
        painter.rect_filled(cell, 0.0, band_color(c, t));
    }
}

fn draw_hsl_histogram(painter: &egui::Painter, c: HslCurve, rect: Rect, bins: &CurveHistogramBins) {
    let area = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - BAND));
    if c.around() {
        let step = area.width() / CURVE_HIST_BINS as f32;
        let tall = area.height() * HIST_SHARE;
        for (k, &v) in bins.hue.iter().enumerate() {
            let h = v.clamp(0.0, 1.0) * tall;
            if h <= 0.5 {
                continue;
            }
            let t = (k as f64 + 0.5) / CURVE_HIST_BINS as f64;
            let [r, g, b, _] = band_color(c, t).to_array();
            let fill = Color32::from_rgba_unmultiplied(r, g, b, 75);
            let x = area.left() + step * k as f32;
            let bar = Rect::from_min_max(pos2(x, area.bottom() - h), pos2(x + step, area.bottom()));
            painter.rect_filled(bar, 0.0, fill);
        }
        return;
    }
    let values = match c {
        HslCurve::LumVsSat => &bins.rgb_y[LUMA],
        _ => &bins.sat,
    };
    draw_hist_bars(painter, area, values, hist_color(LUMA, 64));
}

fn hsl_editor(
    ui: &mut Ui,
    c: HslCurve,
    all: &[[f64; 2]],
    picked: &mut Option<usize>,
    (histogram, bins): (CurveHistogram, Option<&CurveHistogramBins>),
) -> Option<(Vec<[f64; 2]>, bool)> {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(WIDE, TALL), Sense::click_and_drag());
    let (low, high) = c.range();
    let f = Plot { rect, low, high };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, Color32::from_gray(28));
    if histogram != CurveHistogram::Off
        && let Some(bins) = bins
    {
        draw_hsl_histogram(&painter, c, rect, bins);
    }
    let grid = Stroke::new(1.0, Color32::from_gray(44));
    let lines = if c.around() { 6 } else { 4 };
    for k in 1..lines {
        let t = k as f32 / lines as f32;
        painter.vline(rect.left() + t * rect.width(), rect.y_range(), grid);
    }
    painter.hline(
        rect.x_range(),
        f.screen([0.0, c.neutral()]).y,
        Stroke::new(1.0, Color32::from_gray(70)),
    );
    band(ui, c, rect);
    let drawn: Vec<Pos2> = (0..=DRAWN)
        .map(|k| {
            let x = k as f64 / DRAWN as f64;
            f.screen([x, value_at(c, all, x)])
        })
        .collect();
    let line = color(LUMA, true);
    painter.add(Shape::line(drawn, Stroke::new(1.5, line)));
    for (k, p) in all.iter().enumerate() {
        match *picked == Some(k) {
            true => painter.circle_stroke(f.screen(*p), KNOT, Stroke::new(1.5, line)),
            false => painter.circle_filled(f.screen(*p), KNOT, line),
        };
    }
    let mut points = all.to_vec();
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
    let near =
        |points: &[[f64; 2]], q: Pos2| points.iter().position(|p| f.screen(*p).distance(q) <= GRAB);
    let id = resp.id.with("held");
    let added_id = resp.id.with(("added", c.field()));
    drop_added_on_press_elsewhere::<Vec<[f64; 2]>>(ui, added_id, |q| near(&points, q));
    let origin = ui.input(|i| i.pointer.press_origin());
    if resp.drag_started_by(PointerButton::Primary)
        && let Some(q) = origin.or(pointer)
    {
        let k = near(&points, q).or_else(|| inserted(c, &mut points, f.point(q)));
        let join = takes_added(ui, added_id, k, &all.to_vec());
        ui.data_mut(|d| d.insert_temp(id, k.map(|k| (k, join))));
        *picked = k.or(*picked);
    }
    let held = ui
        .data(|d| d.get_temp::<Option<(usize, bool)>>(id))
        .flatten();
    if resp.dragged_by(PointerButton::Primary)
        && let (Some((k, _)), Some(q)) = (held, pointer)
        && k < points.len()
    {
        placed(c, &mut points, k, f.point(q));
    }
    if resp.drag_stopped_by(PointerButton::Primary) {
        ui.data_mut(|d| d.remove::<Option<(usize, bool)>>(id));
    }
    if resp.clicked()
        && let Some(q) = pointer
    {
        *picked = near(&points, q).or_else(|| inserted(c, &mut points, f.point(q)));
        if points != all
            && let Some(k) = *picked
        {
            ui.data_mut(|d| d.insert_temp(added_id, (k, points.clone())));
        }
    }
    if resp.secondary_clicked()
        && let Some(k) = pointer.and_then(|q| near(&points, q))
        && !end_point(c, &points, k)
    {
        points.remove(k);
        *picked = None;
    }
    (points != all).then(|| (points, held.is_some_and(|(_, join)| join)))
}

fn patched(c: HslCurve, now: &[[f64; 2]], x: f64) -> (Vec<[f64; 2]>, Option<usize>) {
    let mut next = now.to_vec();
    let spots: &[f64] = match c.around() {
        true => &[x - SIXTH, x + SIXTH, x],
        false => &[x],
    };
    for at in spots {
        let at = at.rem_euclid(1.0);
        inserted(c, &mut next, [at, value_at(c, now, at)]);
    }
    let k = next
        .iter()
        .position(|p| (p[0] - x).abs() < curves::LEAST_GAP);
    (next, k)
}

pub(crate) fn hsl(
    ui: &mut Ui,
    c: HslCurve,
    all: &[[f64; 2]],
    histogram: CurveHistogram,
    bins: Option<&CurveHistogramBins>,
) -> Option<(Vec<[f64; 2]>, bool)> {
    let id = ui.scope_id().with(("hsl_picked", c.field()));
    let mut picked = ui
        .data(|d| d.get_temp::<usize>(id))
        .filter(|k| *k < all.len());
    let (mut points, join) = match hsl_editor(ui, c, all, &mut picked, (histogram, bins)) {
        Some((points, join)) => (Some(points), join),
        None => (None, false),
    };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let now = points.clone().unwrap_or_else(|| all.to_vec());
        let mut spots: Vec<(&str, f64, Color32)> = Vec::new();
        if c.around() {
            spots.extend(
                HUES.iter()
                    .map(|(n, x, [r, g, b])| (*n, *x, Color32::from_rgb(*r, *g, *b))),
            );
        }
        if c == HslCurve::LumVsSat {
            spots.extend(
                LUM_PATCHES
                    .iter()
                    .map(|(n, x, v)| (*n, *x, Color32::from_gray(*v))),
            );
        }
        for (name, x, fill) in spots {
            if patch(ui, fill).on_hover_text(name).clicked() {
                let (next, k) = patched(c, &now, x);
                picked = k;
                points = Some(next);
            }
        }
    });
    ui.add_space(4.0);
    let (input_name, value_name) = names(c);
    let shown = points.clone().unwrap_or_else(|| all.to_vec());
    let point = picked.and_then(|k| shown.get(k).copied());
    ui.horizontal(|ui| {
        let (low, high) = input_range(c);
        let mut input = shown_input(c, point.map_or(0.0, |p| p[0]));
        let fixed = picked.is_none_or(|k| end_point(c, &shown, k));
        ui.label(input_name);
        let r = ui.add_enabled(
            !fixed,
            Number::new(&mut input)
                .speed(0.01)
                .range(low..=high)
                .fixed_decimals(2)
                .update_while_editing(false),
        );
        if r.changed()
            && let Some(k) = picked
        {
            let x = typed_input(c, input);
            let (floor, top) = input_room(&shown, k);
            if (floor..=top).contains(&x) {
                let mut next = shown.clone();
                next[k][0] = x;
                points = Some(next);
            }
        }
        let (low, high) = c.range();
        let mut value = point.map_or(c.neutral(), |p| p[1]);
        ui.label(value_name);
        let r = ui.add_enabled(
            point.is_some(),
            Number::new(&mut value)
                .speed(0.01)
                .range(low..=high)
                .fixed_decimals(2)
                .update_while_editing(false),
        );
        if r.changed()
            && let Some(k) = picked
        {
            let mut next = points.clone().unwrap_or_else(|| shown.clone());
            next[k][1] = value;
            points = Some(next);
        }
    });
    ui.data_mut(|d| match picked {
        Some(k) => {
            d.insert_temp(id, k);
        }
        None => d.remove::<usize>(id),
    });
    points.filter(|p| p != all).map(|p| (p, join))
}

fn patch(ui: &mut Ui, fill: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(4.0 * DOT, 3.0 * DOT), Sense::click());
    ui.painter().rect_filled(rect, 2.0, fill);
    resp
}
