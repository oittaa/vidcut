use std::time::{Duration, Instant};

use egui::{DragValue, Key, Ui};
use egui_phosphor::regular as icon;
use serde_json::{Map, Value, json};
use vidcut_core::model::{Blanking, Picture, Project, Sizing};
use vidcut_core::sizing_presets::{Named, SizingPreset, SizingPresetKind};

use super::export::Ask;
use super::workspace::{Workspace, dim};

const FRESH: Duration = Duration::from_secs(2);

fn field(
    ui: &mut Ui,
    (label, key): (&str, &str),
    now: f64,
    (lo, hi, speed): (f64, f64, f64),
) -> Option<f64> {
    let id = ui.scope_id().with(("sizing", key));
    ui.label(label);
    let mut v = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(now);
    let r = ui.add(
        DragValue::new(&mut v)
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
    let (reach, turns) = (Sizing::REACH, Picture::TURNS);
    egui::Grid::new("sizing").num_columns(4).show(ui, |ui| {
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

pub(super) fn blanking(ui: &mut Ui, b: &Blanking, (w, h): (f64, f64)) -> Map<String, Value> {
    let mut out = Map::new();
    ui.strong("Blanking");
    egui::Grid::new("blanking").num_columns(4).show(ui, |ui| {
        let rows = [
            [("Top", "top", b.top, h), ("Right", "right", b.right, w)],
            [
                ("Bottom", "bottom", b.bottom, h),
                ("Left", "left", b.left, w),
            ],
        ];
        for row in rows {
            for (label, key, now, most) in row {
                if let Some(x) = field(ui, (label, key), now, (0.0, most, 1.0)) {
                    out.insert(key.into(), json!(x));
                }
            }
            ui.end_row();
        }
    });
    let mut smooth = b.smooth;
    if ui.checkbox(&mut smooth, "Smooth").changed() {
        out.insert("smooth".into(), json!(smooth));
    }
    out
}

#[derive(Debug, Clone, Default)]
enum Step {
    #[default]
    Choosing,
    Naming(String),
    Deleting(String),
}

#[derive(Default)]
pub(super) struct Presets {
    input: Vec<Named>,
    output: Vec<Named>,
    read: Option<Instant>,
    step: Step,
    asking: Option<(Ask, String)>,
    error: String,
    focus: bool,
}

impl Presets {
    fn of(&mut self, kind: SizingPresetKind) -> &[Named] {
        if self.read.is_none_or(|t| t.elapsed() > FRESH) {
            self.reread();
        }
        match kind {
            SizingPresetKind::Input => &self.input,
            SizingPresetKind::Output => &self.output,
        }
    }

    fn reread(&mut self) {
        let dir = vidcut_core::sizing_presets::dir();
        self.input = vidcut_core::sizing_presets::read(&dir, SizingPresetKind::Input).presets;
        self.output = vidcut_core::sizing_presets::read(&dir, SizingPresetKind::Output).presets;
        self.read = Some(Instant::now());
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl Workspace {
    pub(super) fn sizing_presets_row(
        &mut self,
        ui: &mut Ui,
        kind: SizingPresetKind,
        now: SizingPreset,
    ) -> Option<String> {
        let s = &mut self.sizing_presets;
        let mut said = None;
        if let Some((ask, what)) = &s.asking
            && let Some(answer) = ask.take()
        {
            match answer {
                Ok(_) => {
                    said = Some(what.clone());
                    s.reread();
                    s.step = Step::Choosing;
                    s.error.clear();
                }
                Err(e) => s.error = e.message,
            }
            s.asking = None;
        }
        if let Some(what) = said {
            self.say(what);
        }
        let s = &mut self.sizing_presets;
        let presets = s.of(kind).to_vec();
        let shown = presets.iter().find(|n| n.preset == now);
        let idle = matches!(s.step, Step::Choosing) && s.asking.is_none();
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.label("Preset");
            egui::ComboBox::from_id_salt(("sizing-preset", kind))
                .selected_text(shown.map_or("Custom", |n| n.name.as_str()))
                .width(160.0)
                .show_ui(ui, |ui| {
                    for n in &presets {
                        let on = shown.is_some_and(|s| s.name == n.name);
                        if ui.selectable_label(on, &n.name).clicked() {
                            picked = Some(n.name.clone());
                        }
                    }
                    if presets.is_empty() {
                        ui.label(dim("No Presets"));
                    }
                });
            let add = ui.add_enabled(idle, egui::Button::new(icon::PLUS));
            if add.on_hover_text("Save As Preset").clicked() {
                let name = shown.map(|n| n.name.clone()).unwrap_or_default();
                s.step = Step::Naming(name);
                s.focus = true;
                s.error.clear();
            }
            let trash = ui.add_enabled(idle && shown.is_some(), egui::Button::new(icon::TRASH));
            if trash.on_hover_text("Delete Preset").clicked()
                && let Some(n) = shown
            {
                s.step = Step::Deleting(n.name.clone());
                s.error.clear();
            }
        });
        let mut step = s.step.clone();
        let mut sent = None;
        match &mut step {
            Step::Choosing => {}
            Step::Naming(name) => {
                let mut save = false;
                ui.horizontal(|ui| {
                    ui.label("Name");
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(160.0));
                    if std::mem::take(&mut s.focus) {
                        r.request_focus();
                    }
                    save |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let update = presets.iter().any(|n| same(&n.name, name));
                    let label = if update { "Update" } else { "Save" };
                    let button = egui::Button::new(label);
                    save |= ui.add_enabled(s.asking.is_none(), button).clicked();
                    if ui.button("Cancel").clicked() {
                        s.step = Step::Choosing;
                        s.error.clear();
                    }
                    if save && matches!(s.step, Step::Naming(_)) {
                        let params = json!({
                            "kind": kind,
                            "name": name.trim(),
                            "sizing": now.sizing,
                            "blanking": now.blanking,
                            "overwrite": update,
                        });
                        let what = format!("Saved preset {}", name.trim());
                        sent = Some(("sizing.presets.save", params, what));
                    }
                });
            }
            Step::Deleting(name) => {
                ui.horizontal(|ui| {
                    ui.label(format!("Delete preset {name}? This can't be undone."));
                    let ok = ui.add_enabled(s.asking.is_none(), egui::Button::new("OK"));
                    if ok.clicked() {
                        let params = json!({ "kind": kind, "name": name });
                        let what = format!("Deleted preset {name}");
                        sent = Some(("sizing.presets.delete", params, what));
                    }
                    if ui.button("Cancel").clicked() {
                        s.step = Step::Choosing;
                    }
                });
            }
        }
        if let (Step::Naming(n), Step::Naming(_)) = (step, &s.step) {
            s.step = Step::Naming(n);
        }
        if let Some((method, params, what)) = sent {
            let ask = Ask::send(&self.live, ui.ctx(), method, params);
            self.sizing_presets.asking = Some((ask, what));
        }
        let s = &self.sizing_presets;
        if !s.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &s.error);
        }
        picked
    }

    pub(super) fn output_blanking_menu(&mut self, ui: &mut Ui, p: &Project) {
        let [w, h] = p.frame_size();
        let now = p.output_sizing().and_then(|o| o.blanking.ratio((w, h)));
        let open = p.compound_path.is_empty() && p.timeline().is_some();
        ui.add_enabled_ui(open, |ui| {
            for r in Blanking::RATIOS {
                let on = now.is_some_and(|x| (x - r).abs() < 1e-9);
                if ui.selectable_label(on, format!("{r:.2}")).clicked() {
                    self.send("timeline.blanking", json!({ "ratio": r }));
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("Reset").clicked() {
                self.send("timeline.blanking", json!({}));
                ui.close();
            }
        });
    }
}
