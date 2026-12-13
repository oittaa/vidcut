use crate::gui::number::Number;
use egui::Ui;
use serde_json::{Map, Value, json};
use vidcut_project::model::{Picture, Sizing};

fn field(
    ui: &mut Ui,
    (label, key): (&str, &str),
    now: f64,
    (lo, hi, speed): (f64, f64, f64),
) -> Option<f64> {
    let id = ui.scope_id().with(("input_sizing", key));
    ui.label(label);
    let mut v = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(now);
    let r = ui.add(
        Number::new(&mut v)
            .range(lo..=hi)
            .speed(speed)
            .fixed_decimals(3),
    );
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
    }
    let mut out = None;
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        ui.data_mut(|d| d.remove::<f64>(id));
        out = (v != now).then_some(v);
    }
    out
}

pub(super) fn body(ui: &mut Ui, v: &Sizing, (w, h): (f64, f64)) -> Map<String, Value> {
    let mut out = Map::new();
    let (lo, hi) = Sizing::SCALE;
    let (reach, turns, lean) = (Sizing::REACH, Picture::TURNS, Picture::LEAN);
    egui::Grid::new("input_sizing")
        .num_columns(4)
        .show(ui, |ui| {
            let rows = [
                [
                    ("Pan", "pan", v.pan * w, (-reach * w, reach * w, 1.0), w),
                    ("Tilt", "tilt", v.tilt * h, (-reach * h, reach * h, 1.0), h),
                ],
                [
                    ("Zoom", "zoom", v.zoom, (lo, hi, 0.005), 1.0),
                    ("Rotate", "rotate", v.rotate, (-turns, turns, 0.1), 1.0),
                ],
                [
                    ("Width", "width", v.width, (lo, hi, 0.005), 1.0),
                    ("Height", "height", v.height, (lo, hi, 0.005), 1.0),
                ],
                [
                    ("Pitch", "pitch", v.pitch, (-lean, lean, 0.005), 1.0),
                    ("Yaw", "yaw", v.yaw, (-lean, lean, 0.005), 1.0),
                ],
            ];
            for row in rows {
                for (label, key, now, range, unit) in row {
                    if let Some(x) = field(ui, (label, key), now, range) {
                        out.insert(key.into(), json!(x / unit));
                    }
                }
                ui.end_row();
            }
        });
    ui.horizontal(|ui| {
        ui.label("Flip");
        if ui
            .selectable_label(v.flip_horizontal, "Horizontal")
            .clicked()
        {
            out.insert("flip_horizontal".into(), json!(!v.flip_horizontal));
        }
        if ui.selectable_label(v.flip_vertical, "Vertical").clicked() {
            out.insert("flip_vertical".into(), json!(!v.flip_vertical));
        }
    });
    out
}
