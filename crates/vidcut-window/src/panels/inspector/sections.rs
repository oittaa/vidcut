use crate::bridge;
use crate::bridge::Model;
use crate::controls::dialog;
use crate::controls::isolation::{Isolate, heard};
use crate::controls::kept::landing;
use crate::controls::picture::{Overlay, target};
use crate::controls::speed::SpeedDialog;
use crate::controls::theme::dim;
use eframe::egui;
use eframe::egui::{Align, Layout, RichText};
use egui_phosphor::regular::{ARROW_COUNTER_CLOCKWISE, ARROW_DOWN, ARROW_UP, TRASH};
use std::time::Instant;
use vidcut_commands::{
    ClipRef, ClipSet, EditCommand, EffectChange, ExportCommand, GeneratorSettings, HolderRef,
    JobId, JobKind, KeyframesPick, MediaCommand, MediaSet, OneOrMany, PictureCommand, PluginsAdd,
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

use super::actions::{ActionsEnv, ActionsOut};
use super::controls::{
    Act, Chosen, Finding, GeneratorColor, Held, Inspector, KeyClick, Lists, Paced, Recolored,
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

pub(crate) struct SectionsEnv<'a> {
    pub(crate) actions: ActionsEnv<'a>,
    pub(crate) luts: &'a vidcut_project::luts::LutList,
    pub(crate) jobs: &'a [crate::bridge::JobInfo],
    pub(crate) timeline_colors: vidcut_project::model::TimelineSpace,
    pub(crate) zoom_tool: bool,
    pub(crate) effects_overlay: Option<ClipId>,
    pub(crate) plugin_groups: &'a [(String, Vec<vidcut_project::plugins::PluginInfo>)],
    pub(crate) selected_tracks: &'a [vidcut_project::model::Strip],
    pub(crate) picked_track: Option<TrackId>,
    pub(crate) track_dialog_open: bool,
}

pub(crate) struct InspectorPanelState {
    pub(crate) chosen: Vec<Chosen>,
    pub(crate) sounds: Vec<Sound>,
    pub(crate) paced: Vec<Paced>,
    pub(crate) ripple: bool,
    pub(crate) dropped: i64,
    pub(crate) first: Option<ClipId>,
    pub(crate) clip_audio_track: Option<TrackId>,
    pub(crate) audio_tracks: Vec<(TrackId, String)>,
    pub(crate) acts: Vec<Act>,
}

impl InspectorPanelState {
    pub(crate) fn needs_plugin_groups(&self, tab: Tab) -> bool {
        tab == Tab::Audio && !self.sounds.is_empty()
    }
}

impl Inspector {
    pub(super) fn generator_section(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        c: Timed<&Clip>,
        acts: &mut Vec<Act>,
        env: &SectionsEnv<'_>,
        out: &mut ActionsOut,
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
        let mut held = self.recolored.take().filter(|r| {
            r.clip == c.id
                && stored_of(r.param).is_some_and(|stored| {
                    r.since
                        .is_none_or(|s| landing(r.to, s.elapsed(), r.from, stored).is_some())
                })
        });
        let at = env.actions.timeline_pos;
        let inspector = &*self;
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
            out.send
                .push(Request::Picture(PictureCommand::GeneratorsSet {
                    clip: ClipRef::Id(c.id),
                    settings,
                    at: None,
                }));
            r.since = Some(Instant::now());
        }
        self.recolored = held;
        if let Some(l) = new_level {
            out.send
                .push(Request::Picture(PictureCommand::GeneratorsSet {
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
        &self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        chosen: &[Chosen],
        env: &SectionsEnv<'_>,
        out: &mut ActionsOut,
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
        let list = env.luts;
        let cleared = group(ui, "LUT", header, |ui| {
            label(ui, "Input LUT", any);
            pick = crate::controls::luts::combo(ui, "inspector-input-lut", list, now, 170.0).1;
            ui.end_row();
        });
        if cleared {
            pick = Some(None);
        }
        if let Some(path) = pick {
            let mut set = MediaSet::new(OneOrMany::Many(media));
            set.input_lut = Some(path.unwrap_or_default());
            out.send.push(Request::Media(MediaCommand::MediaSet(set)));
        }
    }

    pub(crate) fn tracks_running(jobs: &[crate::bridge::JobInfo]) -> Vec<JobId> {
        let tracks = jobs
            .iter()
            .filter(|j| j.unfinished() && j.kind == JobKind::Track);
        tracks.map(|j| j.id).collect()
    }

    pub(crate) fn stop_tracks(jobs: &[crate::bridge::JobInfo]) -> Vec<Request> {
        Self::tracks_running(jobs)
            .into_iter()
            .map(|id| Request::Export(ExportCommand::JobsCancel { job: id }))
            .collect()
    }

    pub(crate) fn stop_tracks_window(
        &mut self,
        ctx: &egui::Context,
        jobs: &[crate::bridge::JobInfo],
    ) -> Vec<Request> {
        let Some(fresh) = self.stopping.as_mut() else {
            return Vec::new();
        };
        let fresh = std::mem::replace(fresh, false);
        if Self::tracks_running(jobs).is_empty() {
            self.stopping = None;
            return Vec::new();
        }
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("stop-tracking")).show(ctx, |ui| {
            ui.set_max_width(crate::controls::dialog::WIDTH);
            ui.label(RichText::new("Stop Tracking?").strong());
            crate::controls::dialog::footer(ui, |ui| {
                if crate::controls::dialog::main_button(ui, "Stop", true) {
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
        if done.is_none() && crate::controls::dialog::escape_cancels(ctx, &modal) {
            done = Some(false);
        }
        let Some(stop) = done else {
            return Vec::new();
        };
        self.stopping = None;
        if stop {
            Self::stop_tracks(jobs)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn ask_request(
        &mut self,
        asks: Vec<vidcut_commands::Request>,
        wanted: Model,
    ) -> Vec<Request> {
        if bridge::ask().missing(wanted).is_empty() {
            asks
        } else {
            self.finding = Some(Finding { asks, wanted });
            Vec::new()
        }
    }

    pub(crate) fn motion_prompt(&mut self, ctx: &egui::Context) -> Vec<Request> {
        let Some(finding) = self.finding.clone() else {
            return Vec::new();
        };
        let needs = bridge::ask().missing(finding.wanted);
        let download = match needs.is_empty() {
            true => Some(false),
            false => {
                match crate::controls::ask::ask_download(ctx, "motion-download", &needs, "Download")
                {
                    Some(true) => Some(true),
                    Some(false) => {
                        self.finding = None;
                        return Vec::new();
                    }
                    None => None,
                }
            }
        };
        let Some(download) = download else {
            return Vec::new();
        };
        self.finding = None;
        finding
            .asks
            .into_iter()
            .map(|mut request| {
                if download {
                    crate::controls::upscale::with_download_request(&mut request);
                }
                request
            })
            .collect()
    }

    pub(super) fn upscale_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        chosen: &[Chosen],
        env: &SectionsEnv<'_>,
        out: &mut ActionsOut,
    ) {
        use crate::controls::upscale::{SHARPNESS, UPSCALERS, label_of, unfit, upscaler_text};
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
            if let Some(text) = unfit(shown, files, env.timeline_colors) {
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
        if let Some(set) = put
            && let Some(req) = self.set_upscale_request(Some(p), sheet_id, &media, set)
        {
            out.send.push(req);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn audio_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        sounds: &[Sound],
        acts: &mut Vec<Act>,
        env: &SectionsEnv<'_>,
        out: &mut ActionsOut,
    ) {
        let count = sounds.len();
        let audio_keys = audio_group_mark(p, sheet_id, env.actions.timeline_pos, sounds);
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
                        .map(|a| mark(c, &a.gain_keys, env.actions.timeline_pos))
                });
            field(
                sheet_id,
                ui,
                Key::Volume,
                self,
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
                        .map(|a| mark(c, &a.pan_keys, env.actions.timeline_pos))
                });
            field_rest(
                sheet_id,
                ui,
                Key::Pan,
                self,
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
                let (_, send) = self.isolation_mut().controls(
                    Some(p),
                    sheet_id,
                    ui,
                    on,
                    heard(p, sheet_id, first.id).flatten(),
                    "",
                );
                out.send.extend(send);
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
        let plugin_groups = env.plugin_groups;
        let mut plugin_req: Option<Request> = None;
        let mut open_plugin_idx: Option<usize> = None;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Audio Plugins").strong());
            ui.menu_button("Add…", |ui| {
                crate::controls::plugin_menu::plugin_category_menu(ui, plugin_groups, |info| {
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
            out.send.push(req);
        }
        if let Some(idx) = open_plugin_idx {
            out.open_clip_plugin = Some((first_id, idx));
        }
        if normalize {
            out.open_normalize = Some(sounds.iter().map(|s| s.id).collect());
        }
        if edit_compressor {
            out.open_compressor = Some(sounds.iter().map(|s| s.id).collect());
        }
        if edit_noise {
            out.open_noise = Some(sounds.iter().map(|s| s.id).collect());
        }
        if edit_reverb {
            out.open_reverb = Some(sounds.iter().map(|s| s.id).collect());
        }
    }

    pub(super) fn show_boxes(
        &self,
        sheet_id: &SheetId,
        chosen: &[Chosen],
        env: &ActionsEnv<'_>,
        out: &mut ActionsOut,
    ) {
        out.show_tool = Some(Overlay::Tool(PictureTool::DynamicZoom));
        let Some(p) = env.project else {
            return;
        };
        let at = env.timeline_pos;
        if target(p, sheet_id, chosen.iter().map(|c| c.id), at).is_none()
            && let Some(c) = chosen.first().and_then(|c| p.clip(sheet_id, c.id))
        {
            out.seek = Some(c.start);
        }
    }

    pub(crate) fn inspect(
        &mut self,
        sheet_id: &SheetId,
        act: Act,
        lists: Lists<'_>,
        env: &ActionsEnv<'_>,
    ) -> ActionsOut {
        self.inspect_from(sheet_id, act, lists, false, env)
    }

    pub(crate) fn inspect_from(
        &mut self,
        sheet_id: &SheetId,
        act: Act,
        (chosen, sounds, paced): Lists<'_>,
        from_tools: bool,
        env: &ActionsEnv<'_>,
    ) -> ActionsOut {
        let mut out = ActionsOut::default();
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
            | Act::Element(_)
            | Act::PickClipImage(..) => {}
            Act::Denoise(on) => {
                let clips = OneOrMany::Many(sounds.iter().map(|s| ClipRef::Id(s.id)).collect());
                let mut cmd = ClipSet::new(clips);
                cmd.noise_reduction = Some(Some(NoiseReductionSet {
                    on: Some(on),
                    ..NoiseReductionSet::default()
                }));
                out.send.push(Request::Edit(EditCommand::ClipSet(cmd)));
            }
            Act::Reverb(on) => {
                let clips = OneOrMany::Many(sounds.iter().map(|s| ClipRef::Id(s.id)).collect());
                let mut cmd = ClipSet::new(clips);
                cmd.reverb = Some(Some(ReverbSet {
                    on: Some(on),
                    ..ReverbSet::default()
                }));
                out.send.push(Request::Edit(EditCommand::ClipSet(cmd)));
            }
            Act::Compress(on) => {
                let clips = OneOrMany::Many(sounds.iter().map(|s| ClipRef::Id(s.id)).collect());
                let mut cmd = ClipSet::new(clips);
                cmd.compressor = Some(Some(CompressorSet {
                    on: Some(on),
                    ..CompressorSet::default()
                }));
                out.send.push(Request::Edit(EditCommand::ClipSet(cmd)));
            }
            Act::Hold(owner, field, value) => {
                self.held = Some(Held {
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
                    .held
                    .take_if(|h| h.field == field && h.owner == owner && h.dragging)
                else {
                    return out;
                };
                if h.value != h.from {
                    out.merge(self.put(field, h.value, (&h.start, sounds, paced), env));
                }
            }
            Act::Put(field, value) => {
                if self.held.as_ref().is_some_and(|h| h.field == field) {
                    self.held = None;
                }
                out.merge(self.put(field, value, (chosen, sounds, paced), env));
            }
            Act::Edit(owner, field, value) => {
                if !held_on(self, owner, field) {
                    self.held = Some(Held {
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
                    .held
                    .as_ref()
                    .is_some_and(|h| h.field == field && h.owner == owner && !h.dragging)
                {
                    self.held = None;
                }
            }
            Act::Direction(to) => {
                out.merge(self.send_speeds(env, (paced, false), None, |d, _| to.turn(d)))
            }
            Act::SpeedEase(ease) => out.push_batch(self.ease_sections(paced, ease)),
            Act::Ripple(on) => self.ripple = Some(on),
            Act::Retime(r) => {
                let ids: Vec<ClipId> = paced.iter().map(|c| c.id).collect();
                out.set_retime = Some((ids, r));
            }
            Act::FullSpeed => out.merge(self.send_speeds(env, (paced, true), None, |d, _| {
                Direction::Forward.turn(d);
                d.set_percent(Key::Speed.usual());
            })),
            Act::Link(on) => out.merge(self.send_pictures(chosen, env, |c| {
                let [zx, zy] = c.shown.scale();
                Some(Picture {
                    zoom: (on && zx != zy).then_some([zx, zx]).or(c.shown.zoom),
                    zoom_link: (!on).then_some(false),
                    ..c.shown.clone()
                })
            })),
            Act::Flips([across, down]) => out.merge(self.send_pictures(chosen, env, |c| {
                Some(Picture {
                    flip_horizontal: across.unwrap_or(c.shown.flip_horizontal),
                    flip_vertical: down.unwrap_or(c.shown.flip_vertical),
                    ..c.shown.clone()
                })
            })),
            Act::Switch(tool, on) => out.merge(self.send_pictures(chosen, env, |c| {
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
            })),
            Act::Zooming(on) => {
                out.merge(self.send_pictures(chosen, env, |c| {
                    let z = c.shown.dynamic_zoom;
                    Some(Picture {
                        dynamic_zoom: if on {
                            z.or(Some(DynamicZoom::default()))
                        } else {
                            None
                        },
                        ..c.shown.clone()
                    })
                }));
                if on {
                    self.show_boxes(sheet_id, chosen, env, &mut out);
                }
            }
            Act::Boxes => {
                if env.zoom_tool {
                    out.close_dynamic_zoom = true;
                } else {
                    self.show_boxes(sheet_id, chosen, env, &mut out);
                }
            }
            Act::Ease(ease) => out.merge(self.send_pictures(chosen, env, |c| {
                let z = c.shown.dynamic_zoom?;
                Some(Picture {
                    dynamic_zoom: Some(DynamicZoom { ease, ..z }),
                    ..c.shown.clone()
                })
            })),
            Act::Mode(mode) => out.merge(self.send_pictures(chosen, env, |c| {
                Some(Picture {
                    composite_mode: Some(mode).filter(|m| *m != CompositeMode::Normal),
                    ..c.shown.clone()
                })
            })),
            Act::Scaling(scaling) => out.merge(self.send_pictures(chosen, env, |c| {
                Some(Picture {
                    scaling,
                    ..c.shown.clone()
                })
            })),
            Act::ResizeFilter(resize_filter) => out.merge(self.send_pictures(chosen, env, |c| {
                Some(Picture {
                    resize_filter,
                    ..c.shown.clone()
                })
            })),
            Act::ResetScaling => out.merge(self.send_pictures(chosen, env, |c| {
                Some(Picture {
                    scaling: ClipScaling::Project,
                    resize_filter: ClipResizeFilter::Project,
                    ..c.shown.clone()
                })
            })),
            Act::Follow(follow) => out.merge(self.send_pictures(chosen, env, |c| {
                Some(Picture {
                    follow: follow.clone(),
                    ..c.shown.clone()
                })
            })),
            Act::Swap => out.merge(self.send_pictures(chosen, env, |c| {
                let z = c.shown.dynamic_zoom?;
                Some(Picture {
                    dynamic_zoom: Some(z.swapped()),
                    ..c.shown.clone()
                })
            })),
            Act::Clear(tool) => out.merge(self.clear_pictures(chosen, tool)),
            Act::AnalyzeLens(ids) => {
                if !ids.is_empty() {
                    let at = env.timeline_pos;
                    let clips = OneOrMany::Many(ids.into_iter().map(ClipRef::Id).collect());
                    out.send
                        .push(Request::Picture(PictureCommand::PictureAnalyzeLens {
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
                    out.send.push(Request::Edit(EditCommand::ClipSet(cmd)));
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
                    out.send.push(Request::Edit(EditCommand::ClipSet(cmd)));
                }
            }
            Act::Step(key, dir) => {
                if let Some(t) = self.step_key(sheet_id, key, dir, (chosen, sounds, paced), env) {
                    out.seek = Some(t);
                }
            }
            Act::Toggle(key) => {
                out.send
                    .extend(self.toggle_key(sheet_id, key, (chosen, sounds, paced), env))
            }
            Act::KeyEase(key, ease) => out
                .send
                .extend(self.ease_key(sheet_id, key, ease, chosen, sounds, env)),
            Act::ResetChannel(field) => out.push_batch(self.reset_channel(field, chosen, env)),
            Act::ResetCenter(axis) => {
                out.push_batch(self.reset_center(sheet_id, axis, chosen, env))
            }
            Act::EffectSet(n, change) => out
                .send
                .extend(self.send_effect_set(chosen, n, *change, env)),
            Act::EffectStep(n, dir) => {
                if let Some(t) = self.step_effect(sheet_id, n, dir, chosen, env) {
                    out.seek = Some(t);
                }
            }
            Act::EffectKey(n, ease) => out.send.extend(self.key_effect(n, ease, chosen, env)),
            Act::GroupStep(tool, dir) => {
                if let Some(t) = self.step_group(sheet_id, tool, dir, chosen, env) {
                    out.seek = Some(t);
                }
            }
            Act::GroupKey(tool, ease) => {
                out.push_batch(self.key_group(sheet_id, tool, ease, chosen, env))
            }
            Act::AudioGroupStep(dir) => {
                if let Some(t) = self.step_audio_group(sheet_id, dir, sounds, env) {
                    out.seek = Some(t);
                }
            }
            Act::AudioGroupKey(ease) => {
                out.push_batch(self.key_audio_group(sheet_id, ease, sounds, env))
            }
            Act::AudioGroupReset => out.push_batch(self.reset_audio_group(sounds)),
            Act::EffectReset(n) => {
                if let Some(c) = chosen.first() {
                    out.send
                        .push(Request::Picture(PictureCommand::EffectsReset {
                            clip: ClipRef::Id(c.id),
                            effect: n,
                        }));
                }
            }
            Act::EffectRemove(n) => {
                if let Some(c) = chosen.first() {
                    out.send
                        .push(Request::Picture(PictureCommand::EffectsRemove {
                            clip: ClipRef::Id(c.id),
                            effect: n,
                        }));
                }
            }
            Act::EffectMove(n, to) => {
                if let Some(c) = chosen.first() {
                    out.send.push(Request::Picture(PictureCommand::EffectsMove {
                        clip: ClipRef::Id(c.id),
                        effect: n,
                        to,
                    }));
                }
            }
            Act::EffectOpen(n) => {
                self.effect_shut = self.effect_picked == Some(n) && !self.effect_shut;
                self.effect_picked = Some(n);
            }
            Act::KeyerPick(n, op) => {
                self.keyer_pick = chosen.first().and_then(|c| Some((c.id, n, op?)));
                if self.keyer_pick.is_some() {
                    out.show_tool = Some(Overlay::Effects);
                }
            }
            Act::Tab(tab) => self.tab = tab,
            Act::Tint(effect, from, to) => {
                if let Some(c) = chosen.first() {
                    self.tinted = Some(Tinted {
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
                        Key::Pan => out
                            .send
                            .extend(self.send_pan(sounds, Key::Pan.usual(), env)),
                        _ => out
                            .send
                            .extend(self.send_volume(sounds, Key::Volume.usual(), env)),
                    }
                    return out;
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
                out.push_batch([
                    Request::Picture(PictureCommand::KeyframesRemove { target }),
                    Request::Edit(EditCommand::ClipSet(set)),
                ]);
            }
        }
        out
    }

    pub(crate) fn settle_tint(
        &mut self,
        chosen: &[Chosen],
        held: bool,
        env: &ActionsEnv<'_>,
    ) -> Option<Request> {
        let t = self.tinted.as_mut()?;
        let stored = chosen
            .first()
            .filter(|c| Some(c.id) == t.clip)
            .and_then(|c| c.shown.effects.get(t.effect))
            .and_then(|e| match &e.kind {
                EffectKind::Vignette(v) => Some(tint_bytes(v.tint())),
                _ => None,
            });
        let Some(stored) = stored else {
            self.tinted = None;
            return None;
        };
        match t.since {
            Some(since) if landing(t.to, since.elapsed(), t.from, stored).is_none() => {
                self.tinted = None;
                None
            }
            None if !held => {
                t.since = Some(Instant::now());
                let (n, to) = (t.effect, t.to);
                let color = to.map(|c| f64::from(c) / 255.0);
                let mut change = EffectChange::default();
                change.values.color = Some(color.to_vec());
                self.send_effect_set(chosen, n, change, env)
            }
            _ => None,
        }
    }

    pub(crate) fn inspector_saw_selection(&mut self, sheet_id: &SheetId, env: &ActionsEnv<'_>) {
        self.seen = Some(self.inspector_selection(sheet_id, env));
    }

    pub(crate) fn inspect_audio_track(
        &mut self,
        sheet_id: &SheetId,
        id: Option<TrackId>,
        env: &SectionsEnv<'_>,
    ) -> Result<ActionsOut, String> {
        let mut out = ActionsOut::default();
        let next = match id {
            Some(id) => {
                if self.pinned.is_some() {
                    return Err("Inspector is pinned to a clip; unpin it first".into());
                }
                let p = env.actions.project.ok_or("Open a project first")?;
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
        out.close_track_form = true;
        self.audio_track = next;
        self.mixer_seen = env.selected_tracks.to_vec();
        out.show_panel_inspector = true;
        Ok(out)
    }

    pub(crate) fn follow_selection(
        &mut self,
        sheet_id: &SheetId,
        env: &SectionsEnv<'_>,
    ) -> ActionsOut {
        let mut out = ActionsOut::default();
        self.prune_pinned(sheet_id, &env.actions);
        let pinned = self.pinned.is_some();
        let picked = env.picked_track;
        let next = next_audio_track(picked, env.selected_tracks, &mut self.mixer_seen, |id| {
            env.actions
                .project
                .is_some_and(|p| p.tracks(sheet_id).by_id(id).is_some_and(|t| t.has_sound()))
        });
        if let Some(id) = next
            && !pinned
        {
            self.audio_track = Some(id);
            out.close_track_form = true;
        }
        let now = self.inspector_selection(sheet_id, &env.actions);
        if self.seen.as_ref() == Some(&now) {
            return out;
        }
        if !pinned && self.seen.is_some() && !now.is_empty() {
            self.audio_track = None;
        }
        let title = env.actions.project.and_then(|p| {
            let clips = now.clips();
            let is_title = |&id: &ClipId| p.clip(sheet_id, id).is_some_and(|c| c.title().is_some());
            let several =
                clips.len() > 1 && now.cues().is_empty() && clips.iter().all(|id| is_title(&id));
            clips.iter().find(is_title).filter(|_| !several)
        });
        if let Some(id) = title {
            out.inspect_title = Some(id);
        } else if !pinned && let Some(id) = now.cues().first() {
            out.inspect_cue = Some(id);
        } else {
            out.close_forms = true;
        }
        self.seen = Some(now);
        out
    }

    pub(crate) fn inspector_panel_begin(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        env: &SectionsEnv<'_>,
    ) -> (InspectorPanelState, ActionsOut) {
        profiling::function_scope!();
        let focus = ui.ctx().memory(|m| m.focused());
        self.timeline = env.timeline_colors;
        self.effects_overlay = env.effects_overlay;
        self.moved |= focus != self.focus;
        self.focus = focus;
        self.commit = (focus.is_none() || self.moved) && !ui.input(|i| i.pointer.any_down());
        self.moved &= !self.commit;
        let out = self.follow_selection(sheet_id, env);
        let chosen = self.chosen(sheet_id, &env.actions);
        let sounds = self.sounds(sheet_id, &env.actions);
        if sounds.iter().all(|s| s.gain == s.stored) {
            self.gained = None;
        }
        let paced = self.paced(sheet_id, &env.actions);
        if paced.iter().all(|c| c.shown == c.stored) {
            self.retimed = None;
        }
        let ripple = self.ripple(&env.actions);
        let dropped = env.actions.dropped;
        let gone = |k: Key| match k {
            Key::Picture(_) | Key::Center(_) => chosen.is_empty(),
            Key::Effect(n, ..) => chosen.first().is_none_or(|c| c.shown.effects.len() <= n),
            Key::Node(..) | Key::Part(..) => true,
            Key::Volume | Key::Pan => sounds.is_empty(),
            Key::Speed | Key::Rate | Key::Length => paced.is_empty(),
        };
        if self
            .held
            .as_ref()
            .is_some_and(|h| !h.from_tools && gone(h.field))
        {
            self.held = None;
        }
        self.settle_tabs(&chosen, &sounds);
        let shared = env.actions.project;
        let track_open = env.track_dialog_open && !out.close_track_form && !out.close_forms;
        if track_open || self.pinned.is_some() {
            self.audio_track = None;
        }
        if let Some(id) = self.audio_track
            && !shared.is_some_and(|p| p.tracks(sheet_id).by_id(id).is_some_and(|t| t.has_sound()))
        {
            self.audio_track = None;
        }
        let first = shared.and_then(|p| {
            let top = chosen.first().map(|c| c.id);
            let id = top
                .or(sounds.first().map(|s| s.id))
                .or(paced.first().map(|c| c.id))?;
            p.clip(sheet_id, id).map(|c| c.id)
        });
        let clip_audio_track = shared.and_then(|p| {
            let id = sounds.first().map(|s| s.id).or(first)?;
            let (ti, _) = p.find_clip(sheet_id, id)?;
            let t = p.tracks(sheet_id).at(ti);
            t.has_sound().then_some(t.id)
        });
        let audio_tracks: Vec<(TrackId, String)> = shared
            .map(|p| {
                p.tracks(sheet_id)
                    .iter()
                    .filter(|t| t.has_sound())
                    .map(|t| (t.id, t.name.clone().unwrap_or_else(|| t.place())))
                    .collect()
            })
            .unwrap_or_default();
        (
            InspectorPanelState {
                chosen,
                sounds,
                paced,
                ripple,
                dropped,
                first,
                clip_audio_track,
                audio_tracks,
                acts: Vec::new(),
            },
            out,
        )
    }

    pub(crate) fn audio_track_header(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        state: &InspectorPanelState,
    ) -> Option<TrackId> {
        let tid = self.audio_track?;
        let track = p.tracks(sheet_id).by_id(tid)?;
        let mut next_track: Option<Option<TrackId>> = None;
        ui.horizontal(|ui| {
            dialog::switch(ui, |ui| {
                if ui
                    .add_enabled(
                        state.first.is_some(),
                        egui::Button::selectable(false, "Clip"),
                    )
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
                    for (id, label) in &state.audio_tracks {
                        if ui.selectable_label(*id == tid, label).clicked() && *id != tid {
                            next_track = Some(Some(*id));
                        }
                    }
                });
        });
        if let Some(target) = next_track {
            self.audio_track = target;
        }
        Some(tid)
    }

    pub(crate) fn clip_header(
        &mut self,
        ui: &mut egui::Ui,
        p: Option<&Project>,
        sheet_id: &SheetId,
        state: &mut InspectorPanelState,
        out: &mut ActionsOut,
    ) -> Tab {
        let has = |t: Tab| tab_has(t, &state.chosen, &state.sounds);
        let tab = Some(self.tab).filter(|t| has(*t)).unwrap_or(Tab::Video);
        if let (Some(p), Some(first_id)) = (p, state.first)
            && let Some(first) = p.clip(sheet_id, first_id)
        {
            ui.horizontal(|ui| {
                if let Some(tid) = state.clip_audio_track
                    && self.pinned.is_none()
                {
                    dialog::switch(ui, |ui| {
                        let _ = ui.add(egui::Button::selectable(true, "Clip"));
                        if ui.add(egui::Button::selectable(false, "Track")).clicked() {
                            self.audio_track = Some(tid);
                        }
                    });
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let pinned = self.pinned.is_some();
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
                        out.send
                            .push(Request::Window(WindowCommand::GuiInspectorPin {
                                clip: (!pinned).then_some(ClipRef::Id(first.id)),
                                pinned: Some(!pinned),
                            }));
                    }
                    if state.chosen.len() > 1 {
                        ui.label(dim(format!("{} clips selected", state.chosen.len())));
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
                            state.acts.push(Act::Tab(t));
                        }
                    }
                });
            }
        }
        tab
    }

    pub(crate) fn show_title_form_in_scroll(&self, has_first: bool, tab: Tab) -> bool {
        let pinned = self.pinned.is_some();
        (!pinned
            || self
                .title_dialog
                .as_ref()
                .is_some_and(|d| Some(d.clip()) == self.pinned))
            && (!has_first || tab == Tab::Video)
    }

    pub(crate) fn set_audio_track(&mut self, id: Option<TrackId>) {
        self.audio_track = id;
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn clip_sections(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        first_id: ClipId,
        tab: Tab,
        state: &mut InspectorPanelState,
        env: &SectionsEnv<'_>,
        out: &mut ActionsOut,
        reframe_fn: &mut dyn FnMut(&mut egui::Ui, &Project, &[ClipId]),
        equalizer_fn: &mut dyn FnMut(&mut egui::Ui, &Project, &[ClipId]),
    ) {
        let Some(first) = p.clip(sheet_id, first_id) else {
            return;
        };
        if tab == Tab::Video {
            self.generator_section(sheet_id, ui, first, &mut state.acts, env, out);
        }
        if tab == Tab::Video && !state.chosen.is_empty() {
            let boxes = env.zoom_tool;
            let at = env.actions.timeline_pos;
            transform(ui, self, p, sheet_id, at, &state.chosen, &mut state.acts);
            follow_section(ui, p, sheet_id, &state.chosen, &mut state.acts);
            let ids: Vec<ClipId> = state.chosen.iter().map(|c| c.id).collect();
            reframe_fn(ui, p, &ids);
            let i = &*self;
            crop(ui, i, p, sheet_id, at, &state.chosen, &mut state.acts);
            dynamic_zoom(
                ui,
                i,
                p,
                sheet_id,
                at,
                &state.chosen,
                boxes,
                &mut state.acts,
            );
            composite(ui, i, p, sheet_id, at, &state.chosen, &mut state.acts);
            scaling(ui, &state.chosen, &mut state.acts);
            self.input_lut_section(ui, p, sheet_id, &state.chosen, env, out);
            self.upscale_section(ui, p, sheet_id, &state.chosen, env, out);
        }
        if tab == Tab::Effects && !state.chosen.is_empty() {
            effects(ui, self, p, sheet_id, &state.chosen[0], &mut state.acts);
        }
        if tab == Tab::Audio && !state.sounds.is_empty() {
            self.audio_section(ui, p, sheet_id, &state.sounds, &mut state.acts, env, out);
        }
        if tab != Tab::Effects && !state.paced.is_empty() {
            let speed_state = (&*self, p, state.dropped);
            let at = env.actions.timeline_pos;
            speed_section(
                sheet_id,
                ui,
                speed_state,
                (&state.paced, at),
                state.ripple,
                &mut state.acts,
            );
        } else if tab == Tab::Video && !crate::controls::keyframe::takes_speed(Some(p), &first) {
            shut_group(ui, "Speed");
        }
        if tab == Tab::Video && !state.chosen.is_empty() {
            let ids: Vec<ClipId> = state.chosen.iter().map(|c| c.id).collect();
            self.camera_raw_section(ui, p, sheet_id, &ids, out);
            let running = env
                .jobs
                .iter()
                .any(|j| j.unfinished() && j.kind == JobKind::Stabilize);
            out.send
                .extend(self.stabilization_section(ui, p, sheet_id, &ids, running));
            let running = env
                .jobs
                .iter()
                .any(|j| j.unfinished() && j.kind == JobKind::Lens);
            let at = env.actions.timeline_pos;
            lens_correction(
                ui,
                self,
                p,
                sheet_id,
                at,
                &state.chosen,
                running,
                &mut state.acts,
            );
        }
        if tab == Tab::Audio && !state.sounds.is_empty() {
            let ids: Vec<ClipId> = state.sounds.iter().map(|s| s.id).collect();
            equalizer_fn(ui, p, &ids);
            if let Some(req) = self.leveler_section(ui, p, sheet_id, &ids) {
                out.send.push(req);
            }
        }
    }

    pub(crate) fn inspector_panel_finish(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        state: InspectorPanelState,
        env: &ActionsEnv<'_>,
        out: &mut ActionsOut,
    ) {
        for act in state.acts {
            out.merge(self.inspect(
                sheet_id,
                act,
                (&state.chosen, &state.sounds, &state.paced),
                env,
            ));
        }
        if let Some(req) = self.settle_tint(&state.chosen, ui.input(|i| i.pointer.any_down()), env)
        {
            out.send.push(req);
        }
    }

    pub(super) fn camera_raw_section(
        &self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        ids: &[ClipId],
        out: &mut ActionsOut,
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
        let mut action = crate::controls::camera_raw::ClipRawAction::default();
        egui::CollapsingHeader::new("Camera Raw")
            .default_open(true)
            .show(ui, |ui| {
                action = crate::controls::camera_raw::clip_controls(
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
            out.send.push(Request::Media(MediaCommand::RawReset {
                clips: Some(OneOrMany::Many(refs)),
            }));
        } else if let Some(raw) = action.changed {
            out.send.push(Request::Media(MediaCommand::RawSet {
                clips: Some(OneOrMany::Many(refs)),
                raw: Box::new(raw),
            }));
        }
        if action.save_sidecar {
            out.send.push(Request::Media(MediaCommand::RawSidecar {
                clip: Some(ClipRef::Id(id)),
                action: SidecarAction::Save,
            }));
        }
        if action.reload_sidecar {
            out.send.push(Request::Media(MediaCommand::RawSidecar {
                clip: Some(ClipRef::Id(id)),
                action: SidecarAction::Reload,
            }));
        }
    }

    pub(crate) fn inspector_commits(&self) -> bool {
        self.commit
    }
}
