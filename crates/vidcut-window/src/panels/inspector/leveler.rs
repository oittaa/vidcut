use eframe::egui::{self, Align, Layout, RichText};
use vidcut_commands::{ClipRef, ClipSet, EditCommand, OneOrMany, Request};
use vidcut_project::leveler::{OUTPUT_DB, PRESETS, label as preset_label};
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, DialogueLeveler, Project};
use vidcut_project::sound_sets::DialogueLevelerSet;

use crate::controls::number::Number;
use crate::frame::workspace::{Workspace, dim};
use crate::panels::inspector::{label, reset, switched_group};

const NAME: &str = "Dialogue Leveler";
const RESET_GAIN_DB: f64 = 2.0;

#[derive(Debug, Clone)]
pub(super) struct GainDrag {
    clips: Vec<ClipId>,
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

fn reset_targets(p: &Project, sheet_id: &SheetId, clips: &[ClipId]) -> Vec<ClipId> {
    clips
        .iter()
        .copied()
        .filter(|&id| {
            p.clip(sheet_id, id)
                .and_then(|c| c.clip.audio.as_ref())
                .is_some_and(|a| a.dialogue_leveler.is_some())
        })
        .collect()
}

fn rows(
    ui: &mut egui::Ui,
    l: DialogueLeveler,
    clips: &[ClipId],
    drag: &mut Option<GainDrag>,
) -> Option<DialogueLevelerSet> {
    let mut put = None;
    label(ui, "Mode", false);
    egui::ComboBox::from_id_salt("inspector-leveler-mode")
        .selected_text(preset_label(l.preset))
        .show_ui(ui, |ui| {
            for preset in PRESETS {
                let picked = ui.selectable_label(l.preset == preset, preset_label(preset));
                if picked.clicked() && l.preset != preset {
                    put = Some(DialogueLevelerSet {
                        preset: Some(preset),
                        ..DialogueLevelerSet::default()
                    });
                }
            }
        });
    ui.end_row();
    let set_loud: fn(&mut DialogueLevelerSet, bool) = |s, v| s.reduce_loud = Some(v);
    let set_soft: fn(&mut DialogueLevelerSet, bool) = |s, v| s.lift_soft = Some(v);
    let set_bg: fn(&mut DialogueLevelerSet, bool) = |s, v| s.background_reduction = Some(v);
    for (name, setter, now) in [
        ("Reduce Loud Dialogue", set_loud, l.reduce_loud),
        ("Lift Soft Dialogue", set_soft, l.lift_soft),
        ("Reduce Background", set_bg, l.background_reduction),
    ] {
        label(ui, name, false);
        let mut on = now;
        if ui.checkbox(&mut on, "").clicked() {
            let mut s = DialogueLevelerSet::default();
            setter(&mut s, on);
            put = Some(s);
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
        Number::new(&mut value)
            .update_while_editing(false)
            .range(OUTPUT_DB)
            .speed(0.1)
            .fixed_decimals(1)
            .suffix(" dB"),
    );
    if l.reduce_loud && reset(ui, l.output_gain_db != RESET_GAIN_DB) {
        *drag = None;
        put = Some(DialogueLevelerSet {
            output_gain_db: Some(RESET_GAIN_DB),
            ..DialogueLevelerSet::default()
        });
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
        put = Some(DialogueLevelerSet {
            output_gain_db: Some(d.value),
            ..DialogueLevelerSet::default()
        });
    }
    ui.end_row();
    put
}

impl Workspace {
    pub(super) fn leveler_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        clips: &[ClipId],
    ) {
        let shown = clips
            .first()
            .and_then(|&id| p.clip(sheet_id, id))
            .and_then(|c| c.clip.audio.as_ref())
            .and_then(|a| a.dialogue_leveler)
            .filter(|l| l.on);
        let reset_ids = reset_targets(p, sheet_id, clips);
        let changed = !reset_ids.is_empty();
        let count = clips.len();
        let on_set = |on| DialogueLevelerSet {
            on: Some(on),
            ..DialogueLevelerSet::default()
        };
        let (cleared, put) = match shown {
            Some(l) => {
                let drag = &mut self.inspector.leveler;
                let mut put = None;
                let (flipped, cleared) =
                    switched_group(ui, NAME, Some(true), header(count, changed), |ui| {
                        put = rows(ui, l, clips, drag);
                    });
                (cleared, flipped.map(on_set).or(put))
            }
            None => {
                let (flipped, cleared) = switched_off(ui, count, changed);
                (cleared, flipped.then(|| on_set(true)))
            }
        };
        if cleared {
            self.inspector.leveler = None;
            let mut cmd = ClipSet::new(OneOrMany::Many(
                reset_ids.into_iter().map(ClipRef::Id).collect(),
            ));
            cmd.dialogue_leveler = Some(None);
            self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
        } else if let Some(change) = put {
            let mut cmd = ClipSet::new(OneOrMany::Many(
                clips.iter().copied().map(ClipRef::Id).collect(),
            ));
            cmd.dialogue_leveler = Some(Some(change));
            self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use vidcut_project::leveler::switched_on;
    use vidcut_project::model::{ClipAudio, Settings, Track, TrackKind};

    #[test]
    fn reset_targets_selects_only_clips_with_stored_dialogue_leveler() {
        let mut p = Project::new(Settings::default());
        let id = p.alloc_track_id();
        let mut a1 = Track::new(id, TrackKind::Audio);
        let make = |id: ClipId, l: Option<DialogueLeveler>| {
            let mut c: vidcut_project::model::Timed = serde_json::from_value(json!({
                "id": id, "media": "m1", "start": 0, "duration": 30,
                "source_in": 0, "video": false, "enabled": true
            }))
            .expect("clip");
            c.audio = Some(ClipAudio {
                dialogue_leveler: l,
                ..ClipAudio::of(0)
            });
            c
        };
        let off = DialogueLeveler {
            on: false,
            ..switched_on()
        };
        let (c1, c2, c3) = (p.alloc_clip_id(), p.alloc_clip_id(), p.alloc_clip_id());
        a1.clips = vec![
            make(c1, None),
            make(c2, Some(off)),
            make(c3, Some(switched_on())),
        ]
        .into();
        p.tracks_mut(&p.open_sheet()).push(a1);
        let got = reset_targets(&p, &p.open_sheet(), &[c1, c2, c3]);
        assert_eq!(got, vec![c2, c3]);
    }
}
