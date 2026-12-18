use crate::bridge;
use crate::bridge::Model;
use crate::bridge::PlayerId;
use crate::dialog;
use crate::inspector::isolation::{Isolate, heard};
use crate::timeline::SpeedDialog;
use crate::timeline::tools::landing;
use crate::viewer::placing::{Overlay, target};
use crate::workspace::{Workspace, dim};
use eframe::egui;
use eframe::egui::{Align, Layout, RichText};
use egui_phosphor::regular::{ARROW_COUNTER_CLOCKWISE, ARROW_DOWN, ARROW_UP, TRASH};
use serde_json::Value;
use std::time::Instant;
use vidcut_commands::{
    ClipRef, ClipSet, EditCommand, EffectChange, ExportCommand, GeneratorSettings, GuiPanel,
    HolderRef, KeyframesPick, MediaCommand, MediaSet, OneOrMany, PictureCommand, PluginsAdd,
    Request, SidecarAction, WindowCommand,
};
use vidcut_project::fader::{GAIN, PAN};
use vidcut_project::generators::{Axis, CENTER};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    Clip, ClipId, ClipResizeFilter, ClipScaling, CompositeMode, DynamicZoom, Ease, EbuLevel,
    EffectKind, KeyParam, MediaId, Picture, PictureTool, Project, Timed, TrackId, Upscaler,
};
use vidcut_project::sound_sets::{AudioPluginSet, CompressorSet, NoiseReductionSet, ReverbSet};
use vidcut_project::time::TimeSpec;

use super::controls::{
    Act, Chosen, Finding, FindingAsk, GeneratorColor, Held, Inspector, KeyClick, Lists, Recolored,
    Sound, Tab, Tinted, audio_group_mark, color_rows, composite, crop, dynamic_zoom,
    ebu_level_label, ebu_level_of, field, field_rest, follow_section, gradient_of, group,
    key_buttons, keyed_look, label, lens_correction, mark, name, scaling, shut_group, transform,
};
use super::effects::{effects, speed_section, tab_has, tint_bytes};
use super::fields::{Direction, Key};

pub(super) fn next_audio_track(
    picked: Option<TrackId>,
    selected: &[vidcut_project::model::Strip],
    mixer_seen: &mut Vec<vidcut_project::model::Strip>,
    is_audio: impl Fn(TrackId) -> bool,
) -> Option<TrackId> {
    if picked.is_none() && *mixer_seen == selected {
        return None;
    }
    let track_id = |strip: &vidcut_project::model::Strip| strip.track();
    let added = picked
        .or_else(|| {
            selected
                .iter()
                .rev()
                .find(|id| !mixer_seen.contains(id))
                .and_then(track_id)
        })
        .or_else(|| selected.last().and_then(track_id));
    *mixer_seen = selected.to_vec();
    added.filter(|&id| is_audio(id))
}

impl Workspace {
    pub(super) fn generator_section(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        c: Timed<&Clip>,
        acts: &mut Vec<Act>,
    ) {
        let rows = color_rows(&c);
        let gradient = gradient_of(&c);
        let level = ebu_level_of(&c);
        if rows.is_empty() && gradient.is_none() && level.is_none() {
            return;
        }
        let mut new_level = None;
        let stored_of =
            |param: GeneratorColor| rows.iter().find(|r| r.param == param).map(|r| r.stored);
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
                    field(
                        sheet_id,
                        ui,
                        key,
                        inspector,
                        value,
                        keyed_look(false),
                        marks,
                        acts,
                    );
                }
                for row in &rows {
                    let mine = held.as_ref().filter(|r| r.param == row.param);
                    let mut rgb = mine.map_or(row.stored, |r| r.to);
                    label(ui, row.label, rgb != row.usual);
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        held = Some(Recolored {
                            clip: c.id,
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
            let hex = vidcut_project::model::hex(r.to);
            let mut settings = GeneratorSettings::default();
            match r.param {
                GeneratorColor::Color => settings.color = Some(hex),
                GeneratorColor::UpperLeft => settings.upper_left = Some(hex),
                GeneratorColor::UpperRight => settings.upper_right = Some(hex),
                GeneratorColor::LowerLeft => settings.lower_left = Some(hex),
                GeneratorColor::LowerRight => settings.lower_right = Some(hex),
            }
            self.send_request(Request::Picture(PictureCommand::GeneratorsSet {
                clip: ClipRef::Id(c.id),
                settings,
                at: None,
            }));
            r.since = Some(Instant::now());
        }
        self.inspector.recolored = held;
        if let Some(l) = new_level {
            self.send_request(Request::Picture(PictureCommand::GeneratorsSet {
                clip: ClipRef::Id(c.id),
                settings: GeneratorSettings {
                    level: Some(l),
                    ..GeneratorSettings::default()
                },
                at: None,
            }));
        }
    }

    pub(super) fn input_lut_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        chosen: &[Chosen],
    ) {
        let mut media: Vec<MediaId> = chosen
            .iter()
            .filter_map(|c| p.clip(sheet_id, c.id))
            .filter(|c| c.video)
            .filter_map(|c| c.media())
            .collect();
        media.sort_unstable();
        media.dedup();
        let Some(first) = media.first().and_then(|&id| p.media(id)) else {
            return;
        };
        let now = first.input_lut.as_deref();
        let any = media
            .iter()
            .any(|&id| p.media(id).is_some_and(|m| m.input_lut.is_some()));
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
            pick = crate::library::luts::combo(ui, "inspector-input-lut", list, now, 170.0).1;
            ui.end_row();
        });
        if cleared {
            pick = Some(None);
        }
        if let Some(path) = pick {
            let mut set = MediaSet::new(OneOrMany::Many(media));
            set.input_lut = Some(path.unwrap_or_default());
            self.send_request(Request::Media(MediaCommand::MediaSet(set)));
        }
    }

    pub(crate) fn tracks_running(&self) -> Vec<String> {
        let jobs = self.snap.jobs.iter();
        let tracks = jobs.filter(|j| j.unfinished() && j.kind == "track");
        tracks.map(|j| j.id.clone()).collect()
    }

    pub(crate) fn stop_tracks(&mut self) {
        for id in self.tracks_running() {
            self.send_request(Request::Export(ExportCommand::JobsCancel { job: id }));
        }
    }

    pub(crate) fn stop_tracks_window(&mut self, ctx: &egui::Context) {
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
            ui.set_max_width(crate::dialog::WIDTH);
            ui.label(RichText::new("Stop Tracking?").strong());
            crate::dialog::footer(ui, |ui| {
                if crate::dialog::main_button(ui, "Stop", true) {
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
        if done.is_none() && crate::workspace::escape_cancels(ctx, &modal) {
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

    pub(crate) fn ask(&mut self, asks: Vec<(&'static str, Value)>, wanted: Model) {
        if bridge::ask().missing(wanted).is_empty() {
            for (method, params) in asks {
                self.send(method, params);
            }
        } else {
            let asks = asks
                .into_iter()
                .map(|(m, p)| FindingAsk::Json(m, p))
                .collect();
            self.inspector.finding = Some(Finding { asks, wanted });
        }
    }

    pub(crate) fn ask_request(&mut self, asks: Vec<vidcut_commands::Request>, wanted: Model) {
        if bridge::ask().missing(wanted).is_empty() {
            for request in asks {
                self.send_request(request);
            }
        } else {
            let asks = asks
                .into_iter()
                .map(|r| FindingAsk::Request(Box::new(r)))
                .collect();
            self.inspector.finding = Some(Finding { asks, wanted });
        }
    }

    pub(crate) fn motion_prompt(&mut self, ctx: &egui::Context) {
        let Some(finding) = self.inspector.finding.clone() else {
            return;
        };
        let needs = bridge::ask().missing(finding.wanted);
        let download = match needs.is_empty() {
            true => Some(false),
            false => {
                match crate::text::speech::ask_download(ctx, "motion-download", &needs, "Download")
                {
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
        for ask in finding.asks {
            match ask {
                FindingAsk::Request(mut request) => {
                    if download {
                        crate::inspector::upscale::with_download_request(&mut request);
                    }
                    self.send_request(*request);
                }
                FindingAsk::Json(method, mut params) => {
                    if download
                        && matches!(
                            method,
                            "motion.find"
                                | "motion.track"
                                | "edit.close_up"
                                | "picture.reframe"
                                | "multicam.smart_switch"
                                | "grade.mask.click"
                                | "grade.mask.set"
                                | "grade.mask.clear"
                                | "grade.mask.track"
                        )
                    {
                        params["download"] = Value::Bool(true);
                    }
                    self.send(method, params);
                }
            }
        }
    }

    pub(super) fn upscale_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        chosen: &[Chosen],
    ) {
        use crate::inspector::upscale::{SHARPNESS, UPSCALERS, label_of, unfit, upscaler_text};
        let Some(mut media) = chosen
            .iter()
            .filter_map(|c| p.clip(sheet_id, c.id))
            .map(|c| c.media())
            .collect::<Option<Vec<MediaId>>>()
        else {
            return;
        };
        media.sort_unstable();
        media.dedup();
        let Some(now) = media.first().and_then(|&id| p.media(id)).map(|m| m.upscale) else {
            return;
        };
        let mut put: Option<MediaSet> = None;
        let header = |ui: &mut egui::Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(!now.is_off(), egui::Button::new("Reset"))
                    .clicked()
            })
            .inner
        };
        let shown = vidcut_project::model::upscale_of(now, &p.settings);
        let cleared = group(ui, "Upscale", header, |ui| {
            let on = !now.is_off();
            label(ui, "Upscale", on);
            dialog::switch(ui, |ui| {
                for (value, text) in [(false, "Off"), (true, "On")] {
                    if ui.selectable_label(on == value, text).clicked() && on != value {
                        let mut s = MediaSet::new(OneOrMany::Many(Vec::new()));
                        s.upscale = Some(value);
                        put = Some(s);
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
                                let mut s = MediaSet::new(OneOrMany::Many(Vec::new()));
                                s.upscaler = Some(upscaler);
                                put = Some(s);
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
            let files = media.iter().filter_map(|&id| p.media(id));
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
                        let mut s = MediaSet::new(OneOrMany::Many(Vec::new()));
                        s.sharpness = Some(sharpness);
                        put = Some(s);
                    }
                }
            });
        });
        if cleared {
            let mut s = MediaSet::new(OneOrMany::Many(Vec::new()));
            s.upscale = Some(false);
            put = Some(s);
        }
        if let Some(set) = put {
            self.set_upscale_request(sheet_id, &media, set);
        }
    }

    pub(super) fn audio_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        sounds: &[Sound],
        acts: &mut Vec<Act>,
    ) {
        let count = sounds.len();
        let audio_keys = audio_group_mark(p, sheet_id, self.snap.timeline.position, sounds);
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
            let keys = p
                .clip(sheet_id, first.id)
                .filter(|_| count == 1)
                .and_then(|c| {
                    c.audio
                        .as_ref()
                        .map(|a| mark(c, &a.gain_keys, self.snap.timeline.position))
                });
            field(
                sheet_id,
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
            let pan_keys = p
                .clip(sheet_id, first.id)
                .filter(|_| count == 1)
                .and_then(|c| {
                    c.audio
                        .as_ref()
                        .map(|a| mark(c, &a.pan_keys, self.snap.timeline.position))
                });
            field_rest(
                sheet_id,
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
            let compressor = |id: ClipId| {
                p.clip(sheet_id, id)
                    .and_then(|c| c.clip.audio.as_ref())
                    .and_then(|a| a.compressor)
            };
            let compressed = sounds
                .iter()
                .any(|s| compressor(s.id).is_some_and(|c| c.heard()));
            label(ui, "Compressor", compressed);
            ui.horizontal(|ui| {
                let mut on = compressor(first.id).is_some_and(|c| c.compressor.on);
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::Compress(on));
                }
                edit_compressor = ui.button("Edit…").clicked();
            });
            ui.end_row();
            let denoise = |id: ClipId| {
                p.clip(sheet_id, id)
                    .and_then(|c| c.clip.audio.as_ref())
                    .and_then(|a| a.noise_reduction)
            };
            let denoised = sounds
                .iter()
                .any(|s| denoise(s.id).is_some_and(|n| n.heard()));
            label(ui, "Noise Reduction", denoised);
            ui.horizontal(|ui| {
                let mut on = denoise(first.id).is_some_and(|n| n.on);
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::Denoise(on));
                }
                edit_noise = ui.button("Edit…").clicked();
            });
            ui.end_row();
            let reverb = |id: ClipId| {
                p.clip(sheet_id, id)
                    .and_then(|c| c.clip.audio.as_ref())
                    .and_then(|a| a.reverb)
            };
            let reverbed = sounds
                .iter()
                .any(|s| reverb(s.id).is_some_and(|r| r.heard()));
            label(ui, "Reverb", reverbed);
            ui.horizontal(|ui| {
                let mut on = reverb(first.id).is_some_and(|r| r.on);
                if ui.checkbox(&mut on, "").clicked() {
                    acts.push(Act::Reverb(on));
                }
                edit_reverb = ui.button("Edit…").clicked();
            });
            ui.end_row();
            let isolated = sounds
                .iter()
                .any(|s| heard(p, sheet_id, s.id).flatten().is_some());
            label(ui, "Voice Isolation", isolated);
            ui.horizontal(|ui| {
                let on = Isolate::Clips(sounds.iter().map(|s| s.id).collect());
                self.isolation_controls(
                    sheet_id,
                    ui,
                    on,
                    heard(p, sheet_id, first.id).flatten(),
                    "",
                );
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
        let first_id = sounds[0].id;
        let clip_plugins: Vec<vidcut_project::model::AudioPlugin> = p
            .clip(sheet_id, first_id)
            .and_then(|c| c.clip.audio.as_ref())
            .map(|a| a.plugins.clone())
            .unwrap_or_default();
        let plugin_groups = self.sound.plugins_by_category();
        let mut plugin_req: Option<Request> = None;
        let mut open_plugin_idx: Option<usize> = None;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Audio Plugins").strong());
            ui.menu_button("Add…", |ui| {
                crate::sound::plugin_window::plugin_category_menu(ui, &plugin_groups, |info| {
                    let ids: Vec<ClipRef> = sounds.iter().map(|s| ClipRef::Id(s.id)).collect();
                    let mut cmd = PluginsAdd::new(OneOrMany::Many(ids), info.id.clone());
                    cmd.format = Some(info.format);
                    plugin_req = Some(Request::Picture(PictureCommand::PluginsAdd(cmd)));
                });
            });
        });
        let total_plugins = clip_plugins.len();
        for (idx, plug) in clip_plugins.iter().enumerate() {
            ui.horizontal(|ui| {
                let mut on = plug.on;
                if ui.checkbox(&mut on, "").clicked() {
                    plugin_req = Some(Request::Picture(PictureCommand::PluginsSet {
                        clip: ClipRef::Id(first_id),
                        plugin: idx,
                        change: Box::new(AudioPluginSet {
                            on: Some(on),
                            ..AudioPluginSet::default()
                        }),
                    }));
                }
                ui.add(egui::Label::new(plug.display_name()).truncate());
                if ui.small_button("Controls").clicked() {
                    open_plugin_idx = Some(idx);
                }
                if idx > 0 && ui.small_button(ARROW_UP).on_hover_text("Move Up").clicked() {
                    plugin_req = Some(Request::Picture(PictureCommand::PluginsMove {
                        clip: ClipRef::Id(first_id),
                        plugin: idx,
                        to: idx - 1,
                    }));
                }
                if idx + 1 < total_plugins
                    && ui
                        .small_button(ARROW_DOWN)
                        .on_hover_text("Move Down")
                        .clicked()
                {
                    plugin_req = Some(Request::Picture(PictureCommand::PluginsMove {
                        clip: ClipRef::Id(first_id),
                        plugin: idx,
                        to: idx + 1,
                    }));
                }
                if ui
                    .small_button(ARROW_COUNTER_CLOCKWISE)
                    .on_hover_text("Reset")
                    .clicked()
                {
                    plugin_req = Some(Request::Picture(PictureCommand::PluginsReset {
                        clip: ClipRef::Id(first_id),
                        plugin: idx,
                    }));
                }
                if ui.small_button(TRASH).on_hover_text("Delete").clicked() {
                    plugin_req = Some(Request::Picture(PictureCommand::PluginsRemove {
                        clip: ClipRef::Id(first_id),
                        plugin: idx,
                    }));
                }
            });
        }
        if let Some(req) = plugin_req {
            self.send_request(req);
        }
        if let Some(idx) = open_plugin_idx {
            let _ = self.open_clip_plugin(first_id, idx, None);
        }
        if normalize {
            self.timeline
                .open_normalize(sounds.iter().map(|s| s.id).collect());
        }
        if edit_compressor {
            self.open_compressor(sheet_id, sounds.iter().map(|s| s.id).collect());
        }
        if edit_noise {
            self.open_noise(sheet_id, sounds.iter().map(|s| s.id).collect());
        }
        if edit_reverb {
            self.open_reverb(sheet_id, sounds.iter().map(|s| s.id).collect());
        }
    }

    pub(super) fn show_boxes(&mut self, sheet_id: &SheetId, chosen: &[Chosen]) {
        let boxes = Overlay::Tool(PictureTool::DynamicZoom);
        self.viewer.show_tool(boxes);
        let Some(p) = self.project_shared() else {
            return;
        };
        let at = self.snap.player(PlayerId::Timeline).position;
        let ids: Vec<ClipId> = chosen.iter().map(|c| c.id).collect();
        if target(&p, sheet_id, &ids, at).is_none()
            && let Some(c) = chosen.first().and_then(|c| p.clip(sheet_id, c.id))
        {
            self.seek(PlayerId::Timeline, c.start, false);
        }
    }

    pub(super) fn inspect(&mut self, sheet_id: &SheetId, act: Act, lists: Lists<'_>) {
        self.inspect_from(sheet_id, act, lists, false);
    }

    pub(super) fn inspect_from(
        &mut self,
        sheet_id: &SheetId,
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
            Act::NodeReset
            | Act::NodeSet(..)
            | Act::NodeActive
            | Act::ViewOn(_)
            | Act::Element(_) => {}
            Act::Denoise(on) => {
                let clips = OneOrMany::Many(sounds.iter().map(|s| ClipRef::Id(s.id)).collect());
                let mut cmd = ClipSet::new(clips);
                cmd.noise_reduction = Some(Some(NoiseReductionSet {
                    on: Some(on),
                    ..NoiseReductionSet::default()
                }));
                self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
            }
            Act::Reverb(on) => {
                let clips = OneOrMany::Many(sounds.iter().map(|s| ClipRef::Id(s.id)).collect());
                let mut cmd = ClipSet::new(clips);
                cmd.reverb = Some(Some(ReverbSet {
                    on: Some(on),
                    ..ReverbSet::default()
                }));
                self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
            }
            Act::Compress(on) => {
                let clips = OneOrMany::Many(sounds.iter().map(|s| ClipRef::Id(s.id)).collect());
                let mut cmd = ClipSet::new(clips);
                cmd.compressor = Some(Some(CompressorSet {
                    on: Some(on),
                    ..CompressorSet::default()
                }));
                self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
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
                    self.put(sheet_id, field, h.value, (&h.start, sounds, paced));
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
                self.put(sheet_id, field, value, (chosen, sounds, paced));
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
            Act::Direction(to) => {
                self.send_speeds(sheet_id, (paced, false), None, |d, _| to.turn(d))
            }
            Act::SpeedEase(ease) => self.ease_sections(paced, ease),
            Act::Ripple(on) => self.inspector.ripple = Some(on),
            Act::Retime(r) => {
                let ids: Vec<ClipId> = paced.iter().map(|c| c.id).collect();
                self.set_retime(sheet_id, &ids, r);
            }
            Act::FullSpeed => self.send_speeds(sheet_id, (paced, true), None, |d, _| {
                Direction::Forward.turn(d);
                d.set_percent(Key::Speed.usual());
            }),
            Act::Link(on) => self.send_pictures(sheet_id, chosen, |c| {
                let [zx, zy] = c.shown.scale();
                Some(Picture {
                    zoom: (on && zx != zy).then_some([zx, zx]).or(c.shown.zoom),
                    zoom_link: (!on).then_some(false),
                    ..c.shown.clone()
                })
            }),
            Act::Flips([across, down]) => self.send_pictures(sheet_id, chosen, |c| {
                Some(Picture {
                    flip_horizontal: across.unwrap_or(c.shown.flip_horizontal),
                    flip_vertical: down.unwrap_or(c.shown.flip_vertical),
                    ..c.shown.clone()
                })
            }),
            Act::Switch(tool, on) => self.send_pictures(sheet_id, chosen, |c| {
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
                self.send_pictures(sheet_id, chosen, |c| {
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
                    self.show_boxes(sheet_id, chosen);
                }
            }
            Act::Boxes => {
                if self.viewer.zoom_tool() {
                    self.viewer.close(GuiPanel::DynamicZoom);
                } else {
                    self.show_boxes(sheet_id, chosen);
                }
            }
            Act::Ease(ease) => self.send_pictures(sheet_id, chosen, |c| {
                let z = c.shown.dynamic_zoom?;
                Some(Picture {
                    dynamic_zoom: Some(DynamicZoom { ease, ..z }),
                    ..c.shown.clone()
                })
            }),
            Act::Mode(mode) => self.send_pictures(sheet_id, chosen, |c| {
                Some(Picture {
                    composite_mode: Some(mode).filter(|m| *m != CompositeMode::Normal),
                    ..c.shown.clone()
                })
            }),
            Act::Scaling(scaling) => self.send_pictures(sheet_id, chosen, |c| {
                Some(Picture {
                    scaling,
                    ..c.shown.clone()
                })
            }),
            Act::ResizeFilter(resize_filter) => self.send_pictures(sheet_id, chosen, |c| {
                Some(Picture {
                    resize_filter,
                    ..c.shown.clone()
                })
            }),
            Act::ResetScaling => self.send_pictures(sheet_id, chosen, |c| {
                Some(Picture {
                    scaling: ClipScaling::Project,
                    resize_filter: ClipResizeFilter::Project,
                    ..c.shown.clone()
                })
            }),
            Act::Follow(follow) => self.send_pictures(sheet_id, chosen, |c| {
                Some(Picture {
                    follow: follow.clone(),
                    ..c.shown.clone()
                })
            }),
            Act::Swap => self.send_pictures(sheet_id, chosen, |c| {
                let z = c.shown.dynamic_zoom?;
                Some(Picture {
                    dynamic_zoom: Some(z.swapped()),
                    ..c.shown.clone()
                })
            }),
            Act::Clear(tool) => self.clear_pictures(sheet_id, chosen, tool),
            Act::AnalyzeLens(ids) => {
                if !ids.is_empty() {
                    let at = self.snap.timeline.position;
                    let clips = OneOrMany::Many(ids.into_iter().map(ClipRef::Id).collect());
                    self.send_request(Request::Picture(PictureCommand::PictureAnalyzeLens {
                        clips,
                        at: Some(TimeSpec::Frames(at)),
                    }));
                }
            }
            Act::PanOn(on) => {
                let ids: Vec<ClipRef> = sounds
                    .iter()
                    .filter(|s| s.pan_on != on)
                    .map(|s| ClipRef::Id(s.id))
                    .collect();
                if !ids.is_empty() {
                    let mut cmd = ClipSet::new(OneOrMany::Many(ids));
                    cmd.pan_on = Some(on);
                    self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
                }
            }
            Act::Mute(on) => {
                let ids: Vec<ClipRef> = sounds
                    .iter()
                    .filter(|s| s.muted != on)
                    .map(|s| ClipRef::Id(s.id))
                    .collect();
                if !ids.is_empty() {
                    let mut cmd = ClipSet::new(OneOrMany::Many(ids));
                    cmd.muted = Some(on);
                    self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
                }
            }
            Act::Step(key, dir) => self.step_key(sheet_id, key, dir, (chosen, sounds, paced)),
            Act::Toggle(key) => self.toggle_key(sheet_id, key, (chosen, sounds, paced)),
            Act::KeyEase(key, ease) => self.ease_key(sheet_id, key, ease, chosen, sounds),
            Act::ResetChannel(field) => self.reset_channel(field, chosen),
            Act::ResetCenter(axis) => self.reset_center(sheet_id, axis, chosen),
            Act::EffectSet(n, change) => self.send_effect_set(chosen, n, *change),
            Act::EffectStep(n, dir) => self.step_effect(sheet_id, n, dir, chosen),
            Act::EffectKey(n, ease) => self.key_effect(n, ease, chosen),
            Act::GroupStep(tool, dir) => self.step_group(sheet_id, tool, dir, chosen),
            Act::GroupKey(tool, ease) => self.key_group(sheet_id, tool, ease, chosen),
            Act::AudioGroupStep(dir) => self.step_audio_group(sheet_id, dir, sounds),
            Act::AudioGroupKey(ease) => self.key_audio_group(sheet_id, ease, sounds),
            Act::AudioGroupReset => self.reset_audio_group(sounds),
            Act::EffectReset(n) => {
                if let Some(c) = chosen.first() {
                    self.send_request(Request::Picture(PictureCommand::EffectsReset {
                        clip: ClipRef::Id(c.id),
                        effect: n,
                    }));
                }
            }
            Act::EffectRemove(n) => {
                if let Some(c) = chosen.first() {
                    self.send_request(Request::Picture(PictureCommand::EffectsRemove {
                        clip: ClipRef::Id(c.id),
                        effect: n,
                    }));
                }
            }
            Act::EffectMove(n, to) => {
                if let Some(c) = chosen.first() {
                    self.send_request(Request::Picture(PictureCommand::EffectsMove {
                        clip: ClipRef::Id(c.id),
                        effect: n,
                        to,
                    }));
                }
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
                        clip: Some(c.id),
                        effect,
                        from,
                        to,
                        since: None,
                    });
                }
            }
            Act::Unkey(key) => {
                let is_pan = key == Key::Pan;
                let keyed: Vec<ClipId> = sounds
                    .iter()
                    .filter(|s| if is_pan { s.pan_keyed } else { s.keyed })
                    .map(|s| s.id)
                    .collect();
                if keyed.is_empty() {
                    match key {
                        Key::Pan => self.send_pan(sounds, Key::Pan.usual()),
                        _ => self.send_volume(sounds, Key::Volume.usual()),
                    }
                    return;
                }
                let clips = OneOrMany::Many(sounds.iter().map(|s| ClipRef::Id(s.id)).collect());
                let holders = OneOrMany::Many(
                    keyed
                        .into_iter()
                        .map(|id| HolderRef::Clip(ClipRef::Id(id)))
                        .collect(),
                );
                let mut target = KeyframesPick::new(holders);
                let mut set = ClipSet::new(clips);
                if is_pan {
                    target.param = KeyParam::Pan;
                    set.pan = Some(0.0);
                } else {
                    set.gain_db = Some(0.0);
                }
                self.send_requests(
                    vec![
                        Request::Picture(PictureCommand::KeyframesRemove { target }),
                        Request::Edit(EditCommand::ClipSet(set)),
                    ],
                    None,
                );
            }
        }
    }

    pub(super) fn settle_tint(&mut self, chosen: &[Chosen], held: bool) {
        let Some(t) = self.inspector.tinted.as_mut() else {
            return;
        };
        let stored = chosen
            .first()
            .filter(|c| Some(c.id) == t.clip)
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
                let mut change = EffectChange::default();
                change.values.color = Some(color.to_vec());
                self.send_effect_set(chosen, n, change);
            }
            _ => {}
        }
    }

    pub(crate) fn inspector_saw_selection(&mut self, sheet_id: &SheetId) {
        self.inspector.seen = Some(self.inspector_selection(sheet_id));
    }

    pub(crate) fn inspect_audio_track(
        &mut self,
        sheet_id: &SheetId,
        id: Option<TrackId>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let next = match id {
            Some(id) => {
                if self.inspector.pinned.is_some() {
                    return Err("Inspector is pinned to a clip; unpin it first".into());
                }
                let p = self.project_shared().ok_or("Open a project first")?;
                let t = p
                    .tracks(sheet_id)
                    .by_id(id)
                    .ok_or_else(|| format!("no track {id}"))?;
                if !t.has_sound() {
                    return Err(format!("{} has no sound", t.place()));
                }
                Some(id)
            }
            None => None,
        };
        self.close_track_form();
        self.inspector.audio_track = next;
        self.inspector.mixer_seen = self.sound.selected_tracks().to_vec();
        self.sound.take_picked_track();
        self.show_panel(sheet_id, vidcut_commands::GuiPanel::Inspector, ctx);
        Ok(())
    }

    pub(super) fn follow_selection(&mut self, sheet_id: &SheetId) {
        self.prune_pinned(sheet_id);
        let pinned = self.inspector.pinned.is_some();
        let picked = self.sound.take_picked_track();
        let next = next_audio_track(
            picked,
            self.sound.selected_tracks(),
            &mut self.inspector.mixer_seen,
            |id| {
                self.snap
                    .project()
                    .is_some_and(|p| p.tracks(sheet_id).by_id(id).is_some_and(|t| t.has_sound()))
            },
        );
        if let Some(id) = next
            && !pinned
        {
            self.inspector.audio_track = Some(id);
            self.close_track_form();
        }
        let now = self.inspector_selection(sheet_id);
        if self.inspector.seen.as_ref() == Some(&now) {
            return;
        }
        if !pinned && self.inspector.seen.is_some() && (!now.0.is_empty() || !now.1.is_empty()) {
            self.inspector.audio_track = None;
        }
        let title = self.project_shared().and_then(|p| {
            let is_title = |&id: &ClipId| p.clip(sheet_id, id).is_some_and(|c| c.title().is_some());
            let several = now.0.len() > 1 && now.1.is_empty() && now.0.iter().all(is_title);
            now.0
                .iter()
                .find(|id| is_title(id))
                .filter(|_| !several)
                .copied()
        });
        if let Some(id) = title {
            self.inspect_title(sheet_id, id, false);
        } else if !pinned && let Some(&id) = now.1.first() {
            self.inspect_cue(sheet_id, id, false);
        } else {
            self.close_forms(sheet_id);
        }
        self.inspector.seen = Some(now);
    }

    pub(crate) fn inspector_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        let focus = ui.ctx().memory(|m| m.focused());
        self.inspector.timeline = self.timeline_colors();
        let i = &mut self.inspector;
        i.moved |= focus != i.focus;
        i.focus = focus;
        i.commit = (focus.is_none() || i.moved) && !ui.input(|i| i.pointer.any_down());
        i.moved &= !i.commit;
        self.follow_selection(sheet_id);
        let chosen = self.chosen(sheet_id);
        let sounds = self.sounds(sheet_id);
        if sounds.iter().all(|s| s.gain == s.stored) {
            self.inspector.gained = None;
        }
        let paced = self.paced(sheet_id);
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
        self.inspector.settle_tabs(&chosen, &sounds);
        let shared = self.project_shared();
        if self.text.track_dialog_open() || self.inspector.pinned.is_some() {
            self.inspector.audio_track = None;
        }
        if let Some(id) = self.inspector.audio_track
            && !shared
                .as_ref()
                .is_some_and(|p| p.tracks(sheet_id).by_id(id).is_some_and(|t| t.has_sound()))
        {
            self.inspector.audio_track = None;
        }
        let first = shared.as_ref().and_then(|p| {
            let top = chosen.first().map(|c| c.id);
            let id = top
                .or(sounds.first().map(|s| s.id))
                .or(paced.first().map(|c| c.id))?;
            p.clip(sheet_id, id)
        });
        let clip_audio_track = shared.as_ref().and_then(|p| {
            let id = sounds
                .first()
                .map(|s| s.id)
                .or_else(|| first.map(|c| c.id))?;
            let (ti, _) = p.find_clip(sheet_id, id)?;
            let t = p.tracks(sheet_id).at(ti);
            t.has_sound().then_some(t.id)
        });
        let audio_tracks: Vec<(TrackId, String)> = shared
            .as_ref()
            .map(|p| {
                p.tracks(sheet_id)
                    .iter()
                    .filter(|t| t.has_sound())
                    .map(|t| (t.id, t.name.clone().unwrap_or_else(|| t.place())))
                    .collect()
            })
            .unwrap_or_default();
        if let (Some(p), Some(tid)) = (&shared, self.inspector.audio_track)
            && let Some(track) = p.tracks(sheet_id).by_id(tid)
        {
            let mut next_track: Option<Option<TrackId>> = None;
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
                let shown_name = track.name.clone().unwrap_or_else(|| track.place());
                egui::ComboBox::from_id_salt("inspector-audio-track-pick")
                    .selected_text(format!("{shown_name} · {}", track.format.title()))
                    .show_ui(ui, |ui| {
                        for (id, label) in &audio_tracks {
                            if ui.selectable_label(*id == tid, label).clicked() && *id != tid {
                                next_track = Some(Some(*id));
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
                    self.audio_track_inspector(ui, p, sheet_id, track);
                });
            return;
        }
        let has = |t: Tab| tab_has(t, &chosen, &sounds);
        let tab = Some(self.inspector.tab)
            .filter(|t| has(*t))
            .unwrap_or(Tab::Video);
        if let (Some(p), Some(first)) = (&shared, first) {
            ui.horizontal(|ui| {
                if let Some(tid) = clip_audio_track
                    && self.inspector.pinned.is_none()
                {
                    dialog::switch(ui, |ui| {
                        let _ = ui.add(egui::Button::selectable(true, "Clip"));
                        if ui.add(egui::Button::selectable(false, "Track")).clicked() {
                            self.inspector.audio_track = Some(tid);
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
                        self.send_request(Request::Window(WindowCommand::GuiInspectorPin {
                            clip: (!pinned).then_some(ClipRef::Id(first.id)),
                            pinned: Some(!pinned),
                        }));
                    }
                    if chosen.len() > 1 {
                        ui.label(dim(format!("{} clips selected", chosen.len())));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let text = RichText::new(name(p, &first)).strong();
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
                    || (self.inspector.title_dialog.as_ref())
                        .is_some_and(|d| Some(d.clip()) == self.inspector.pinned);
                let titled = show_title
                    && (first.is_none() || tab == Tab::Video)
                    && self.title_form(sheet_id, ui);
                let forms = if pinned {
                    titled
                } else {
                    titled
                        | self.cue_form(sheet_id, ui)
                        | self.track_form(sheet_id, ui)
                        | self.transition_form(sheet_id, ui)
                };
                let (Some(p), Some(first)) = (&shared, first) else {
                    if shared.is_some() && !forms {
                        ui.label(dim("Select a clip or audio track"));
                        if !audio_tracks.is_empty() {
                            ui.add_space(4.0);
                            ui.menu_button("Inspect Audio Track", |ui| {
                                for (id, label) in &audio_tracks {
                                    if ui.button(label).clicked() {
                                        self.inspector.audio_track = Some(*id);
                                        ui.close();
                                    }
                                }
                            });
                        }
                    }
                    return;
                };
                if tab == Tab::Video {
                    self.generator_section(sheet_id, ui, first, &mut acts);
                }
                if tab == Tab::Video && !chosen.is_empty() {
                    let boxes = self.viewer.zoom_tool();
                    let at = self.snap.timeline.position;
                    transform(ui, &self.inspector, p, sheet_id, at, &chosen, &mut acts);
                    follow_section(ui, p, sheet_id, &chosen, &mut acts);
                    let ids: Vec<ClipId> = chosen.iter().map(|c| c.id).collect();
                    self.reframe_section(ui, p, sheet_id, &ids);
                    let i = &self.inspector;
                    crop(ui, i, p, sheet_id, at, &chosen, &mut acts);
                    dynamic_zoom(ui, i, p, sheet_id, at, &chosen, boxes, &mut acts);
                    composite(ui, i, p, sheet_id, at, &chosen, &mut acts);
                    scaling(ui, &chosen, &mut acts);
                    self.input_lut_section(ui, p, sheet_id, &chosen);
                    self.upscale_section(ui, p, sheet_id, &chosen);
                }
                if tab == Tab::Effects && !chosen.is_empty() {
                    effects(ui, &self.inspector, p, sheet_id, &chosen[0], &mut acts);
                }
                if tab == Tab::Audio && !sounds.is_empty() {
                    self.audio_section(ui, p, sheet_id, &sounds, &mut acts);
                }
                if tab != Tab::Effects && !paced.is_empty() {
                    let state = (&self.inspector, &**p, dropped);
                    let at = self.snap.timeline.position;
                    speed_section(sheet_id, ui, state, (&paced, at), ripple, &mut acts);
                } else if tab == Tab::Video && !crate::keyframe_editor::takes_speed(Some(p), &first)
                {
                    shut_group(ui, "Speed");
                }
                if tab == Tab::Video && !chosen.is_empty() {
                    let ids: Vec<ClipId> = chosen.iter().map(|c| c.id).collect();
                    self.camera_raw_section(ui, p, sheet_id, &ids);
                    self.stabilization_section(ui, p, sheet_id, &ids);
                    let running =
                        (self.snap.jobs.iter()).any(|j| j.unfinished() && j.kind == "lens");
                    let at = self.snap.timeline.position;
                    lens_correction(
                        ui,
                        &self.inspector,
                        p,
                        sheet_id,
                        at,
                        &chosen,
                        running,
                        &mut acts,
                    );
                }
                if tab == Tab::Audio && !sounds.is_empty() {
                    let ids: Vec<ClipId> = sounds.iter().map(|s| s.id).collect();
                    self.equalizer_section(ui, p, sheet_id, &ids);
                    self.leveler_section(ui, p, sheet_id, &ids);
                }
            });
        for act in acts {
            self.inspect(sheet_id, act, (&chosen, &sounds, &paced));
        }
        self.settle_tint(&chosen, ui.input(|i| i.pointer.any_down()));
        self.sync_picture_preview(sheet_id);
    }

    pub(super) fn camera_raw_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        ids: &[ClipId],
    ) {
        let Some(&id) = ids.first() else {
            return;
        };
        let Some(clip) = p.clip(sheet_id, id) else {
            return;
        };
        let Some(info) = p
            .clip_media(&clip)
            .and_then(|m| m.info.video.as_ref())
            .and_then(|v| v.raw.as_ref())
        else {
            return;
        };
        let mut action = crate::pool::camera_raw::ClipRawAction::default();
        egui::CollapsingHeader::new("Camera Raw")
            .default_open(true)
            .show(ui, |ui| {
                action = crate::pool::camera_raw::clip_controls(
                    ui,
                    "inspector-raw",
                    &p.settings.camera_raw,
                    clip.camera_raw.as_ref(),
                    info,
                    true,
                );
            });
        let refs: Vec<ClipRef> = ids.iter().copied().map(ClipRef::Id).collect();
        if action.reset {
            self.send_request(Request::Media(MediaCommand::RawReset {
                clips: Some(OneOrMany::Many(refs)),
            }));
        } else if let Some(raw) = action.changed {
            self.send_request(Request::Media(MediaCommand::RawSet {
                clips: Some(OneOrMany::Many(refs)),
                raw: Box::new(raw),
            }));
        }
        if action.save_sidecar {
            self.send_request(Request::Media(MediaCommand::RawSidecar {
                clip: Some(ClipRef::Id(id)),
                action: SidecarAction::Save,
            }));
        }
        if action.reload_sidecar {
            self.send_request(Request::Media(MediaCommand::RawSidecar {
                clip: Some(ClipRef::Id(id)),
                action: SidecarAction::Reload,
            }));
        }
    }
}

impl crate::inspector::Inspector {
    pub(crate) fn inspector_commits(&self) -> bool {
        self.commit
    }
}
