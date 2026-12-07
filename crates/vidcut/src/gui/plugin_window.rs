use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use serde_json::json;
use vidcut_av::plugins::HostedPlugin;
use vidcut_core::model::{AudioPlugin, Insert, PluginFormat, Project};
use vidcut_core::plugins::{CATEGORIES, PluginCatalog, PluginInfo};
use vidcut_core::preferences::AudioPluginPrefs;

use super::theme;
use super::workspace::{Workspace, dim};

const NATIVE_POLL: Duration = Duration::from_millis(50);
const NATIVE_DEBOUNCE: Duration = Duration::from_millis(250);
const UI_BLOCK: usize = 512;

#[derive(Default)]
pub(super) struct PluginsUi {
    pub(super) catalog: Option<PluginCatalog>,
    pub(super) prefs: AudioPluginPrefs,
    pub(super) scanning: Option<Receiver<PluginCatalog>>,
    prefs_loaded: bool,
}

impl PluginsUi {
    pub(super) fn ensure_loaded(&mut self, ctx: &egui::Context) {
        if !self.prefs_loaded {
            if let Ok(p) = crate::preferences::load() {
                self.prefs = p.audio_plugins;
            }
            self.prefs_loaded = true;
        }
        if let Some(rx) = &self.scanning
            && let Ok(cat) = rx.try_recv()
        {
            self.catalog = Some(cat);
            self.scanning = None;
        }
        if self.scanning.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        if self.catalog.is_none() {
            let loaded = PluginCatalog::load();
            if !loaded.plugins.is_empty() || !loaded.failed.is_empty() {
                self.catalog = Some(loaded);
            } else {
                self.start_scan(ctx, false);
            }
        }
    }

    pub(super) fn reload_prefs(&mut self) {
        if let Ok(p) = crate::preferences::load() {
            self.prefs = p.audio_plugins;
            self.prefs_loaded = true;
        }
    }

    pub(super) fn start_scan(&mut self, ctx: &egui::Context, clear_failed: bool) {
        if self.scanning.is_some() {
            return;
        }
        self.reload_prefs();
        let cfg = vidcut_av::plugins::ScanConfig {
            vst3: self.prefs.vst3,
            au: self.prefs.au,
            clap: self.prefs.clap,
            paths: self.prefs.folders.clone(),
            disabled: self.prefs.disabled.clone(),
        };
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let _ = crate::threads::spawn(
            "vidcut-plugin-scan",
            crate::threads::Work::Interactive,
            move || {
                let cat = vidcut_av::plugins::refresh_catalog(&cfg, clear_failed);
                let _ = tx.send(cat);
                repaint.request_repaint();
            },
        );
        self.scanning = Some(rx);
    }

    pub(super) fn format_enabled(&self, format: PluginFormat) -> bool {
        match format {
            PluginFormat::Vst3 => self.prefs.vst3,
            PluginFormat::Au => self.prefs.au,
            PluginFormat::Clap => self.prefs.clap,
        }
    }

    pub(super) fn is_enabled(&self, info: &PluginInfo) -> bool {
        self.format_enabled(info.format)
            && !self
                .prefs
                .disabled
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&info.id))
    }

    pub(super) fn category_of<'a>(&'a self, info: &'a PluginInfo) -> &'a str {
        info.effective_category(&self.prefs.categories)
    }

    pub(super) fn enabled_by_category(&self) -> Vec<(String, Vec<PluginInfo>)> {
        let Some(cat) = &self.catalog else {
            return Vec::new();
        };
        let mut grouped: BTreeMap<String, Vec<PluginInfo>> = BTreeMap::new();
        for info in cat.plugins.iter().filter(|p| self.is_enabled(p)) {
            let category = self.category_of(info).to_string();
            grouped.entry(category).or_default().push(info.clone());
        }
        let mut out = Vec::new();
        for known in CATEGORIES {
            if let Some(list) = grouped.remove(known) {
                out.push((known.to_string(), list));
            }
        }
        for (other, list) in grouped {
            out.push((other, list));
        }
        out
    }

    pub(super) fn enabled_plugins(&self) -> Vec<PluginInfo> {
        let Some(cat) = &self.catalog else {
            return Vec::new();
        };
        cat.plugins
            .iter()
            .filter(|p| self.is_enabled(p))
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginTarget {
    Clip { clip: String, index: usize },
    Insert { track: String, n: usize },
}

pub struct PluginDialog {
    target: PluginTarget,
    spec: AudioPlugin,
    info: Option<PluginInfo>,
    host: Option<HostedPlugin>,
    displays: BTreeMap<u32, String>,
    search: String,
    native_open: bool,
    native_error: Option<String>,
    dragging: bool,
    dirty_params: BTreeMap<u32, f64>,
    dirty_state: Option<String>,
    last_edit: Option<Instant>,
}

impl std::fmt::Debug for PluginDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginDialog")
            .field("target", &self.target)
            .field("spec", &self.spec)
            .finish()
    }
}

impl Drop for PluginDialog {
    fn drop(&mut self) {
        if let Some(host) = self.host.as_mut() {
            host.close_editor();
        }
    }
}

impl PluginDialog {
    fn open(target: PluginTarget, spec: AudioPlugin, catalog: Option<&PluginCatalog>) -> Self {
        let info = catalog.and_then(|c| c.find(spec.format, &spec.id)).cloned();
        let mut host = info
            .as_ref()
            .map(|i| HostedPlugin::open_info(i, &spec, 48_000, 2, UI_BLOCK));
        let mut displays = BTreeMap::new();
        if let Some(h) = host.as_mut() {
            for (id, _, text) in h.get_params() {
                displays.insert(id, text);
            }
        }
        Self {
            target,
            spec,
            info,
            host,
            displays,
            search: String::new(),
            native_open: false,
            native_error: None,
            dragging: false,
            dirty_params: BTreeMap::new(),
            dirty_state: None,
            last_edit: None,
        }
    }

    pub(super) fn on_insert(&self) -> bool {
        matches!(self.target, PluginTarget::Insert { .. })
    }

    pub(super) fn on_clip(&self) -> bool {
        matches!(self.target, PluginTarget::Clip { .. })
    }

    fn current<'a>(&self, p: &'a Project) -> Option<&'a AudioPlugin> {
        match &self.target {
            PluginTarget::Clip { clip, index } => p
                .clip(clip)
                .and_then(|c| c.audio.as_ref())
                .and_then(|a| a.plugins.get(*index)),
            PluginTarget::Insert { track, n } => p
                .track(track)
                .and_then(|t| n.checked_sub(1).and_then(|k| t.inserts.get(k)))
                .and_then(|i| match i {
                    Insert::Plugin(plug) => Some(plug),
                    _ => None,
                }),
        }
    }

    fn same_plugin(&self, other: &AudioPlugin) -> bool {
        self.spec.format == other.format && self.spec.id.eq_ignore_ascii_case(&other.id)
    }

    fn sync_from_project(&mut self, latest: &AudioPlugin) {
        if self.dragging || self.last_edit.is_some() || self.spec == *latest {
            return;
        }
        self.spec = latest.clone();
        if let Some(host) = self.host.as_mut() {
            if !host.update(latest)
                && let Some(info) = &self.info
            {
                let was_native = self.native_open;
                host.close_editor();
                let mut fresh = HostedPlugin::open_info(info, latest, 48_000, 2, UI_BLOCK);
                if was_native {
                    let title = format!("{} ({})", latest.display_name(), latest.format.label());
                    self.native_open = fresh.open_editor(&title).is_ok();
                }
                *host = fresh;
            }
            self.displays.clear();
            for (id, _, text) in host.get_params() {
                self.displays.insert(id, text);
            }
        }
    }

    fn commit_request(
        &self,
        on: Option<bool>,
        params: &BTreeMap<u32, f64>,
        state: Option<&str>,
        reset: bool,
    ) -> (&'static str, serde_json::Value) {
        let mut change = serde_json::Map::new();
        if let Some(v) = on {
            change.insert("on".into(), json!(v));
        }
        if reset {
            change.insert("reset".into(), json!(true));
        }
        if !params.is_empty() {
            change.insert("params".into(), json!(params));
        }
        if let Some(s) = state {
            change.insert("state".into(), json!(s));
        }
        match &self.target {
            PluginTarget::Clip { clip, index } => {
                if reset && on.is_none() && params.is_empty() && state.is_none() {
                    return ("plugins.reset", json!({ "clip": clip, "plugin": index }));
                }
                let mut body = serde_json::Map::new();
                body.insert("clip".into(), json!(clip));
                body.insert("plugin".into(), json!(index));
                for (k, v) in change {
                    body.insert(k, v);
                }
                ("plugins.set", serde_json::Value::Object(body))
            }
            PluginTarget::Insert { track, n } => {
                if on.is_some() && params.is_empty() && state.is_none() && !reset {
                    return (
                        "insert.set",
                        json!({ "track": track, "insert": n, "on": on }),
                    );
                }
                (
                    "insert.set",
                    json!({ "track": track, "insert": n, "plugin": serde_json::Value::Object(change) }),
                )
            }
        }
    }
}

impl Workspace {
    pub(super) fn plugins_frame(&mut self, ctx: &egui::Context) {
        self.plugins_ui.ensure_loaded(ctx);
    }

    pub(super) fn open_clip_plugin(&mut self, clip: &str, index: usize) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let c = p.clip(clip).ok_or_else(|| format!("no clip {clip}"))?;
        let plug = c
            .audio
            .as_ref()
            .and_then(|a| a.plugins.get(index))
            .ok_or_else(|| format!("{clip} has no audio plugin {index}"))?
            .clone();
        self.timeline.plugin = Some(PluginDialog::open(
            PluginTarget::Clip {
                clip: clip.to_string(),
                index,
            },
            plug,
            self.plugins_ui.catalog.as_ref(),
        ));
        Ok(())
    }

    pub(super) fn open_insert_plugin(&mut self, track: &str, n: usize, spec: AudioPlugin) {
        self.timeline.plugin = Some(PluginDialog::open(
            PluginTarget::Insert {
                track: track.to_string(),
                n,
            },
            spec,
            self.plugins_ui.catalog.as_ref(),
        ));
    }

    pub(super) fn close_plugin(&mut self) {
        if self.timeline.plugin.as_ref().is_some_and(|d| d.on_clip()) {
            self.timeline.plugin = None;
        }
    }

    pub(super) fn plugin_open(&self) -> bool {
        self.timeline.plugin.as_ref().is_some_and(|d| d.on_clip())
    }

    pub(super) fn plugin_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.plugin.take() else {
            return;
        };
        let Some(latest) = self.project_shared().and_then(|p| d.current(&p).cloned()) else {
            return;
        };
        if !d.same_plugin(&latest) {
            return;
        }
        d.sync_from_project(&latest);

        let mut commits: Vec<(&'static str, serde_json::Value)> = Vec::new();
        if d.native_open
            && let Some(host) = d.host.as_mut()
        {
            ctx.request_repaint_after(NATIVE_POLL);
            if let Some(poll) = host.poll_editor() {
                let still_open = poll.open;
                d.native_open = still_open;
                for (id, val, disp) in poll.edits {
                    d.spec.params.insert(id, val);
                    d.displays.insert(id, disp);
                    d.dirty_params.insert(id, val);
                    d.last_edit = Some(Instant::now());
                }
                if let Some(s) = poll.state {
                    d.spec.state = Some(s.clone());
                    d.dirty_state = Some(s);
                    d.last_edit = Some(Instant::now());
                }
                let ready =
                    !still_open || d.last_edit.is_some_and(|t| t.elapsed() >= NATIVE_DEBOUNCE);
                if ready && (!d.dirty_params.is_empty() || d.dirty_state.is_some()) {
                    let params = std::mem::take(&mut d.dirty_params);
                    let state = d.dirty_state.take();
                    d.last_edit = None;
                    commits.push(d.commit_request(None, &params, state.as_deref(), false));
                }
            } else {
                d.native_open = false;
            }
        }

        let title = format!("{} ({})", d.spec.display_name(), d.spec.format.label());
        let mut open = true;
        let mut toggle_on = None;
        let mut do_reset = false;
        let mut toggle_native = false;
        let mut finished_drag = false;

        egui::Window::new(&title)
            .id(egui::Id::unique("audio-plugin-window"))
            .collapsible(false)
            .resizable(true)
            .default_width(380.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let mut on = d.spec.on;
                    if ui.checkbox(&mut on, "On").changed() {
                        d.spec.on = on;
                        toggle_on = Some(on);
                    }
                    if ui.button("Reset").clicked() {
                        do_reset = true;
                    }
                    let has_editor = d.host.as_ref().is_some_and(HostedPlugin::has_editor);
                    if has_editor {
                        let label = if d.native_open {
                            "Close Plugin UI"
                        } else {
                            "Plugin UI"
                        };
                        if ui.button(label).clicked() {
                            toggle_native = true;
                        }
                    }
                    if let Some(vendor) = d
                        .info
                        .as_ref()
                        .map(|i| i.vendor.as_str())
                        .filter(|v| !v.is_empty())
                    {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(dim(vendor));
                        });
                    }
                });

                if d.info.is_none() {
                    ui.label(RichText::new("Plugin not found").color(theme::colors().error));
                } else if d.host.as_ref().is_some_and(HostedPlugin::is_faulted) {
                    ui.label(RichText::new("Plugin bypassed").color(theme::colors().error));
                }
                if let Some(err) = &d.native_error {
                    ui.label(RichText::new(err).color(theme::colors().error));
                }

                let params = d
                    .info
                    .as_ref()
                    .map(|i| i.parameters.as_slice())
                    .unwrap_or(&[]);
                if params.len() > 8 {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(dim("Filter"));
                        ui.add(
                            egui::TextEdit::singleline(&mut d.search).desired_width(f32::INFINITY),
                        );
                    });
                }

                ui.separator();
                let filter = d.search.trim().to_ascii_lowercase();
                let visible: Vec<_> = params
                    .iter()
                    .filter(|p| !p.bypass)
                    .filter(|p| filter.is_empty() || p.name.to_ascii_lowercase().contains(&filter))
                    .collect();

                if visible.is_empty() {
                    ui.label(dim("No parameters"));
                } else {
                    let mut live_edits: Vec<(u32, f64)> = Vec::new();
                    egui::ScrollArea::vertical()
                        .max_height(340.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("plugin-params-grid")
                                .num_columns(3)
                                .spacing([8.0, 6.0])
                                .show(ui, |ui| {
                                    for p in &visible {
                                        let mut val =
                                            d.spec.params.get(&p.id).copied().unwrap_or(p.default);
                                        let name_lbl = ui
                                            .add_sized(
                                                [120.0, 18.0],
                                                egui::Label::new(&p.name).truncate(),
                                            )
                                            .on_hover_text(&p.name);
                                        let _ = name_lbl;

                                        let resp = if p.step_count == 1 {
                                            let mid = (p.min + p.max) * 0.5;
                                            let mut checked = val >= mid;
                                            let r = ui.checkbox(&mut checked, "");
                                            if r.changed() {
                                                val = if checked { p.max } else { p.min };
                                            }
                                            r
                                        } else {
                                            let mut slider =
                                                egui::Slider::new(&mut val, p.min..=p.max)
                                                    .show_value(false);
                                            if p.step_count > 1 && p.step_count <= 24 {
                                                let step =
                                                    (p.max - p.min) / f64::from(p.step_count);
                                                if step > 0.0 {
                                                    slider = slider.step_by(step);
                                                }
                                            }
                                            ui.add(slider)
                                        };

                                        if resp.changed() {
                                            d.spec.params.insert(p.id, val);
                                            d.dirty_params.insert(p.id, val);
                                            live_edits.push((p.id, val));
                                            if p.step_count == 1 {
                                                finished_drag = true;
                                            }
                                        }
                                        if resp.dragged() {
                                            d.dragging = true;
                                        }
                                        if resp.drag_stopped() {
                                            d.dragging = false;
                                            finished_drag = true;
                                        }

                                        let shown = d
                                            .displays
                                            .get(&p.id)
                                            .filter(|s| !s.is_empty())
                                            .cloned()
                                            .unwrap_or_else(|| {
                                                if p.units.is_empty() {
                                                    format!("{val:.2}")
                                                } else {
                                                    format!("{val:.2} {}", p.units)
                                                }
                                            });
                                        ui.add_sized(
                                            [76.0, 18.0],
                                            egui::Label::new(dim(&shown)).truncate(),
                                        );
                                        ui.end_row();
                                    }
                                });
                        });
                    if !live_edits.is_empty()
                        && let Some(host) = d.host.as_mut()
                    {
                        for (id, _, text) in host.set_params(&live_edits) {
                            d.displays.insert(id, text);
                        }
                    }
                }
            });

        if let Some(on) = toggle_on {
            commits.push(d.commit_request(Some(on), &BTreeMap::new(), None, false));
        }
        if do_reset {
            d.spec.params.clear();
            d.spec.state = None;
            d.dirty_params.clear();
            d.dirty_state = None;
            d.last_edit = None;
            if let Some(info) = &d.info {
                let was_native = d.native_open;
                if let Some(host) = d.host.as_mut() {
                    host.close_editor();
                }
                let mut fresh = HostedPlugin::open_info(info, &d.spec, 48_000, 2, UI_BLOCK);
                d.displays.clear();
                for (id, _, text) in fresh.get_params() {
                    d.displays.insert(id, text);
                }
                if was_native {
                    d.native_open = fresh.open_editor(&title).is_ok();
                }
                d.host = Some(fresh);
            }
            commits.push(d.commit_request(None, &BTreeMap::new(), None, true));
        }
        if toggle_native && let Some(host) = d.host.as_mut() {
            d.native_error = None;
            if d.native_open {
                host.close_editor();
                d.native_open = false;
            } else {
                match host.open_editor(&title) {
                    Ok(()) => d.native_open = true,
                    Err(_) => d.native_error = Some("Native UI unavailable".into()),
                }
            }
        }
        if finished_drag && !d.dirty_params.is_empty() {
            let params = std::mem::take(&mut d.dirty_params);
            let state = d
                .host
                .as_mut()
                .map(|h| h.get_state())
                .filter(|b| !b.is_empty())
                .map(|b| vidcut_core::plugins::encode_base64(&b));
            if let Some(s) = &state {
                d.spec.state = Some(s.clone());
            }
            commits.push(d.commit_request(None, &params, state.as_deref(), false));
        }
        if !open && (!d.dirty_params.is_empty() || d.dirty_state.is_some()) {
            let params = std::mem::take(&mut d.dirty_params);
            let state = d.dirty_state.take();
            commits.push(d.commit_request(None, &params, state.as_deref(), false));
        }
        for (method, params) in commits {
            self.send(method, params);
        }
        if open {
            self.timeline.plugin = Some(d);
        }
    }
}

pub(super) fn plugin_category_menu(
    ui: &mut egui::Ui,
    groups: &[(String, Vec<PluginInfo>)],
    mut pick: impl FnMut(&PluginInfo),
) {
    if groups.is_empty() {
        ui.add_enabled(false, egui::Button::new("No Audio Plugins"));
        return;
    }
    for (category, plugins) in groups {
        ui.menu_button(category, |ui| {
            for info in plugins {
                let label = format!("{} ({})", info.name, info.format.label());
                if ui.button(label).clicked() {
                    pick(info);
                    ui.close();
                }
            }
        });
    }
}
