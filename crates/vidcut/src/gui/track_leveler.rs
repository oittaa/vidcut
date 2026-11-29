use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, UiBuilder, vec2};
use serde_json::{Value, json};
use vidcut_core::leveler::{OUTPUT_DB, PRESETS, fits, label, switched_on};
use vidcut_core::model::{DialogueLeveler, Project, Track};

use super::dialog;
use super::theme;
use super::workspace::Workspace;

const WIDTH: f32 = 340.0;
const SLIDER_WIDTH: f32 = 150.0;
const SLOT: &str = "Dial Lev";
const ON: Color32 = Color32::from_rgb(235, 140, 40);
const RESET_GAIN_DB: f64 = 2.0;

#[derive(Debug, Clone, Default)]
pub struct TrackLevelerUi {
    open: Option<String>,
    gain: Option<(String, f64)>,
}

fn shown(t: &Track) -> DialogueLeveler {
    t.dialogue_leveler.unwrap_or(DialogueLeveler {
        on: false,
        ..switched_on()
    })
}

fn process_row(ui: &mut egui::Ui, name: &str, key: &str, now: bool) -> Option<Value> {
    let mut on = now;
    dialog::row(ui, name, |ui| {
        dialog::switch(ui, |ui| {
            ui.selectable_value(&mut on, false, "Off");
            ui.selectable_value(&mut on, true, "On");
        });
    });
    (on != now).then(|| json!({ key: on }))
}

impl Workspace {
    pub(super) fn open_track_leveler(&mut self, id: &str) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let t = p.track(id).ok_or_else(|| format!("no track {id}"))?;
        if !t.has_sound() {
            return Err(format!("{id} has no sound"));
        }
        vidcut_core::leveler::on_track(p.mix_format(t), t.format).map_err(|e| e.message)?;
        self.track_leveler = TrackLevelerUi {
            open: Some(id.to_string()),
            gain: None,
        };
        Ok(())
    }

    pub(super) fn close_track_leveler(&mut self) {
        self.track_leveler = TrackLevelerUi::default();
    }

    pub(super) fn track_leveler_open(&self) -> bool {
        self.track_leveler.open.is_some()
    }

    fn put_leveler(&self, track: &str, change: Value) {
        self.send(
            "track.set",
            json!({ "track": track, "dialogue_leveler": change }),
        );
    }

    pub(super) fn leveler_controls(&mut self, ui: &mut egui::Ui, p: &Project, t: &Track) {
        if !fits(p.mix_format(t), t.format) {
            return;
        }
        let on = t.dialogue_leveler.is_some_and(|l| l.on);
        ui.horizontal(|ui| {
            ui.label("FX");
            let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let hovered = ui.rect_contains_pointer(rect);
            let mut slot = ui.new_child(
                UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            slot.spacing_mut().item_spacing.x = 2.0;
            if !hovered {
                let text = RichText::new(SLOT).small();
                slot.label(match on {
                    true => text.color(ON),
                    false => text.italics().color(theme::colors().text_dim),
                });
                return;
            }
            let tip = if on { "Disable" } else { "Enable" };
            let dot =
                RichText::new("●")
                    .small()
                    .color(if on { ON } else { theme::colors().text_dim });
            if slot.small_button(dot).on_hover_text(tip).clicked() {
                self.put_leveler(&t.id, json!({ "on": !on }));
            }
            if slot.small_button("Controls").clicked() {
                let _ = self.open_track_leveler(&t.id);
            }
        });
    }

    pub(super) fn track_leveler_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.track_leveler.open.clone() else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(t) = p
            .track(&id)
            .filter(|t| t.has_sound() && fits(p.mix_format(t), t.format))
        else {
            self.track_leveler = TrackLevelerUi::default();
            return;
        };
        let l = shown(t);
        let name = t.name.clone().unwrap_or_else(|| t.id.clone());
        let mut gain = match &self.track_leveler.gain {
            Some((owner, v)) if *owner == id => *v,
            _ => l.output_gain_db,
        };
        let (mut put, mut sliding, mut slid) = (None, false, false);
        let (mut close, mut open) = (false, true);
        let title = format!("Dialogue Leveler - {name}");
        dialog::window_of(ctx, &title, &mut open, WIDTH, |ui| {
            dialog::form(ui, "track-leveler-form", |ui| {
                let mut on = l.on;
                dialog::row(ui, "Dialogue Leveler", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut on, false, "Off");
                        ui.selectable_value(&mut on, true, "On");
                    });
                });
                if on != l.on {
                    put = Some(json!({ "on": on }));
                }
                if !l.on {
                    ui.disable();
                }
                dialog::row(ui, "Mode", |ui| {
                    egui::ComboBox::from_id_salt("track-leveler-mode")
                        .selected_text(label(l.preset))
                        .show_ui(ui, |ui| {
                            for preset in PRESETS {
                                let picked = ui.selectable_label(l.preset == preset, label(preset));
                                if picked.clicked() && l.preset != preset {
                                    put = Some(json!({ "preset": preset }));
                                }
                            }
                        });
                });
                for (name, key, now) in [
                    ("Reduce Loud Dialogue", "reduce_loud", l.reduce_loud),
                    ("Lift Soft Dialogue", "lift_soft", l.lift_soft),
                    (
                        "Reduce Background",
                        "background_reduction",
                        l.background_reduction,
                    ),
                ] {
                    if let Some(change) = process_row(ui, name, key, now) {
                        put = Some(change);
                    }
                }
                dialog::row(ui, "Output Gain", |ui| {
                    ui.spacing_mut().slider_width = SLIDER_WIDTH;
                    let r = ui.add(
                        egui::Slider::new(&mut gain, OUTPUT_DB)
                            .step_by(0.1)
                            .fixed_decimals(1)
                            .suffix(" dB"),
                    );
                    sliding = r.dragged();
                    slid = r.drag_stopped() || (r.changed() && !r.dragged());
                    if ui.small_button("Reset").clicked() {
                        gain = RESET_GAIN_DB;
                        slid = true;
                    }
                });
            });
            dialog::footer(ui, |ui| {
                close = dialog::main_button(ui, "Close", true);
            });
        });
        if let Some(change) = put {
            self.put_leveler(&id, change);
        }
        if slid {
            self.track_leveler.gain = None;
            if gain != l.output_gain_db {
                self.put_leveler(&id, json!({ "output_gain_db": gain }));
            }
        } else if sliding {
            self.track_leveler.gain = Some((id.clone(), gain));
        }
        if !open || close {
            self.track_leveler = TrackLevelerUi::default();
        }
    }
}
