use crate::gui::dialog;
use crate::gui::isolation::Isolate;
use crate::gui::isolation::heard;
use crate::gui::placing::Overlay;
use crate::gui::placing::target;
use crate::gui::timeline::SpeedDialog;
use crate::gui::timeline::tools::landing;
use crate::gui::workspace::Workspace;
use crate::gui::workspace::dim;
use crate::live::PlayerId;
use eframe::egui;
use eframe::egui::Align;
use eframe::egui::Layout;
use eframe::egui::RichText;
use egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE;
use egui_phosphor::regular::ARROW_DOWN;
use egui_phosphor::regular::ARROW_UP;
use egui_phosphor::regular::TRASH;
use serde_json::Value;
use serde_json::json;
use std::time::Instant;
use vidcut_project::fader::GAIN;
use vidcut_project::fader::PAN;
use vidcut_project::generators::Axis;
use vidcut_project::generators::CENTER;
use vidcut_project::model::Clip;
use vidcut_project::model::ClipResizeFilter;
use vidcut_project::model::ClipScaling;
use vidcut_project::model::CompositeMode;
use vidcut_project::model::DynamicZoom;
use vidcut_project::model::Ease;
use vidcut_project::model::EbuLevel;
use vidcut_project::model::EffectKind;
use vidcut_project::model::Picture;
use vidcut_project::model::PictureTool;
use vidcut_project::model::Project;
use vidcut_project::model::Upscaler;

use super::controls::{
    Act, Chosen, Finding, Held, Inspector, KeyClick, Lists, Recolored, Sound, Tab, Tinted, Wanted,
    audio_group_mark, color_rows, composite, crop, dynamic_zoom, ebu_level_label, ebu_level_of,
    field, field_rest, follow_section, gradient_of, group, key_buttons, keyed_look, label,
    lens_correction, mark, name, scaling, shut_group, transform,
};
use super::effects::{effects, model_needs, speed_section, tab_has, tint_bytes, with_model};
use super::fields::{Direction, Key};

pub(super) fn next_audio_track(
    picked: Option<String>,
    selected: &[String],
    mixer_seen: &mut Vec<String>,
    is_audio: impl Fn(&str) -> bool,
) -> Option<String> {
    if picked.is_none() && *mixer_seen == selected {
        return None;
    }
    let added = picked
        .or_else(|| {
            selected
                .iter()
                .rev()
                .find(|id| !mixer_seen.contains(id))
                .cloned()
        })
        .or_else(|| selected.last().cloned());
    *mixer_seen = selected.to_vec();
    added.filter(|id| is_audio(id))
}

impl Workspace {
    pub(super) fn generator_section(&mut self, ui: &mut egui::Ui, c: &Clip, acts: &mut Vec<Act>) {
        let rows = color_rows(c);
        let gradient = gradient_of(c);
        let level = ebu_level_of(c);
        if rows.is_empty() && gradient.is_none() && level.is_none() {
            return;
        }
        let mut new_level = None;
        let stored_of = |param: &str| rows.iter().find(|r| r.param == param).map(|r| r.stored);
        let mut held = self.inspector.recolored.take().filter(|r| {
            r.clip == c.id
                && stored_of(r.param).is_some_and(|stored| {
                    r.since
                        .is_none_or(|s| landing(r.to, s.elapsed(), r.from, stored).is_some())
                })
        });
        let at = self.snap.timeline.position;
        let inspector = &self.inspector;
        group(
            ui,
            "Generator",
            |_| (),
            |ui| {
                if let Some(now) = level {
                    label(ui, "Level", now != EbuLevel::default());
                    egui::ComboBox::from_id_salt("inspector-ebu-level")
                        .selected_text(ebu_level_label(now))
                        .show_ui(ui, |ui| {
                            for l in EbuLevel::ALL {
                                if ui.selectable_label(l == now, ebu_level_label(l)).clicked()
                                    && l != now
                                {
                                    new_level = Some(l);
                                }
                            }
                        });
                    ui.end_row();
                }
                for axis in [Axis::X, Axis::Y] {
                    let Some(g) = gradient else {
                        break;
                    };
                    let key = Key::Center(axis);
                    let shown = g.center_at(axis, c.content_at(at) as f64);
                    let keys = g.keys(axis);
                    let set = !keys.is_empty() || shown != key.usual();
                    let value = (set, shown, *CENTER.start()..=*CENTER.end());
                    let marks = Some(mark(c, keys, at));
                    field(ui, key, inspector, value, keyed_look(false), marks, acts);
                }
                for row in &rows {
                    let mine = held.as_ref().filter(|r| r.param == row.param);
                    let mut rgb = mine.map_or(row.stored, |r| r.to);
                    label(ui, row.label, rgb != row.usual);
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        held = Some(Recolored {
                            clip: c.id.clone(),
                            param: row.param,
                            from: row.stored,
                            to: rgb,
                            since: None,
                        });
                    }
                    ui.end_row();
                }
            },
        );
        if let Some(r) = held.as_mut().filter(|r| r.since.is_none())
            && !ui.input(|i| i.pointer.any_down())
        {
            let mut params = json!({ "clip": c.id });
            params[r.param] = json!(vidcut_project::model::hex(r.to));
            self.send("generators.set", params);
            r.since = Some(Instant::now());
        }
        self.inspector.recolored = held;
        if let Some(l) = new_level {
            self.send("generators.set", json!({ "clip": c.id, "level": l }));
        }
    }

    pub(super) fn input_lut_section(&mut self, ui: &mut egui::Ui, p: &Project, chosen: &[Chosen]) {
        let mut media: Vec<String> = chosen
            .iter()
            .filter_map(|c| p.clip(&c.id))
            .filter(|c| c.video && !c.media.is_empty())
            .map(|c| c.media.clone())
            .collect();
        media.sort_unstable();
        media.dedup();
        let Some(first) = media.first().and_then(|id| p.media(id)) else {
            return;
        };
        let now = first.input_lut.as_deref();
        let any = media
            .iter()
            .any(|id| p.media(id).is_some_and(|m| m.input_lut.is_some()));
        let mut pick = None;
        let header = |ui: &mut egui::Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(any, egui::Button::new("Reset")).clicked()
            })
            .inner
        };
        let list = &*self.snap.luts;
        let cleared = group(ui, "LUT", header, |ui| {
            label(ui, "Input LUT", any);
            pick = crate::gui::luts::combo(ui, "inspector-input-lut", list, now, 170.0).1;
            ui.end_row();
        });
        if cleared {
            pick = Some(None);
        }
        if let Some(path) = pick {
            let path = path.unwrap_or_default();
            self.send("media.set", json!({ "media": media, "input_lut": path }));
        }
    }

    pub(in crate::gui) fn tracks_running(&self) -> Vec<String> {
        let jobs = self.snap.jobs.iter();
        let tracks = jobs.filter(|j| j.unfinished() && j.kind == "track");
        tracks.map(|j| j.id.clone()).collect()
    }

    pub(in crate::gui) fn stop_tracks(&mut self) {
        for id in self.tracks_running() {
            self.send("jobs.cancel", json!({ "job": id }));
        }
    }

    pub(in crate::gui) fn stop_tracks_window(&mut self, ctx: &egui::Context) {
        let Some(fresh) = self.inspector.stopping.as_mut() else {
            return;
        };
        let fresh = std::mem::replace(fresh, false);
        if self.tracks_running().is_empty() {
            self.inspector.stopping = None;
            return;
        }
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("stop-tracking")).show(ctx, |ui| {
            ui.set_max_width(crate::gui::dialog::WIDTH);
            ui.label(RichText::new("Stop Tracking?").strong());
            crate::gui::dialog::footer(ui, |ui| {
                if crate::gui::dialog::main_button(ui, "Stop", true) {
                    done = Some(true);
                }
                let keep = ui.button("Keep Tracking");
                if fresh {
                    keep.request_focus();
                }
                if keep.clicked() {
                    done = Some(false);
                }
            });
        });
        if done.is_none() && crate::gui::workspace::escape_cancels(ctx, &modal) {
            done = Some(false);
        }
        let Some(stop) = done else {
            return;
        };
        self.inspector.stopping = None;
        if stop {
            self.stop_tracks();
        }
    }

    pub(in crate::gui) fn ask(&mut self, asks: Vec<(&'static str, Value)>, wanted: Wanted) {
        if model_needs(wanted).is_empty() {
            for (method, params) in asks {
                self.send(method, params);
            }
        } else {
            self.inspector.finding = Some(Finding { asks, wanted });
        }
    }

    pub(in crate::gui) fn motion_prompt(&mut self, ctx: &egui::Context) {
        let Some(finding) = self.inspector.finding.clone() else {
            return;
        };
        let needs = model_needs(finding.wanted);
        let download = match needs.is_empty() {
            true => Some(false),
            false => {
                match crate::gui::speech::ask_download(ctx, "motion-download", &needs, "Download") {
                    Some(true) => Some(true),
                    Some(false) => {
                        self.inspector.finding = None;
                        return;
                    }
                    None => None,
                }
            }
        };
        let Some(download) = download else {
            return;
        };
        self.inspector.finding = None;
        for (method, mut params) in finding.asks {
            if download {
                with_model(method, &mut params);
            }
            self.send(method, params);
        }
    }

    pub(super) fn upscale_section(&mut self, ui: &mut egui::Ui, p: &Project, chosen: &[Chosen]) {
        use crate::gui::upscale::{SHARPNESS, UPSCALERS, label_of, unfit, upscaler_text};
        let mut media: Vec<String> = chosen
            .iter()
            .filter_map(|c| p.clip(&c.id))
            .map(|c| c.media.clone())
            .collect();
        media.sort_unstable();
        media.dedup();
        let Some(now) = media.first().and_then(|id| p.media(id)).map(|m| m.upscale) else {
            return;
        };
        let mut put = None;
        let header = |ui: &mut egui::Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(!now.is_off(), egui::Button::new("Reset"))
                    .clicked()
            })
            .inner
        };
        let shown = vidcut_plan::render::upscale_of(now, &p.settings);
        let cleared = group(ui, "Upscale", header, |ui| {
            let on = !now.is_off();
            label(ui, "Upscale", on);
            dialog::switch(ui, |ui| {
                for (value, text) in [(false, "Off"), (true, "On")] {
                    if ui.selectable_label(on == value, text).clicked() && on != value {
                        put = Some(json!({ "upscale": value }));
                    }
                }
            });
            ui.end_row();
            label(ui, "Upscaler", on);
            ui.add_enabled_ui(on, |ui| {
                let project = p.settings.upscaler;
                let text = |u, l| upscaler_text(u, l, project);
                egui::ComboBox::from_id_salt("inspector-upscaler")
                    .selected_text(text(now.upscaler, label_of(UPSCALERS, now.upscaler)))
                    .show_ui(ui, |ui| {
                        for &(upscaler, l) in UPSCALERS {
                            if ui
                                .selectable_label(now.upscaler == upscaler, text(upscaler, l))
                                .clicked()
                            {
                                put = Some(json!({ "upscaler": upscaler }));
                            }
                        }
                    });
            });
            ui.end_row();
            let classic = on && shown.upscaler == Upscaler::Classic;
            let row = |ui: &mut egui::Ui,
                       name: &str,
                       enabled: bool,
                       pick: &mut dyn FnMut(&mut egui::Ui)| {
                label(ui, name, enabled);
                ui.add_enabled_ui(enabled, |ui| dialog::switch(ui, |ui| pick(ui)));
                ui.end_row();
            };
            let files = media.iter().filter_map(|id| p.media(id));
            if let Some(text) = unfit(shown, files, self.timeline_colors()) {
                ui.label("");
                dialog::warn(ui, text);
                ui.end_row();
            }
            row(ui, "Sharpness", classic, &mut |ui| {
                for (sharpness, text) in SHARPNESS {
                    if ui
                        .selectable_label(now.sharpness == sharpness, text)
                        .clicked()
                    {
                        put = Some(json!({ "sharpness": sharpness }));
                    }
                }
            });
        });
        if cleared {
            put = Some(json!({ "upscale": false }));
        }
        if let Some(params) = put {
            self.set_upscale(&media, params);
        }
    }

    pub(super) fn audio_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sounds: &[Sound],
        acts: &mut Vec<Act>,
    ) {
        let count = sounds.len();
        let audio_keys = audio_group_mark(p, self.snap.timeline.position, sounds);
        let volume_pan_set = sounds.iter().any(|s| {
            s.keyed || s.gain != Key::Volume.usual() || s.pan_keyed || s.pan != Key::Pan.usual()
        });
        let header = |ui: &mut egui::Ui| {
            let click = audio_keys
                .as_ref()
                .and_then(|k| key_buttons(ui, k, &Ease::ALL, None));
            let (normalize, cleared) = ui
                .with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let normalize = ui.button("Normalize…").clicked();
                    let cleared = ui
                        .add_enabled(volume_pan_set, egui::Button::new("Reset"))
                        .clicked();
                    if count > 1 {
                        ui.label(dim(format!("{count} clips")));
                    }
                    (normalize, cleared)
                })
                .inner;
            (normalize, cleared, click)
        };
        let mut edit_compressor = false;
        let mut edit_noise = false;
        let mut edit_reverb = false;
        let (normalize, cleared, audio_click) = group(ui, "Audio", header, |ui| {
            let first = &sounds[0];
            let off = count > 1 && sounds.iter().any(|s| s.keyed);
            let set = !off
                && sounds
                    .iter()
                    .any(|s| s.keyed || s.gain != Key::Volume.usual());
            let volume = (set, first.gain, *GAIN.start()..=*GAIN.end());
            let keys = p.clip(&first.id).filter(|_| count == 1).and_then(|c| {
                c.audio
                    .as_ref()
                    .map(|a| mark(c, &a.gain_keys, self.snap.timeline.position))
            });
            field(
                ui,
                Key::Volume,
                &self.inspector,
                volume,
                keyed_look(off),
                keys,
                acts,
            );
            let pan_off = count > 1 && sounds.iter().any(|s| s.pan_keyed);
            let panned = !pan_off
                && sounds
                    .iter()
                    .any(|s| s.pan_keyed || s.pan != Key::Pan.usual());
            let pan = (panned, first.pan, *PAN.start()..=*PAN.end());
            ui.horizontal(|ui| {
                let mut on = first.pan_on;
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::PanOn(on));
                }
                label(ui, Key::Pan.label(), panned);
            });
            let pan_keys = p.clip(&first.id).filter(|_| count == 1).and_then(|c| {
                c.audio
                    .as_ref()
                    .map(|a| mark(c, &a.pan_keys, self.snap.timeline.position))
            });
            field_rest(
                ui,
                Key::Pan,
                &self.inspector,
                pan,
                keyed_look(pan_off),
                pan_keys,
                acts,
            );
            label(ui, "Mute", sounds.iter().any(|s| s.muted));
            let mut on = first.muted;
            if ui.checkbox(&mut on, "").clicked() {
                acts.push(Act::Mute(on));
            }
            ui.end_row();
            let compressor = |id: &str| {
                p.clip(id)
                    .and_then(|c| c.audio.as_ref())
                    .and_then(|a| a.compressor)
            };
            let compressed = sounds
                .iter()
                .any(|s| compressor(&s.id).is_some_and(|c| c.heard()));
            label(ui, "Compressor", compressed);
            ui.horizontal(|ui| {
                let mut on = compressor(&first.id).is_some_and(|c| c.compressor.on);
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::Compress(on));
                }
                edit_compressor = ui.button("Edit…").clicked();
            });
            ui.end_row();
            let denoise = |id: &str| {
                p.clip(id)
                    .and_then(|c| c.audio.as_ref())
                    .and_then(|a| a.noise_reduction)
            };
            let denoised = sounds
                .iter()
                .any(|s| denoise(&s.id).is_some_and(|n| n.heard()));
            label(ui, "Noise Reduction", denoised);
            ui.horizontal(|ui| {
                let mut on = denoise(&first.id).is_some_and(|n| n.on);
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::Denoise(on));
                }
                edit_noise = ui.button("Edit…").clicked();
            });
            ui.end_row();
            let reverb = |id: &str| {
                p.clip(id)
                    .and_then(|c| c.audio.as_ref())
                    .and_then(|a| a.reverb)
            };
            let reverbed = sounds
                .iter()
                .any(|s| reverb(&s.id).is_some_and(|r| r.heard()));
            label(ui, "Reverb", reverbed);
            ui.horizontal(|ui| {
                let mut on = reverb(&first.id).is_some_and(|r| r.on);
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::Reverb(on));
                }
                edit_reverb = ui.button("Edit…").clicked();
            });
            ui.end_row();
            let isolated = sounds.iter().any(|s| heard(p, &s.id).flatten().is_some());
            label(ui, "Voice Isolation", isolated);
            ui.horizontal(|ui| {
                let on = Isolate::Clips(sounds.iter().map(|s| s.id.clone()).collect());
                self.isolation_controls(ui, on, heard(p, &first.id).flatten(), "");
            });
            ui.end_row();
        });
        if cleared {
            acts.push(Act::AudioGroupReset);
        }
        match audio_click {
            Some(KeyClick::Step(dir)) => acts.push(Act::AudioGroupStep(dir)),
            Some(KeyClick::Toggle) => acts.push(Act::AudioGroupKey(None)),
            Some(KeyClick::Ease(e)) => acts.push(Act::AudioGroupKey(Some(e))),
            None => {}
        }
        let first_id = sounds[0].id.clone();
        let clip_plugins: Vec<vidcut_project::model::AudioPlugin> = p
            .clip(&first_id)
            .and_then(|c| c.audio.as_ref())
            .map(|a| a.plugins.clone())
            .unwrap_or_default();
        let plugin_groups = self.plugins_ui.enabled_by_category();
        let mut plugin_req: Option<(&'static str, Value)> = None;
        let mut open_plugin_idx: Option<usize> = None;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Audio Plugins").strong());
            ui.menu_button("Add…", |ui| {
                crate::gui::plugin_window::plugin_category_menu(ui, &plugin_groups, |info| {
                    let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                    plugin_req = Some((
                        "plugins.add",
                        json!({ "clips": ids, "plugin": info.id, "format": info.format }),
                    ));
                });
            });
        });
        let total_plugins = clip_plugins.len();
        for (idx, plug) in clip_plugins.iter().enumerate() {
            ui.horizontal(|ui| {
                let mut on = plug.on;
                if ui.checkbox(&mut on, "").clicked() {
                    plugin_req = Some((
                        "plugins.set",
                        json!({ "clip": first_id, "plugin": idx, "on": on }),
                    ));
                }
                ui.add(egui::Label::new(plug.display_name()).truncate());
                if ui.small_button("Controls").clicked() {
                    open_plugin_idx = Some(idx);
                }
                if idx > 0 && ui.small_button(ARROW_UP).on_hover_text("Move Up").clicked() {
                    plugin_req = Some((
                        "plugins.move",
                        json!({ "clip": first_id, "plugin": idx, "to": idx - 1 }),
                    ));
                }
                if idx + 1 < total_plugins
                    && ui
                        .small_button(ARROW_DOWN)
                        .on_hover_text("Move Down")
                        .clicked()
                {
                    plugin_req = Some((
                        "plugins.move",
                        json!({ "clip": first_id, "plugin": idx, "to": idx + 1 }),
                    ));
                }
                if ui
                    .small_button(ARROW_COUNTER_CLOCKWISE)
                    .on_hover_text("Reset")
                    .clicked()
                {
                    plugin_req =
                        Some(("plugins.reset", json!({ "clip": first_id, "plugin": idx })));
                }
                if ui.small_button(TRASH).on_hover_text("Delete").clicked() {
                    plugin_req =
                        Some(("plugins.remove", json!({ "clip": first_id, "plugin": idx })));
                }
            });
        }
        if let Some((method, params)) = plugin_req {
            self.send(method, params);
        }
        if let Some(idx) = open_plugin_idx {
            let _ = self.open_clip_plugin(&first_id, idx, None);
        }
        if normalize {
            self.open_normalize(sounds.iter().map(|s| s.id.clone()).collect());
        }
        if edit_compressor {
            self.open_compressor(sounds.iter().map(|s| s.id.clone()).collect());
        }
        if edit_noise {
            self.open_noise(sounds.iter().map(|s| s.id.clone()).collect());
        }
        if edit_reverb {
            self.open_reverb(sounds.iter().map(|s| s.id.clone()).collect());
        }
    }

    pub(super) fn show_boxes(&mut self, chosen: &[Chosen]) {
        let boxes = Overlay::Tool(PictureTool::DynamicZoom);
        self.timeline.picture_grab.show(boxes);
        let Some(p) = self.project_shared() else {
            return;
        };
        let at = self.snap.player(PlayerId::Timeline).position;
        let ids: Vec<String> = chosen.iter().map(|c| c.id.clone()).collect();
        if target(&p, &ids, at).is_none()
            && let Some(c) = chosen.first().and_then(|c| p.clip(&c.id))
        {
            self.seek(PlayerId::Timeline, c.start, false);
        }
    }

    pub(super) fn inspect(&mut self, act: Act, lists: Lists<'_>) {
        self.inspect_from(act, lists, false);
    }

    pub(super) fn inspect_from(
        &mut self,
        act: Act,
        (chosen, sounds, paced): Lists<'_>,
        from_tools: bool,
    ) {
        let held_on = |i: &Inspector, owner: egui::Id, f: Key| {
            i.held
                .as_ref()
                .is_some_and(|h| h.field == f && h.owner == owner)
        };
        match act {
            Act::NodeReset | Act::NodeActive | Act::ViewOn(_) | Act::Element(_) => {}
            Act::Denoise(on) => {
                let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                self.send(
                    "clip.set",
                    json!({ "clips": ids, "noise_reduction": { "on": on } }),
                );
            }
            Act::Reverb(on) => {
                let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                self.send("clip.set", json!({ "clips": ids, "reverb": { "on": on } }));
            }
            Act::Compress(on) => {
                let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                self.send(
                    "clip.set",
                    json!({ "clips": ids, "compressor": { "on": on } }),
                );
            }
            Act::Hold(owner, field, value) => {
                self.inspector.held = Some(Held {
                    owner,
                    field,
                    value,
                    from: value,
                    start: chosen.to_vec(),
                    dragging: true,
                    from_tools,
                });
            }
            Act::Drag(owner, field, value) => {
                if let Some(h) = self
                    .inspector
                    .held
                    .as_mut()
                    .filter(|h| h.field == field && h.owner == owner)
                {
                    h.value = match field {
                        Key::Speed => value.max(*SpeedDialog::PERCENT.start()),
                        _ => value,
                    };
                }
            }
            Act::Land(owner, field) => {
                let Some(h) = self
                    .inspector
                    .held
                    .take_if(|h| h.field == field && h.owner == owner && h.dragging)
                else {
                    return;
                };
                if h.value != h.from {
                    self.put(field, h.value, (&h.start, sounds, paced));
                }
            }
            Act::Put(field, value) => {
                if self
                    .inspector
                    .held
                    .as_ref()
                    .is_some_and(|h| h.field == field)
                {
                    self.inspector.held = None;
                }
                self.put(field, value, (chosen, sounds, paced));
            }
            Act::Edit(owner, field, value) => {
                if !held_on(&self.inspector, owner, field) {
                    self.inspector.held = Some(Held {
                        owner,
                        field,
                        value,
                        from: value,
                        start: Vec::new(),
                        dragging: false,
                        from_tools,
                    });
                }
            }
            Act::Release(owner, field) => {
                if self
                    .inspector
                    .held
                    .as_ref()
                    .is_some_and(|h| h.field == field && h.owner == owner && !h.dragging)
                {
                    self.inspector.held = None;
                }
            }
            Act::Direction(to) => self.send_speeds((paced, false), None, |d, _| to.turn(d)),
            Act::SpeedEase(ease) => self.ease_sections(paced, ease),
            Act::Ripple(on) => self.inspector.ripple = Some(on),
            Act::Retime(r) => {
                let ids: Vec<String> = paced.iter().map(|c| c.id.clone()).collect();
                self.set_retime(&ids, r);
            }
            Act::FullSpeed => self.send_speeds((paced, true), None, |d, _| {
                Direction::Forward.turn(d);
                d.set_percent(Key::Speed.usual());
            }),
            Act::Link(on) => self.send_pictures(chosen, |c| {
                let [zx, zy] = c.shown.scale();
                Some(Picture {
                    zoom: (on && zx != zy).then_some([zx, zx]).or(c.shown.zoom),
                    zoom_link: (!on).then_some(false),
                    ..c.shown.clone()
                })
            }),
            Act::Flips([across, down]) => self.send_pictures(chosen, |c| {
                Some(Picture {
                    flip_horizontal: across.unwrap_or(c.shown.flip_horizontal),
                    flip_vertical: down.unwrap_or(c.shown.flip_vertical),
                    ..c.shown.clone()
                })
            }),
            Act::Switch(tool, on) => self.send_pictures(chosen, |c| {
                let mut p = c.shown.clone();
                match tool {
                    PictureTool::Transform => p.transform_off = !on,
                    PictureTool::Crop => p.crop_off = !on,
                    PictureTool::LensCorrection => p.lens_correction_off = !on,
                    PictureTool::DynamicZoom
                    | PictureTool::Composite
                    | PictureTool::Composition
                    | PictureTool::Stabilization => return None,
                }
                Some(p)
            }),
            Act::Zooming(on) => {
                self.send_pictures(chosen, |c| {
                    let z = c.shown.dynamic_zoom;
                    Some(Picture {
                        dynamic_zoom: if on {
                            z.or(Some(DynamicZoom::default()))
                        } else {
                            None
                        },
                        ..c.shown.clone()
                    })
                });
                if on {
                    self.show_boxes(chosen);
                }
            }
            Act::Boxes => {
                if self.timeline.picture_grab.tool == Some(PictureTool::DynamicZoom) {
                    self.timeline.picture_grab.tool = None;
                } else {
                    self.show_boxes(chosen);
                }
            }
            Act::Ease(ease) => self.send_pictures(chosen, |c| {
                let z = c.shown.dynamic_zoom?;
                Some(Picture {
                    dynamic_zoom: Some(DynamicZoom { ease, ..z }),
                    ..c.shown.clone()
                })
            }),
            Act::Mode(mode) => self.send_pictures(chosen, |c| {
                Some(Picture {
                    composite_mode: Some(mode).filter(|m| *m != CompositeMode::Normal),
                    ..c.shown.clone()
                })
            }),
            Act::Scaling(scaling) => self.send_pictures(chosen, |c| {
                Some(Picture {
                    scaling,
                    ..c.shown.clone()
                })
            }),
            Act::ResizeFilter(resize_filter) => self.send_pictures(chosen, |c| {
                Some(Picture {
                    resize_filter,
                    ..c.shown.clone()
                })
            }),
            Act::ResetScaling => self.send_pictures(chosen, |c| {
                Some(Picture {
                    scaling: ClipScaling::Project,
                    resize_filter: ClipResizeFilter::Project,
                    ..c.shown.clone()
                })
            }),
            Act::Follow(follow) => self.send_pictures(chosen, |c| {
                Some(Picture {
                    follow: follow.clone(),
                    ..c.shown.clone()
                })
            }),
            Act::Swap => self.send_pictures(chosen, |c| {
                let z = c.shown.dynamic_zoom?;
                Some(Picture {
                    dynamic_zoom: Some(z.swapped()),
                    ..c.shown.clone()
                })
            }),
            Act::Clear(tool) => self.clear_pictures(chosen, tool),
            Act::AnalyzeLens(ids) => {
                if !ids.is_empty() {
                    let at = self.snap.timeline.position;
                    self.send("picture.analyze_lens", json!({ "clips": ids, "at": at }));
                }
            }
            Act::PanOn(on) => {
                let ids: Vec<&str> = sounds
                    .iter()
                    .filter(|s| s.pan_on != on)
                    .map(|s| s.id.as_str())
                    .collect();
                if !ids.is_empty() {
                    self.send("clip.set", json!({ "clips": ids, "pan_on": on }));
                }
            }
            Act::Mute(on) => {
                let ids: Vec<&str> = sounds
                    .iter()
                    .filter(|s| s.muted != on)
                    .map(|s| s.id.as_str())
                    .collect();
                if !ids.is_empty() {
                    self.send("clip.set", json!({ "clips": ids, "muted": on }));
                }
            }
            Act::Step(key, dir) => self.step_key(key, dir, (chosen, sounds, paced)),
            Act::Toggle(key) => self.toggle_key(key, (chosen, sounds, paced)),
            Act::KeyEase(key, ease) => self.ease_key(key, ease, chosen, sounds),
            Act::ResetChannel(field) => self.reset_channel(field, chosen),
            Act::ResetCenter(axis) => self.reset_center(axis, chosen),
            Act::EffectSet(n, params) => self.send_effect("effects.set", chosen, n, params),
            Act::EffectStep(n, dir) => self.step_effect(n, dir, chosen),
            Act::EffectKey(n, ease) => self.key_effect(n, ease, chosen),
            Act::GroupStep(tool, dir) => self.step_group(tool, dir, chosen),
            Act::GroupKey(tool, ease) => self.key_group(tool, ease, chosen),
            Act::AudioGroupStep(dir) => self.step_audio_group(dir, sounds),
            Act::AudioGroupKey(ease) => self.key_audio_group(ease, sounds),
            Act::AudioGroupReset => self.reset_audio_group(sounds),
            Act::EffectReset(n) => self.send_effect("effects.reset", chosen, n, json!({})),
            Act::EffectRemove(n) => self.send_effect("effects.remove", chosen, n, json!({})),
            Act::EffectMove(n, to) => {
                self.send_effect("effects.move", chosen, n, json!({ "to": to }));
            }
            Act::EffectOpen(n) => {
                let i = &mut self.inspector;
                i.effect_shut = i.effect_picked == Some(n) && !i.effect_shut;
                i.effect_picked = Some(n);
            }
            Act::Tab(tab) => self.inspector.tab = tab,
            Act::Tint(effect, from, to) => {
                if let Some(c) = chosen.first() {
                    self.inspector.tinted = Some(Tinted {
                        clip: c.id.clone(),
                        effect,
                        from,
                        to,
                        since: None,
                    });
                }
            }
            Act::Unkey(key) => {
                let is_pan = key == Key::Pan;
                let keyed: Vec<&str> = sounds
                    .iter()
                    .filter(|s| if is_pan { s.pan_keyed } else { s.keyed })
                    .map(|s| s.id.as_str())
                    .collect();
                if keyed.is_empty() {
                    match key {
                        Key::Pan => self.send_pan(sounds, Key::Pan.usual()),
                        _ => self.send_volume(sounds, Key::Volume.usual()),
                    }
                    return;
                }
                let ids: Vec<&str> = sounds.iter().map(|s| s.id.as_str()).collect();
                let commands = if is_pan {
                    json!([
                        { "method": "keyframes.remove", "params": { "clips": keyed, "param": "pan" } },
                        { "method": "clip.set", "params": { "clips": ids, "pan": 0.0 } },
                    ])
                } else {
                    json!([
                        { "method": "keyframes.remove", "params": { "clips": keyed } },
                        { "method": "clip.set", "params": { "clips": ids, "gain_db": 0.0 } },
                    ])
                };
                self.send("apply", json!({ "commands": commands }));
            }
        }
    }

    pub(super) fn settle_tint(&mut self, chosen: &[Chosen], held: bool) {
        let Some(t) = self.inspector.tinted.as_mut() else {
            return;
        };
        let stored = chosen
            .first()
            .filter(|c| c.id == t.clip)
            .and_then(|c| c.shown.effects.get(t.effect))
            .and_then(|e| match &e.kind {
                EffectKind::Vignette(v) => Some(tint_bytes(v.tint())),
                _ => None,
            });
        let Some(stored) = stored else {
            self.inspector.tinted = None;
            return;
        };
        match t.since {
            Some(since) if landing(t.to, since.elapsed(), t.from, stored).is_none() => {
                self.inspector.tinted = None;
            }
            None if !held => {
                t.since = Some(Instant::now());
                let (n, to) = (t.effect, t.to);
                let color = to.map(|c| f64::from(c) / 255.0);
                self.send_effect("effects.set", chosen, n, json!({ "color": color }));
            }
            _ => {}
        }
    }

    pub(in crate::gui) fn inspector_saw_selection(&mut self) {
        self.inspector.seen = Some(self.inspector_selection());
    }

    pub(in crate::gui) fn inspect_audio_track(
        &mut self,
        id: Option<&str>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let next = match id {
            Some(id) => {
                if self.inspector.pinned.is_some() {
                    return Err("Inspector is pinned to a clip; unpin it first".into());
                }
                let p = self.project_shared().ok_or("Open a project first")?;
                let t = p.track(id).ok_or_else(|| format!("no track {id}"))?;
                if !t.has_sound() {
                    return Err(format!("{id} has no sound"));
                }
                Some(id.to_string())
            }
            None => None,
        };
        self.close_track_form();
        self.inspector.audio_track = next;
        self.inspector.mixer_seen = self.mixer.selected.clone();
        self.mixer.picked_track = None;
        self.show_panel(vidcut_edit::request::GuiPanel::Inspector, ctx);
        Ok(())
    }

    pub(super) fn follow_selection(&mut self) {
        self.prune_pinned();
        let pinned = self.inspector.pinned.is_some();
        let picked = self.mixer.picked_track.take();
        let next = next_audio_track(
            picked,
            &self.mixer.selected,
            &mut self.inspector.mixer_seen,
            |id| {
                self.snap
                    .project()
                    .is_some_and(|p| p.track(id).is_some_and(|t| t.has_sound()))
            },
        );
        if let Some(id) = next
            && !pinned
        {
            self.inspector.audio_track = Some(id);
            self.close_track_form();
        }
        let now = self.inspector_selection();
        if self.inspector.seen.as_ref() == Some(&now) {
            return;
        }
        if !pinned && self.inspector.seen.is_some() && (!now.0.is_empty() || !now.1.is_empty()) {
            self.inspector.audio_track = None;
        }
        let title = self.project_shared().and_then(|p| {
            let is_title = |id: &String| p.clip(id).is_some_and(|c| c.title.is_some());
            let several = now.0.len() > 1 && now.1.is_empty() && now.0.iter().all(is_title);
            now.0
                .iter()
                .find(|id| is_title(id))
                .filter(|_| !several)
                .cloned()
        });
        if let Some(id) = title {
            self.inspect_title(&id, false);
        } else if !pinned && let Some(id) = now.1.first().cloned() {
            self.inspect_cue(&id, false);
        } else {
            self.close_forms();
        }
        self.inspector.seen = Some(now);
    }

    pub(in crate::gui) fn inspector_commits(&self) -> bool {
        self.inspector.commit
    }

    pub(in crate::gui) fn inspector_panel(&mut self, ui: &mut egui::Ui) {
        profiling::function_scope!();
        let focus = ui.ctx().memory(|m| m.focused());
        self.inspector.timeline = self.timeline_colors();
        let i = &mut self.inspector;
        i.moved |= focus != i.focus;
        i.focus = focus;
        i.commit = (focus.is_none() || i.moved) && !ui.input(|i| i.pointer.any_down());
        i.moved &= !i.commit;
        self.follow_selection();
        let chosen = self.chosen();
        let sounds = self.sounds();
        if sounds.iter().all(|s| s.gain == s.stored) {
            self.inspector.gained = None;
        }
        let paced = self.paced();
        if paced.iter().all(|c| c.shown == c.stored) {
            self.inspector.retimed = None;
        }
        let ripple = self.ripple();
        let dropped = self.dropped();
        let gone = |k: Key| match k {
            Key::Picture(_) | Key::Center(_) => chosen.is_empty(),
            Key::Effect(n, ..) => chosen.first().is_none_or(|c| c.shown.effects.len() <= n),
            Key::Node(..) | Key::Part(..) => true,
            Key::Volume | Key::Pan => sounds.is_empty(),
            Key::Speed | Key::Rate | Key::Length => paced.is_empty(),
        };
        if self
            .inspector
            .held
            .as_ref()
            .is_some_and(|h| !h.from_tools && gone(h.field))
        {
            self.inspector.held = None;
        }
        let mut acts = Vec::new();
        self.settle_tabs(&chosen, &sounds);
        let shared = self.project_shared();
        if self.timeline.track_dialog.is_some() || self.inspector.pinned.is_some() {
            self.inspector.audio_track = None;
        }
        if let Some(id) = &self.inspector.audio_track
            && !shared
                .as_ref()
                .is_some_and(|p| p.track(id).is_some_and(|t| t.has_sound()))
        {
            self.inspector.audio_track = None;
        }
        let first = shared.as_ref().and_then(|p| {
            let top = chosen.first().map(|c| &c.id);
            let id = top
                .or(sounds.first().map(|s| &s.id))
                .or(paced.first().map(|c| &c.id))?;
            p.clip(id)
        });
        let clip_audio_track = shared.as_ref().and_then(|p| {
            let id = sounds
                .first()
                .map(|s| s.id.as_str())
                .or_else(|| first.map(|c| c.id.as_str()))?;
            let (ti, _) = p.find_clip(id)?;
            p.tracks
                .at(ti)
                .has_sound()
                .then(|| p.tracks.at(ti).id.clone())
        });
        let audio_tracks: Vec<(String, String)> = shared
            .as_ref()
            .map(|p| {
                p.tracks
                    .iter()
                    .filter(|t| t.has_sound())
                    .map(|t| (t.id.clone(), t.name.clone().unwrap_or_else(|| t.id.clone())))
                    .collect()
            })
            .unwrap_or_default();
        if let (Some(p), Some(tid)) = (&shared, self.inspector.audio_track.clone())
            && let Some(track) = p.track(&tid)
        {
            let mut next_track: Option<Option<String>> = None;
            ui.horizontal(|ui| {
                dialog::switch(ui, |ui| {
                    if ui
                        .add_enabled(first.is_some(), egui::Button::selectable(false, "Clip"))
                        .clicked()
                    {
                        next_track = Some(None);
                    }
                    let _ = ui.add(egui::Button::selectable(true, "Track"));
                });
                let shown_name = track.name.clone().unwrap_or_else(|| track.id.clone());
                egui::ComboBox::from_id_salt("inspector-audio-track-pick")
                    .selected_text(format!("{shown_name} · {}", track.format.title()))
                    .show_ui(ui, |ui| {
                        for (id, label) in &audio_tracks {
                            if ui.selectable_label(*id == tid, label).clicked() && *id != tid {
                                next_track = Some(Some(id.clone()));
                            }
                        }
                    });
            });
            if let Some(target) = next_track {
                self.inspector.audio_track = target;
            }
            egui::ScrollArea::vertical()
                .id_salt("inspector-audio-track")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width() - dialog::scroll_room(ui));
                    self.audio_track_inspector(ui, p, track);
                });
            return;
        }
        let has = |t: Tab| tab_has(t, &chosen, &sounds);
        let tab = Some(self.inspector.tab)
            .filter(|t| has(*t))
            .unwrap_or(Tab::Video);
        if let (Some(p), Some(first)) = (&shared, first) {
            ui.horizontal(|ui| {
                if let Some(tid) = clip_audio_track.as_ref()
                    && self.inspector.pinned.is_none()
                {
                    dialog::switch(ui, |ui| {
                        let _ = ui.add(egui::Button::selectable(true, "Clip"));
                        if ui.add(egui::Button::selectable(false, "Track")).clicked() {
                            self.inspector.audio_track = Some(tid.clone());
                        }
                    });
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let pinned = self.inspector.pinned.is_some();
                    if ui
                        .add(egui::Button::selectable(
                            pinned,
                            egui_phosphor::regular::PUSH_PIN,
                        ))
                        .on_hover_text(if pinned {
                            "Unpin Inspector"
                        } else {
                            "Pin Inspector"
                        })
                        .clicked()
                    {
                        self.send(
                            "gui.inspector.pin",
                            json!({
                                "clip": (!pinned).then_some(first.id.as_str()),
                                "pinned": !pinned,
                            }),
                        );
                    }
                    if chosen.len() > 1 {
                        ui.label(dim(format!("{} clips selected", chosen.len())));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let text = RichText::new(name(p, first)).strong();
                        ui.add(egui::Label::new(text).truncate());
                    });
                });
            });
            if has(Tab::Video) || has(Tab::Audio) {
                ui.horizontal(|ui| {
                    for t in Tab::ALL {
                        let button = egui::Button::selectable(t == tab, t.name());
                        if ui.add_enabled(has(t), button).clicked() {
                            acts.push(Act::Tab(t));
                        }
                    }
                });
            }
        }
        egui::ScrollArea::vertical()
            .id_salt(tab)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width() - dialog::scroll_room(ui));
                let pinned = self.inspector.pinned.is_some();
                let show_title = !pinned
                    || (self.timeline.title_dialog.as_ref())
                        .is_some_and(|d| Some(d.clip()) == self.inspector.pinned.as_deref());
                let titled =
                    show_title && (first.is_none() || tab == Tab::Video) && self.title_form(ui);
                let forms = if pinned {
                    titled
                } else {
                    titled | self.cue_form(ui) | self.track_form(ui) | self.transition_form(ui)
                };
                let (Some(p), Some(first)) = (&shared, first) else {
                    if shared.is_some() && !forms {
                        ui.label(dim("Select a clip or audio track"));
                        if !audio_tracks.is_empty() {
                            ui.add_space(4.0);
                            ui.menu_button("Inspect Audio Track", |ui| {
                                for (id, label) in &audio_tracks {
                                    if ui.button(label).clicked() {
                                        self.inspector.audio_track = Some(id.clone());
                                        ui.close();
                                    }
                                }
                            });
                        }
                    }
                    return;
                };
                if tab == Tab::Video {
                    self.generator_section(ui, first, &mut acts);
                }
                if tab == Tab::Video && !chosen.is_empty() {
                    let boxes = self.timeline.picture_grab.tool == Some(PictureTool::DynamicZoom);
                    let at = self.snap.timeline.position;
                    transform(ui, &self.inspector, p, at, &chosen, &mut acts);
                    follow_section(ui, p, &chosen, &mut acts);
                    let ids: Vec<String> = chosen.iter().map(|c| c.id.clone()).collect();
                    self.reframe_section(ui, p, &ids);
                    let i = &self.inspector;
                    crop(ui, i, p, at, &chosen, &mut acts);
                    dynamic_zoom(ui, i, p, at, &chosen, boxes, &mut acts);
                    composite(ui, i, p, at, &chosen, &mut acts);
                    scaling(ui, &chosen, &mut acts);
                    self.input_lut_section(ui, p, &chosen);
                    self.upscale_section(ui, p, &chosen);
                }
                if tab == Tab::Effects && !chosen.is_empty() {
                    effects(ui, &self.inspector, p, &chosen[0], &mut acts);
                }
                if tab == Tab::Audio && !sounds.is_empty() {
                    self.audio_section(ui, p, &sounds, &mut acts);
                }
                if tab != Tab::Effects && !paced.is_empty() {
                    let state = (&self.inspector, &**p, dropped);
                    let at = self.snap.timeline.position;
                    speed_section(ui, state, (&paced, at), ripple, &mut acts);
                } else if tab == Tab::Video
                    && !crate::gui::keyframe_editor::takes_speed(Some(p), first)
                {
                    shut_group(ui, "Speed");
                }
                if tab == Tab::Video && !chosen.is_empty() {
                    let ids: Vec<String> = chosen.iter().map(|c| c.id.clone()).collect();
                    self.camera_raw_section(ui, p, &ids);
                    self.stabilization_section(ui, p, &ids);
                    let running =
                        (self.snap.jobs.iter()).any(|j| j.unfinished() && j.kind == "lens");
                    let at = self.snap.timeline.position;
                    lens_correction(ui, &self.inspector, p, at, &chosen, running, &mut acts);
                }
                if tab == Tab::Audio && !sounds.is_empty() {
                    let ids: Vec<String> = sounds.iter().map(|s| s.id.clone()).collect();
                    self.equalizer_section(ui, p, &ids);
                    self.leveler_section(ui, p, &ids);
                }
            });
        for act in acts {
            self.inspect(act, (&chosen, &sounds, &paced));
        }
        self.settle_tint(&chosen, ui.input(|i| i.pointer.any_down()));
        self.sync_picture_preview();
    }

    pub(super) fn camera_raw_section(&mut self, ui: &mut egui::Ui, p: &Project, ids: &[String]) {
        let Some(id) = ids.first() else {
            return;
        };
        let Some(clip) = p.clip(id) else {
            return;
        };
        let Some(info) = p
            .media(&clip.media)
            .and_then(|m| m.info.video.as_ref())
            .and_then(|v| v.raw.as_ref())
        else {
            return;
        };
        let mut action = crate::gui::camera_raw::ClipRawAction::default();
        egui::CollapsingHeader::new("Camera Raw")
            .default_open(true)
            .show(ui, |ui| {
                action = crate::gui::camera_raw::clip_controls(
                    ui,
                    "inspector-raw",
                    &p.settings.camera_raw,
                    clip.camera_raw.as_ref(),
                    info,
                    true,
                );
            });
        if action.reset {
            self.send("raw.reset", json!({ "clips": ids }));
        } else if let Some(raw) = action.changed {
            let mut params = serde_json::to_value(&raw).unwrap_or_else(|_| json!({}));
            if let Some(obj) = params.as_object_mut() {
                obj.insert("clips".into(), json!(ids));
            }
            self.send("raw.set", params);
        }
        if action.save_sidecar {
            self.send("raw.sidecar", json!({ "clip": id, "action": "save" }));
        }
        if action.reload_sidecar {
            self.send("raw.sidecar", json!({ "clip": id, "action": "reload" }));
        }
    }
}
