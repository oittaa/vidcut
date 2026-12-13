use eframe::egui::{self, Align, Layout, RichText};
use serde_json::{Value, json};
use vidcut_core::leveler::{OUTPUT_DB, PRESETS, label as preset_label};
use vidcut_core::model::{DialogueLeveler, Project};

use super::inspector::{label, reset, switched_group};
use super::workspace::{Workspace, dim};

const NAME: &str = "Dialogue Leveler";
const RESET_GAIN_DB: f64 = 2.0;

#[derive(Debug, Clone)]
pub struct GainDrag {
    clips: Vec<String>,
    value: f64,
}

fn header(count: usize, changed: bool) -> impl FnOnce(&mut egui::Ui) -> bool {
    move |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let clicked = ui
                .add_enabled(changed, egui::Button::new("Reset"))
                .clicked();
            if count > 1 {
                ui.label(dim(format!("{count} clips")));
            }
            clicked
        })
        .inner
    }
}

fn switched_off(ui: &mut egui::Ui, count: usize, changed: bool) -> (bool, bool) {
    ui.horizontal(|ui| {
        ui.add_space(ui.spacing().indent);
        let mut on = false;
        let flipped = ui.checkbox(&mut on, "").clicked();
        ui.label(RichText::new(NAME).strong());
        let cleared = header(count, changed)(ui);
        (flipped, cleared)
    })
    .inner
}

fn reset_targets(p: &Project, clips: &[String]) -> Vec<String> {
    clips
        .iter()
        .filter(|id| {
            p.clip(id)
                .and_then(|c| c.audio.as_ref())
                .is_some_and(|a| a.dialogue_leveler.is_some())
        })
        .cloned()
        .collect()
}

fn rows(
    ui: &mut egui::Ui,
    l: DialogueLeveler,
    clips: &[String],
    drag: &mut Option<GainDrag>,
) -> Option<Value> {
    let mut put = None;
    label(ui, "Mode", false);
    egui::ComboBox::from_id_salt("inspector-leveler-mode")
        .selected_text(preset_label(l.preset))
        .show_ui(ui, |ui| {
            for preset in PRESETS {
                let picked = ui.selectable_label(l.preset == preset, preset_label(preset));
                if picked.clicked() && l.preset != preset {
                    put = Some(json!({ "preset": preset }));
                }
            }
        });
    ui.end_row();
    for (name, key, now) in [
        ("Reduce Loud Dialogue", "reduce_loud", l.reduce_loud),
        ("Lift Soft Dialogue", "lift_soft", l.lift_soft),
        (
            "Reduce Background",
            "background_reduction",
            l.background_reduction,
        ),
    ] {
        label(ui, name, false);
        let mut on = now;
        if ui.checkbox(&mut on, "").clicked() {
            put = Some(json!({ key: on }));
        }
        ui.end_row();
    }
    label(ui, "Output Gain", false);
    let mut value = match drag {
        Some(d) if d.clips == clips => d.value,
        _ => l.output_gain_db,
    };
    let r = ui.add_enabled(
        l.reduce_loud,
        egui::DragValue::new(&mut value)
            .update_while_editing(false)
            .range(OUTPUT_DB)
            .speed(0.1)
            .fixed_decimals(1)
            .suffix(" dB"),
    );
    if l.reduce_loud && reset(ui, l.output_gain_db != RESET_GAIN_DB) {
        *drag = None;
        put = Some(json!({ "output_gain_db": RESET_GAIN_DB }));
    }
    if r.changed() {
        *drag = Some(GainDrag {
            clips: clips.to_vec(),
            value,
        });
    }
    if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged()))
        && let Some(d) = drag.take()
        && d.value != l.output_gain_db
    {
        put = Some(json!({ "output_gain_db": d.value }));
    }
    ui.end_row();
    put
}

impl Workspace {
    pub(super) fn leveler_section(&mut self, ui: &mut egui::Ui, p: &Project, clips: &[String]) {
        let shown = clips
            .first()
            .and_then(|id| p.clip(id))
            .and_then(|c| c.audio.as_ref())
            .and_then(|a| a.dialogue_leveler)
            .filter(|l| l.on);
        let reset_ids = reset_targets(p, clips);
        let changed = !reset_ids.is_empty();
        let count = clips.len();
        let (cleared, put) = match shown {
            Some(l) => {
                let drag = &mut self.timeline.leveler;
                let mut put = None;
                let (flipped, cleared) =
                    switched_group(ui, NAME, Some(true), header(count, changed), |ui| {
                        put = rows(ui, l, clips, drag);
                    });
                (cleared, flipped.map(|on| json!({ "on": on })).or(put))
            }
            None => {
                let (flipped, cleared) = switched_off(ui, count, changed);
                (cleared, flipped.then(|| json!({ "on": true })))
            }
        };
        if cleared {
            self.timeline.leveler = None;
            self.send(
                "clip.set",
                json!({ "clips": reset_ids, "dialogue_leveler": null }),
            );
        } else if let Some(change) = put {
            self.send(
                "clip.set",
                json!({ "clips": clips, "dialogue_leveler": change }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_core::leveler::switched_on;
    use vidcut_core::model::{Clip, ClipAudio, Settings, Track, TrackKind};

    #[test]
    fn reset_targets_selects_only_clips_with_stored_dialogue_leveler() {
        let mut p = Project::new(Settings::default());
        let mut a1 = Track::new("A1", TrackKind::Audio);
        let make = |id: &str, l: Option<DialogueLeveler>| {
            let mut c: Clip = serde_json::from_value(json!({
                "id": id, "media": "m1", "start": 0, "duration": 30,
                "source_in": 0, "video": false, "enabled": true
            }))
            .expect("clip");
            c.audio = Some(
                ClipAudio {
                    dialogue_leveler: l,
                    ..ClipAudio::of(0)
                }
                .into(),
            );
            c
        };
        let off = DialogueLeveler {
            on: false,
            ..switched_on()
        };
        a1.clips = vec![
            make("c1", None),
            make("c2", Some(off)),
            make("c3", Some(switched_on())),
        ]
        .into();
        p.tracks.push(a1);
        let got = reset_targets(&p, &["c1".into(), "c2".into(), "c3".into()]);
        assert_eq!(got, vec!["c2".to_string(), "c3".to_string()]);
    }
}
