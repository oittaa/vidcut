use crate::controls::number::Number;
use egui::Ui;
use vidcut_commands::GradeSizingChange;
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

type SizingField<'a> = (
    &'a str,
    &'a str,
    f64,
    (f64, f64, f64),
    f64,
    fn(&mut GradeSizingChange, f64),
);

pub(crate) fn body(ui: &mut Ui, v: &Sizing, (w, h): (f64, f64)) -> GradeSizingChange {
    let mut out = GradeSizingChange::default();
    let (lo, hi) = Sizing::SCALE;
    let (reach, turns, lean) = (Sizing::REACH, Picture::TURNS, Picture::LEAN);
    egui::Grid::new("input_sizing")
        .num_columns(4)
        .show(ui, |ui| {
            let mut row = |left: SizingField<'_>, right: SizingField<'_>| {
                for (label, key, now, range, unit, set) in [left, right] {
                    if let Some(x) = field(ui, (label, key), now, range) {
                        set(&mut out, x / unit);
                    }
                }
                ui.end_row();
            };
            row(
                (
                    "Pan",
                    "pan",
                    v.pan * w,
                    (-reach * w, reach * w, 1.0),
                    w,
                    |c, x| c.pan = Some(x),
                ),
                (
                    "Tilt",
                    "tilt",
                    v.tilt * h,
                    (-reach * h, reach * h, 1.0),
                    h,
                    |c, x| c.tilt = Some(x),
                ),
            );
            row(
                ("Zoom", "zoom", v.zoom, (lo, hi, 0.005), 1.0, |c, x| {
                    c.zoom = Some(x)
                }),
                (
                    "Rotate",
                    "rotate",
                    v.rotate,
                    (-turns, turns, 0.1),
                    1.0,
                    |c, x| c.rotate = Some(x),
                ),
            );
            row(
                ("Width", "width", v.width, (lo, hi, 0.005), 1.0, |c, x| {
                    c.width = Some(x)
                }),
                (
                    "Height",
                    "height",
                    v.height,
                    (lo, hi, 0.005),
                    1.0,
                    |c, x| c.height = Some(x),
                ),
            );
            row(
                (
                    "Pitch",
                    "pitch",
                    v.pitch,
                    (-lean, lean, 0.005),
                    1.0,
                    |c, x| c.pitch = Some(x),
                ),
                ("Yaw", "yaw", v.yaw, (-lean, lean, 0.005), 1.0, |c, x| {
                    c.yaw = Some(x)
                }),
            );
        });
    ui.horizontal(|ui| {
        ui.label("Flip");
        if ui
            .selectable_label(v.flip_horizontal, "Horizontal")
            .clicked()
        {
            out.flip_horizontal = Some(!v.flip_horizontal);
        }
        if ui.selectable_label(v.flip_vertical, "Vertical").clicked() {
            out.flip_vertical = Some(!v.flip_vertical);
        }
    });
    out
}
