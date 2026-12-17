use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use vidcut_project::model::SheetId;

use eframe::egui::{self, RichText};
use serde_json::json;
use vidcut_project::model::{
    AudioPlugin, BusOrTrack, ClipId, Insert, PluginFormat, Project, Tracks,
};
use vidcut_project::plugins::{CATEGORIES, PluginCatalog, PluginInfo, PluginParamInfo};
use vidcut_settings::preferences::AudioPluginPrefs;

use super::inserts::CopiedEffect;
use crate::bridge::Answer;
use crate::bridge::{self, NativeAsk, PluginAsk, PluginNews};
use crate::number::slider;
use crate::theme;
use crate::workspace::{Workspace, dim, wake};

const NATIVE_DEBOUNCE: Duration = Duration::from_millis(250);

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
            if let Ok(p) = crate::bridge::ask().preferences() {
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
        if let Ok(p) = crate::bridge::ask().preferences() {
            self.prefs = p.audio_plugins;
            self.prefs_loaded = true;
        }
    }

    pub(super) fn start_scan(&mut self, ctx: &egui::Context, clear_failed: bool) {
        if self.scanning.is_some() {
            return;
        }
        self.reload_prefs();
        self.scanning = Some(bridge::ask().scan_plugins(&self.prefs, clear_failed, wake(ctx)));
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
pub(super) enum PluginTarget {
    Clip { clip: ClipId, index: usize },
    Insert { track: BusOrTrack, n: usize },
}

pub(super) struct PluginDialog {
    target: PluginTarget,
    spec: AudioPlugin,
    info: Option<PluginInfo>,
    sample_rate: u32,
    channels: u16,
    disabled: bool,
    started: bool,
    loading: bool,
    faulted: bool,
    has_editor: bool,
    want_native: Option<bool>,
    cmd_tx: Option<Sender<PluginAsk>>,
    evt_rx: Option<Receiver<PluginNews>>,
    params: Vec<PluginParamInfo>,
    values: BTreeMap<u32, (f64, String)>,
    search: String,
    native: Option<NativeAsk>,
    native_open: bool,
    native_error: Option<String>,
    dragging: bool,
    pending_commit: Option<BTreeMap<u32, f64>>,
    dirty_params: BTreeMap<u32, f64>,
    dirty_state: Option<String>,
    last_edit: Option<Instant>,
    sent: Vec<Answer>,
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
        self.leave_native();
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.send(PluginAsk::Shutdown);
        }
    }
}

impl PluginDialog {
    fn open(
        target: PluginTarget,
        spec: AudioPlugin,
        catalog: Option<&PluginCatalog>,
        prefs: &AudioPluginPrefs,
        sample_rate: u32,
        channels: u16,
        native: Option<bool>,
    ) -> Self {
        let format_on = match spec.format {
            PluginFormat::Vst3 => prefs.vst3,
            PluginFormat::Au => prefs.au,
            PluginFormat::Clap => prefs.clap,
        };
        let disabled = !format_on
            || prefs
                .disabled
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&spec.id));
        let info = catalog.and_then(|c| c.find(spec.format, &spec.id)).cloned();
        let loading = !disabled && info.is_some();
        Self {
            target,
            spec,
            info,
            sample_rate: sample_rate.max(8_000),
            channels: channels.max(1),
            disabled,
            started: false,
            loading,
            faulted: disabled,
            has_editor: false,
            want_native: native,
            cmd_tx: None,
            evt_rx: None,
            params: Vec::new(),
            values: BTreeMap::new(),
            search: String::new(),
            native: None,
            native_open: false,
            native_error: None,
            dragging: false,
            pending_commit: None,
            dirty_params: BTreeMap::new(),
            dirty_state: None,
            last_edit: None,
            sent: Vec::new(),
        }
    }

    fn title(&self) -> String {
        format!(
            "{} ({})",
            self.spec.display_name(),
            self.spec.format.label()
        )
    }

    fn leave_native(&mut self) -> bool {
        self.native_open = false;
        match self.native.take() {
            Some(ask) => {
                ask.wanted.store(false, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    fn asked(&self, ask: &NativeAsk) -> bool {
        (self.native.as_ref()).is_some_and(|now| Arc::ptr_eq(&now.wanted, &ask.wanted))
    }

    fn ask_native(&mut self) -> NativeAsk {
        let ask = NativeAsk {
            title: self.title(),
            wanted: Arc::new(AtomicBool::new(true)),
        };
        self.native = Some(ask.clone());
        ask
    }

    fn set_native(&mut self, native: bool) {
        self.want_native = Some(native);
        let Some(tx) = self.cmd_tx.clone() else {
            return;
        };
        self.native_error = None;
        if native && self.native.is_none() {
            let _ = tx.send(PluginAsk::OpenNative(self.ask_native()));
        } else if !native && self.leave_native() {
            let _ = tx.send(PluginAsk::CloseNative);
        }
    }

    fn reset_host(&mut self) {
        let Some(tx) = self.cmd_tx.clone() else {
            return;
        };
        let native = self.leave_native().then(|| self.ask_native());
        let spec = self.spec.clone();
        let _ = tx.send(PluginAsk::Reset { spec, native });
    }

    fn ensure_started(&mut self, ctx: &egui::Context) {
        if self.started || self.disabled {
            return;
        }
        self.started = true;
        let Some(info) = self.info.clone() else {
            return;
        };
        let native = (self.want_native == Some(true)).then(|| self.ask_native());
        let format = (self.sample_rate, self.channels);
        let opened = bridge::ask().open_plugin(info, self.spec.clone(), format, native, wake(ctx));
        if let Some((asks, news)) = opened {
            self.cmd_tx = Some(asks);
            self.evt_rx = Some(news);
        } else {
            self.loading = false;
            self.faulted = true;
        }
    }

    fn drain_events(
        &mut self,
        tracks: &Tracks,
        commits: &mut Vec<(&'static str, serde_json::Value)>,
    ) {
        let mut events = Vec::new();
        if let Some(rx) = &self.evt_rx {
            while let Ok(evt) = rx.try_recv() {
                events.push(evt);
            }
        }
        for evt in events {
            match evt {
                PluginNews::Ready {
                    faulted,
                    has_editor,
                    params,
                    values,
                } => {
                    self.loading = false;
                    self.faulted = faulted;
                    self.has_editor = has_editor;
                    self.params = params;
                    self.values
                        .retain(|id, _| self.dirty_params.contains_key(id));
                    self.show_values(values);
                }
                PluginNews::Values(values) => self.show_values(values),
                PluginNews::StateCaptured { params, state } => {
                    self.pending_commit = None;
                    if let Some(s) = &state {
                        self.spec.state = Some(s.clone());
                    }
                    commits.push(self.commit_request(
                        tracks,
                        None,
                        &params,
                        state.as_deref(),
                        false,
                    ));
                }
                PluginNews::NativeOpened(ask, opened) => {
                    if self.asked(&ask) {
                        self.native_open = opened;
                        self.native_error = (!opened).then(|| "Native UI Unavailable".into());
                        if !opened {
                            self.leave_native();
                        }
                    }
                }
                PluginNews::NativeClosed(ask) => {
                    if self.asked(&ask) {
                        self.leave_native();
                    }
                }
                PluginNews::Edited { edits, state } => {
                    for (id, val, disp) in edits {
                        self.spec.params.insert(id, val);
                        self.values.insert(id, (val, disp));
                        self.dirty_params.insert(id, val);
                        self.last_edit = Some(Instant::now());
                    }
                    if let Some(s) = state {
                        self.spec.state = Some(s.clone());
                        self.dirty_state = Some(s);
                        self.last_edit = Some(Instant::now());
                    }
                }
            }
        }
    }

    fn show_values(&mut self, values: Vec<(u32, f64, String)>) {
        for (id, value, text) in values {
            let edited = self.dirty_params.get(&id).copied().or_else(|| {
                let pending = self.pending_commit.as_ref()?;
                pending.get(&id).copied()
            });
            self.values.insert(id, (edited.unwrap_or(value), text));
        }
    }

    pub(super) fn on_insert(&self) -> bool {
        matches!(self.target, PluginTarget::Insert { .. })
    }

    pub(super) fn on_clip(&self) -> bool {
        matches!(self.target, PluginTarget::Clip { .. })
    }

    fn current<'a>(&self, p: &'a Project, sheet_id: &SheetId) -> Option<&'a AudioPlugin> {
        match &self.target {
            PluginTarget::Clip { clip, index } => p
                .clip(sheet_id, *clip)
                .and_then(|c| c.clip.audio.as_ref())
                .and_then(|a| a.plugins.get(*index)),
            PluginTarget::Insert { track, n } => match track {
                BusOrTrack::Track(id) => p
                    .tracks(sheet_id)
                    .by_id(*id)
                    .map(|t| t.head.inserts.as_slice()),
                BusOrTrack::Bus(id) => p.stored_bus(*id).map(|b| b.inserts.as_slice()),
            }
            .and_then(|list| n.checked_sub(1).and_then(|k| list.get(k)))
            .and_then(|i| match i {
                Insert::Plugin(plug) => Some(plug),
                _ => None,
            }),
        }
    }

    fn same_plugin(&self, other: &AudioPlugin) -> bool {
        self.spec.format == other.format && self.spec.id.eq_ignore_ascii_case(&other.id)
    }

    fn paste_settings(
        &mut self,
        tracks: &Tracks,
        copied: &AudioPlugin,
    ) -> Option<(&'static str, serde_json::Value)> {
        if !self.same_plugin(copied) {
            return None;
        }
        self.spec.params = copied.params.clone();
        self.spec.state = copied.state.clone();
        self.dirty_params.clear();
        self.dirty_state = None;
        self.last_edit = None;
        self.pending_commit = None;
        if self.spec.params.is_empty() && self.spec.state.is_none() {
            self.reset_host();
        } else if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(PluginAsk::Sync(self.spec.clone()));
        }
        Some(self.commit_request(
            tracks,
            None,
            &self.spec.params,
            self.spec.state.as_deref(),
            true,
        ))
    }

    fn sends(&mut self) -> bool {
        let sends = !self.sent.is_empty();
        self.sent.retain(|answer| answer.take().is_none());
        sends
    }

    fn sync_from_project(&mut self, latest: &AudioPlugin) {
        if self.dragging
            || self.pending_commit.is_some()
            || self.last_edit.is_some()
            || self.spec == *latest
        {
            return;
        }
        self.spec = latest.clone();
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(PluginAsk::Sync(latest.clone()));
        }
    }

    fn commit_request(
        &self,
        tracks: &Tracks,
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
                let place = track.place(tracks);
                if on.is_some() && params.is_empty() && state.is_none() && !reset {
                    return (
                        "insert.set",
                        json!({ "track": place, "insert": n, "on": on }),
                    );
                }
                (
                    "insert.set",
                    json!({ "track": place, "insert": n, "plugin": serde_json::Value::Object(change) }),
                )
            }
        }
    }
}

impl Workspace {
    pub(crate) fn open_clip_plugin(
        &mut self,
        clip: ClipId,
        index: usize,
        native: Option<bool>,
    ) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let c = p
            .clip(&p.open_sheet(), clip)
            .ok_or_else(|| format!("no clip {clip}"))?;
        let plug = c
            .audio
            .as_ref()
            .and_then(|a| a.plugins.get(index))
            .ok_or_else(|| format!("{clip} has no audio plugin {index}"))?
            .clone();
        let target = PluginTarget::Clip { clip, index };
        if let Some(d) = self.sound.plugin.as_mut()
            && d.target == target
            && d.same_plugin(&plug)
        {
            if let Some(open) = native {
                d.set_native(open);
            }
            return Ok(());
        }
        let rate = p.flat_settings().sample_rate.max(8_000);
        let ch = (p.find_clip(&p.open_sheet(), clip))
            .map_or(2, |(ti, _)| {
                p.tracks(&p.open_sheet()).at(ti).format.channels() as u16
            })
            .max(1);
        self.sound.plugin = Some(PluginDialog::open(
            target,
            plug,
            self.sound.plugins.catalog.as_ref(),
            &self.sound.plugins.prefs,
            rate,
            ch,
            native,
        ));
        Ok(())
    }

    pub(crate) fn plugin_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.sound.plugin.take() else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(latest) = d.current(&p, sheet_id).cloned() else {
            return;
        };
        let tracks = p.tracks(sheet_id);
        if !d.same_plugin(&latest) {
            return;
        }
        d.ensure_started(ctx);
        let mut commits: Vec<(&'static str, serde_json::Value)> = Vec::new();
        let sends = d.sends();
        if !sends {
            d.sync_from_project(&latest);
        }
        d.drain_events(tracks, &mut commits);

        if d.loading || d.pending_commit.is_some() || d.last_edit.is_some() || sends {
            ctx.request_repaint_after(bridge::NATIVE_POLL);
        }
        let native_ready =
            !d.native_open || d.last_edit.is_some_and(|t| t.elapsed() >= NATIVE_DEBOUNCE);
        if native_ready
            && !d.dragging
            && d.pending_commit.is_none()
            && (!d.dirty_params.is_empty() || d.dirty_state.is_some())
        {
            let params = std::mem::take(&mut d.dirty_params);
            let state = d.dirty_state.take();
            d.last_edit = None;
            commits.push(d.commit_request(tracks, None, &params, state.as_deref(), false));
        }

        let title = d.title();
        let mut open = true;
        let mut toggle_on = None;
        let mut do_reset = false;
        let mut toggle_native = false;
        let mut finished_drag = false;
        let mut do_copy = false;
        let mut do_paste = false;
        let can_paste = matches!(
            &self.sound.mixer.copied_effect,
            Some(CopiedEffect::Plugin(copied)) if d.same_plugin(copied)
        );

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
                    if d.has_editor {
                        let label = if d.native_open {
                            "Close Plugin UI"
                        } else {
                            "Plugin UI"
                        };
                        if ui.button(label).clicked() {
                            toggle_native = true;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button(egui_phosphor::regular::DOTS_THREE, |ui| {
                            if ui.button("Copy").clicked() {
                                do_copy = true;
                                ui.close();
                            }
                            if ui
                                .add_enabled(can_paste, egui::Button::new("Paste"))
                                .clicked()
                            {
                                do_paste = true;
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text("Options");
                        if let Some(vendor) = d
                            .info
                            .as_ref()
                            .map(|i| i.vendor.as_str())
                            .filter(|v| !v.is_empty())
                        {
                            ui.label(dim(vendor));
                        }
                    });
                });

                if d.disabled {
                    ui.label(RichText::new("Plugin Disabled").color(theme::colors().error));
                } else if d.info.is_none() {
                    ui.label(RichText::new("Plugin Not Found").color(theme::colors().error));
                } else if d.faulted {
                    ui.label(RichText::new("Plugin Bypassed").color(theme::colors().error));
                } else if d.loading {
                    ui.label(dim("Loading..."));
                }
                if let Some(err) = &d.native_error {
                    ui.label(RichText::new(err).color(theme::colors().error));
                }

                let params = match d.info.as_ref() {
                    Some(info) if d.params.is_empty() => info.parameters.as_slice(),
                    _ => d.params.as_slice(),
                };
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
                    ui.label(dim("No Parameters"));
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
                                        let mut val = match d.values.get(&p.id) {
                                            Some((value, _)) => *value,
                                            None => (d.spec.params.get(&p.id).copied())
                                                .unwrap_or(p.default),
                                        };
                                        let name_lbl = ui
                                            .add_sized(
                                                [120.0, 18.0],
                                                egui::Label::new(&p.name).truncate(),
                                            )
                                            .on_hover_text(&p.name);
                                        let _ = name_lbl;

                                        let resp = if p.read_only {
                                            ui.label("")
                                        } else if p.step_count == 1 {
                                            let mid = (p.min + p.max) * 0.5;
                                            let mut checked = val >= mid;
                                            let r = ui.checkbox(&mut checked, "");
                                            if r.changed() {
                                                val = if checked { p.max } else { p.min };
                                            }
                                            r
                                        } else {
                                            let mut slider =
                                                slider(&mut val, p.min..=p.max).show_value(false);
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
                                            if let Some((shown, _)) = d.values.get_mut(&p.id) {
                                                *shown = val;
                                            }
                                            live_edits.push((p.id, val));
                                            if p.step_count == 1
                                                || (!resp.dragged() && !resp.drag_stopped())
                                            {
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
                                            .values
                                            .get(&p.id)
                                            .map(|(_, text)| text.clone())
                                            .filter(|s| !s.is_empty())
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
                        && let Some(tx) = &d.cmd_tx
                    {
                        let _ = tx.send(PluginAsk::SetParams(live_edits));
                    }
                }
            });

        if do_copy {
            self.sound.mixer.copied_effect = Some(CopiedEffect::Plugin(d.spec.clone()));
        }
        if do_paste
            && let Some(CopiedEffect::Plugin(copied)) = self.sound.mixer.copied_effect.clone()
            && let Some(commit) = d.paste_settings(tracks, &copied)
        {
            commits.push(commit);
        }
        if let Some(on) = toggle_on {
            commits.push(d.commit_request(tracks, Some(on), &BTreeMap::new(), None, false));
        }
        if do_reset {
            d.spec.params.clear();
            d.spec.state = None;
            d.dirty_params.clear();
            d.dirty_state = None;
            d.last_edit = None;
            d.pending_commit = None;
            d.reset_host();
            commits.push(d.commit_request(tracks, None, &BTreeMap::new(), None, true));
        }
        if toggle_native {
            d.set_native(!d.native_open);
        }
        if finished_drag && !d.dirty_params.is_empty() {
            let params = std::mem::take(&mut d.dirty_params);
            d.dirty_state = None;
            d.last_edit = None;
            if !d.faulted
                && let Some(tx) = &d.cmd_tx
            {
                (d.pending_commit.get_or_insert_default()).extend(params.clone());
                let _ = tx.send(PluginAsk::CaptureState(params));
            } else {
                commits.push(d.commit_request(tracks, None, &params, None, false));
            }
        }
        if !open {
            let mut params = std::mem::take(&mut d.dirty_params);
            if let Some(pending) = d.pending_commit.take() {
                for (k, v) in pending {
                    params.entry(k).or_insert(v);
                }
            }
            let state = d.dirty_state.take();
            if !params.is_empty() || state.is_some() {
                commits.push(d.commit_request(tracks, None, &params, state.as_deref(), false));
            }
        }
        for (method, params) in commits {
            let params = self.linked(method, params);
            d.sent.push(self.live.request_answered(method, params));
        }
        if open {
            self.sound.plugin = Some(d);
        }
    }
}

pub(crate) fn plugin_category_menu(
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

impl crate::sound::SoundUi {
    pub(crate) fn plugins_frame(&mut self, ctx: &egui::Context) {
        self.plugins.ensure_loaded(ctx);
    }

    pub(super) fn open_insert_plugin(
        &mut self,
        track: BusOrTrack,
        n: usize,
        spec: AudioPlugin,
        sample_rate: u32,
        channels: u16,
        native: Option<bool>,
    ) {
        let target = PluginTarget::Insert { track, n };
        if let Some(d) = self.plugin.as_mut()
            && d.target == target
            && d.same_plugin(&spec)
        {
            if let Some(open) = native {
                d.set_native(open);
            }
            return;
        }
        self.plugin = Some(PluginDialog::open(
            target,
            spec,
            self.plugins.catalog.as_ref(),
            &self.plugins.prefs,
            sample_rate,
            channels,
            native,
        ));
    }

    pub(super) fn close_plugin(&mut self) {
        if self.plugin.as_ref().is_some_and(|d| d.on_clip()) {
            self.plugin = None;
        }
    }

    pub(super) fn plugin_open(&self) -> bool {
        self.plugin.as_ref().is_some_and(|d| d.on_clip())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog_for(target: PluginTarget, id: &str, format: PluginFormat) -> PluginDialog {
        let spec = AudioPlugin {
            format,
            id: id.into(),
            name: "Test".into(),
            on: true,
            params: BTreeMap::from([(1, 0.25)]),
            state: Some("b2xk".into()),
        };
        PluginDialog::open(
            target,
            spec,
            None,
            &AudioPluginPrefs::default(),
            48_000,
            2,
            None,
        )
    }

    #[test]
    fn plugin_paste_settings_replaces_same_plugin_and_rejects_mismatch() {
        let mut ids = vidcut_project::model::NextIds::first();
        let a1 = ids.alloc_track();
        let a2 = ids.alloc_track();
        let tracks = Tracks::from(vec![
            vidcut_project::model::Track::new(a1, vidcut_project::model::TrackKind::Audio),
            vidcut_project::model::Track::new(a2, vidcut_project::model::TrackKind::Audio),
        ]);
        let mut dst = dialog_for(
            PluginTarget::Insert {
                track: BusOrTrack::Track(a2),
                n: 1,
            },
            "com.example.eq",
            PluginFormat::Vst3,
        );
        let other = AudioPlugin {
            format: PluginFormat::Clap,
            id: "com.example.eq".into(),
            name: "Test".into(),
            on: true,
            params: BTreeMap::from([(2, 0.9)]),
            state: None,
        };
        assert!(dst.paste_settings(&tracks, &other).is_none());

        let copied = AudioPlugin {
            format: PluginFormat::Vst3,
            id: "COM.EXAMPLE.EQ".into(),
            name: "Test".into(),
            on: false,
            params: BTreeMap::from([(2, 0.75)]),
            state: Some("bmV3".into()),
        };
        let (method, body) = dst.paste_settings(&tracks, &copied).unwrap();
        assert_eq!(method, "insert.set");
        assert_eq!(
            body,
            json!({
                "track": "A2",
                "insert": 1,
                "plugin": {
                    "reset": true,
                    "params": { "2": 0.75 },
                    "state": "bmV3",
                },
            })
        );
        assert_eq!(dst.spec.params, BTreeMap::from([(2, 0.75)]));
        assert_eq!(dst.spec.state.as_deref(), Some("bmV3"));
    }

    #[test]
    fn plugin_paste_default_clip_settings_resets_clip_plugin() {
        let tracks = Tracks::default();
        let mut dst = dialog_for(
            PluginTarget::Clip {
                clip: vidcut_project::model::NextIds::first().alloc_clip(),
                index: 0,
            },
            "com.example.comp",
            PluginFormat::Clap,
        );
        let empty = AudioPlugin {
            format: PluginFormat::Clap,
            id: "com.example.comp".into(),
            name: "Comp".into(),
            on: true,
            params: BTreeMap::new(),
            state: None,
        };
        let (method, body) = dst.paste_settings(&tracks, &empty).unwrap();
        assert_eq!(method, "plugins.reset");
        assert_eq!(body, json!({ "clip": "c1", "plugin": 0 }));
    }
}
