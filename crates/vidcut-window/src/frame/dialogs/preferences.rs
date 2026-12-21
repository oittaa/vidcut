use crate::bridge;
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use serde_json::Value;
use vidcut_commands::{ProjectCommand, Request};
use vidcut_project::render_cache::{CacheCodec, ProxyCodec};
use vidcut_project::speech::SpeechService;
use vidcut_project::time::TimeSpec;
use vidcut_settings::preferences::{
    AppearancePatch, AudioPluginPrefsPatch, CacheLimit, CachePatch, CameraRawPrefsPatch,
    ColorPrefsPatch, EditingPatch, GpuPatch, LutPrefsPatch, PlaybackFilesPatch, PlayerPatch,
    PreferencesPatch, ProxiesPatch, RenderCachePatch, ServicesPatch, SwitchingClips,
    ThumbnailsPatch,
};
use vidcut_settings::shortcuts::{
    Action, Bindings, Combo, Custom, Group, Keys, Panel, SHORTCUTS, Shortcut,
};

use crate::controls::dialog;
use crate::controls::dialog::near_center;
use crate::controls::number::Number;
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use crate::panels::export::{Ask, Picked};

#[derive(Clone)]
struct Capture {
    action: Action,
    slot: Option<usize>,
    taken: Option<String>,
}

#[derive(Default)]
pub(super) struct PreferencesUi {
    pub(super) open: bool,
    ask: Option<Ask>,
    state: Option<Value>,
    error: Option<String>,
    limit: String,
    larger_w: String,
    larger_h: String,
    mbps: String,
    size: String,
    after_secs: String,
    glide: String,
    still: String,
    fast_nudge: String,
    pre_roll: String,
    post_roll: String,
    pre_shadow: String,
    post_shadow: String,
    folders: [String; 2],
    player_memory: String,
    video_memory: String,
    shuttle_step: String,
    audio_outputs: Option<Result<Vec<vidcut_project::playback::OutputDevice>, String>>,
    listing: Option<Ask>,
    importing: Option<Picked>,
    choosing_folder: Option<(Folder, Picked)>,
    adding_lut_folder: Option<Picked>,
    reveal: Vec<PathBuf>,
    lut_folder: Option<PathBuf>,
    adding_plugin_folder: Option<Picked>,
    plugin_folder: Option<PathBuf>,
    braw_sdk: String,
    confirm_reset: bool,
    reset_saved: bool,
    reset_keep: bool,
    keys: [String; 2],
    keyed: Option<Request>,
    resetting: Option<Ask>,
    forgotten: Option<crate::frame::workspace::ViewState>,
    fillers: crate::panels::text::fillers::FillerEditor,
    page: Page,
    key_search: String,
    capture: Option<Capture>,
    confirm_keys: bool,
    pub(super) keys_open: bool,
    keys_window: crate::frame::window::Tool,
    pub(super) key_sets: super::key_sets::KeySetsUi,
    keyboard: crate::frame::keyboard::KeyboardUi,
}

impl PreferencesUi {
    pub(super) fn capturing(&self) -> bool {
        self.capture.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folder {
    Files,
    RenderCache,
}

impl Folder {
    const ALL: [Self; 2] = [Self::Files, Self::RenderCache];

    fn key(self) -> &'static str {
        match self {
            Self::Files => "folder",
            Self::RenderCache => "render_cache",
        }
    }

    fn saved(self, preferences: &Value) -> &str {
        preferences["playback_files"][self.key()]
            .as_str()
            .unwrap_or_default()
    }

    fn patch(self, path: &Path) -> PreferencesPatch {
        let playback_files = match self {
            Self::Files => PlaybackFilesPatch {
                folder: Some(path.to_path_buf()),
                ..Default::default()
            },
            Self::RenderCache => PlaybackFilesPatch {
                render_cache: Some(path.to_path_buf()),
                ..Default::default()
            },
        };
        PreferencesPatch {
            playback_files: Some(playback_files),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    General,
    Editing,
    Color,
    Gpu,
    Memory,
    Sound,
    AudioPlugins,
    Cache,
    Proxies,
    Services,
    Fillers,
}

const PAGES: [(Page, &str, &str); 11] = [
    (Page::General, icon::GEAR_SIX, "General"),
    (Page::Editing, icon::SCISSORS, "Editing"),
    (Page::Color, icon::PALETTE, "Color"),
    (Page::Gpu, icon::GRAPHICS_CARD, "GPU"),
    (Page::Memory, icon::MEMORY, "Memory"),
    (Page::Sound, icon::SPEAKER_HIGH, "Sound"),
    (
        Page::AudioPlugins,
        icon::SLIDERS_HORIZONTAL,
        "Audio Plugins",
    ),
    (Page::Cache, icon::DATABASE, "Cache"),
    (Page::Proxies, icon::FILM_STRIP, "Proxies"),
    (Page::Services, icon::CLOUD, "Services"),
    (Page::Fillers, icon::CHAT_TEXT, "Filler Words"),
];

const KEYS: crate::frame::window::Separate = crate::frame::window::Separate {
    title: "Keyboard Customization",
    file: "window-keys.json",
    size: [560.0, 640.0],
};

const LABEL: f32 = 140.0;
const SIDEBAR: f32 = 150.0;
const PAGE: f32 = 500.0;

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Plain,
    Gb,
}

struct NumberField<'a> {
    label: egui::Id,
    saved: u64,
    range: std::ops::RangeInclusive<u64>,
    unit: Unit,
    enabled: bool,
    refusal: &'a str,
}

impl NumberField<'_> {
    fn show(self, ui: &mut egui::Ui, text: &mut String, error: &mut Option<String>) -> Option<u64> {
        let r = ui
            .add_enabled(
                self.enabled,
                egui::TextEdit::singleline(text).desired_width(56.0),
            )
            .labelled_by(self.label);
        if r.changed() {
            text.retain(|c| {
                c.is_ascii_digit() || (self.unit == Unit::Gb && matches!(c, '.' | ','))
            });
        }
        if !r.lost_focus() {
            return None;
        }
        let frame = ui.ctx().cumulative_frame_nr();
        let key = r.id.with("lost focus");
        let before = ui.data_mut(|d| d.get_temp::<u64>(key));
        ui.data_mut(|d| d.insert_temp(key, frame));
        if before.is_some_and(|b| b + 1 == frame) {
            return None;
        }
        let typed = match self.unit {
            Unit::Plain => text.parse::<u64>().ok(),
            Unit::Gb => mb_of(text),
        };
        let shown = |n: u64| match self.unit {
            Unit::Plain => n.to_string(),
            Unit::Gb => gb(n),
        };
        match typed {
            Some(n) if self.range.contains(&n) => {
                *text = shown(n);
                (n != self.saved).then_some(n)
            }
            _ => {
                *error = Some(self.refusal.to_string());
                *text = shown(self.saved);
                None
            }
        }
    }
}

struct SecsField<'a> {
    label: egui::Id,
    saved: f64,
    range: std::ops::RangeInclusive<f64>,
    enabled: bool,
    refusal: &'a str,
}

impl SecsField<'_> {
    fn show(self, ui: &mut egui::Ui, text: &mut String, error: &mut Option<String>) -> Option<f64> {
        let r = ui
            .add_enabled(
                self.enabled,
                egui::TextEdit::singleline(text).desired_width(56.0),
            )
            .labelled_by(self.label);
        if r.changed() {
            text.retain(|c| c.is_ascii_digit() || matches!(c, '.' | ','));
        }
        if !r.lost_focus() {
            return None;
        }
        let frame = ui.ctx().cumulative_frame_nr();
        let key = r.id.with("lost focus");
        let before = ui.data_mut(|d| d.get_temp::<u64>(key));
        ui.data_mut(|d| d.insert_temp(key, frame));
        if before.is_some_and(|b| b + 1 == frame) {
            return None;
        }
        let typed = text
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite());
        match typed {
            Some(v) if self.range.contains(&v) => {
                *text = format_secs(v);
                ((v - self.saved).abs() > 1e-9).then_some(v)
            }
            _ => {
                *error = Some(self.refusal.to_string());
                *text = format_secs(self.saved);
                None
            }
        }
    }
}

fn format_secs(v: f64) -> String {
    let text = format!("{v:.3}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    trimmed.to_string()
}

fn gb(mb: u64) -> String {
    if mb.is_multiple_of(1024) {
        (mb / 1024).to_string()
    } else {
        let text = format!("{:.2}", mb as f64 / 1024.0);
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn about_gb(mb: u64) -> String {
    let gb = mb as f64 / 1024.0;
    if gb >= 10.0 {
        format!("{gb:.0}")
    } else {
        let text = format!("{gb:.1}");
        text.trim_end_matches(".0").to_string()
    }
}

fn mb_of(text: &str) -> Option<u64> {
    let gb: f64 = text.replace(',', ".").parse().ok()?;
    (gb.is_finite() && gb >= 0.0).then(|| (gb * 1024.0).round() as u64)
}

fn page(ui: &mut egui::Ui, title: &str, about: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.label(RichText::new(title).strong().size(18.0));
    if !about.is_empty() {
        dialog::note(ui, about);
    }
    ui.add_space(10.0);
    add(ui);
}

fn label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(dim(text))
}

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .min_col_width(LABEL)
        .spacing([12.0, 8.0])
        .show(ui, add);
}

fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(theme::colors().text_dim)
}

fn with_key(
    bindings: &Bindings,
    action: Action,
    slot: Option<usize>,
    combo: Combo,
) -> vidcut_base::Result<Custom> {
    let mut keys = bindings.keys(action).to_vec();
    match slot.and_then(|n| keys.get_mut(n)) {
        Some(key) => *key = combo,
        None => keys.push(combo),
    }
    bindings.set(action, &keys)
}

fn without_key(
    bindings: &Bindings,
    action: Action,
    slot: usize,
) -> Option<vidcut_base::Result<Custom>> {
    let mut keys = bindings.keys(action).to_vec();
    (slot < keys.len()).then(|| {
        keys.remove(slot);
        bindings.set(action, &keys)
    })
}

fn draft_keys(ui: &egui::Ui, state: &mut PreferencesUi, in_force: &Bindings) {
    if state.capturing() || ui.ctx().egui_wants_keyboard_input() {
        return;
    }
    let (mut undo, mut redo) = (0, 0);
    ui.input_mut(|i| {
        i.events.retain(
            |e| match crate::frame::shortcuts::owner(in_force, Panel::App, e) {
                Some((Action::Undo, _)) => {
                    undo += 1;
                    false
                }
                Some((Action::Redo, _)) => {
                    redo += 1;
                    false
                }
                _ => true,
            },
        )
    });
    for _ in 0..undo {
        state.key_sets.undo();
    }
    for _ in 0..redo {
        state.key_sets.redo();
    }
}

fn keys_page(ui: &mut egui::Ui, state: &mut PreferencesUi, in_force: &Bindings) -> bool {
    draft_keys(ui, state, in_force);
    let bindings = &state.key_sets.shown(in_force).clone();
    ui.spacing_mut().item_spacing.y = 8.0;
    super::key_sets::bar(ui, &mut state.key_sets, in_force);
    state.keyboard.show(ui, bindings);
    ui.add(
        egui::TextEdit::singleline(&mut state.key_search)
            .hint_text("Find an Action or a Key")
            .desired_width(f32::INFINITY),
    );
    let query = state.key_search.trim().to_lowercase();
    dialog::form(ui, "preferences-keys", |ui| {
        for group in Group::ALL {
            let rows: Vec<&Shortcut> = SHORTCUTS
                .iter()
                .filter(|s| s.group == group && matches!(s.keys, Keys::Own(..)))
                .filter(|s| super::help::matches(s, &query, bindings))
                .collect();
            if rows.is_empty() {
                continue;
            }
            ui.vertical(|ui| super::help::heading(ui, group.title()));
            ui.end_row();
            for s in rows {
                if let Keys::Own(action, _) = s.keys {
                    dialog::tall_row(ui, s.title, |ui| {
                        key_row(ui, state, bindings, in_force, action)
                    });
                }
            }
        }
    });
    let mut close = super::key_sets::close_row(ui, &mut state.key_sets);
    dialog::footer(ui, |ui| {
        if state.key_sets.drafting() || bindings.any_custom() {
            if dialog::main_button(ui, "Save", true) {
                state.key_sets.save(in_force);
            }
            if ui.button("Cancel").clicked() {
                close |= state.key_sets.may_close();
            }
        } else if ui.button("Close").clicked() {
            close = true;
        }
        if state.confirm_keys {
            if dialog::main_button(ui, "Reset All Keys", true) {
                let all = bindings.reset(None);
                state.key_sets.change(in_force, all);
                state.capture = None;
                state.confirm_keys = false;
            }
            if ui.button("Cancel").clicked() {
                state.confirm_keys = false;
            }
        } else if ui
            .add_enabled(bindings.any_custom(), egui::Button::new("Reset All Keys…"))
            .clicked()
        {
            state.confirm_keys = true;
        }
    });
    close
}

fn key_row(
    ui: &mut egui::Ui,
    state: &mut PreferencesUi,
    bindings: &Bindings,
    in_force: &Bindings,
    action: Action,
) {
    let capture = state.capture.clone().filter(|c| c.action == action);
    let keys = bindings.keys(action);
    ui.horizontal_wrapped(|ui| {
        for (slot, combo) in keys.iter().enumerate() {
            let replacing = capture.as_ref().is_some_and(|c| c.slot == Some(slot));
            if !replacing && ui.button(combo.shown()).clicked() {
                state.capture = Some(Capture {
                    action,
                    slot: Some(slot),
                    taken: None,
                });
            }
        }
        match &capture {
            Some(c) => {
                ui.label(RichText::new("Press a Key").strong());
                if let Some(slot) = c.slot
                    && ui.button("Remove").clicked()
                {
                    if let Some(custom) = without_key(bindings, action, slot) {
                        state.key_sets.change(in_force, custom);
                    }
                    state.capture = None;
                }
                if ui.button("Cancel").clicked() {
                    state.capture = None;
                }
            }
            None => {
                if keys.is_empty() {
                    ui.label(dim("No Key"));
                }
                if ui.button(icon::PLUS).on_hover_text("Add a Key").clicked() {
                    state.capture = Some(Capture {
                        action,
                        slot: None,
                        taken: None,
                    });
                }
                if bindings.is_custom(action) {
                    default_keys_button(ui, state, bindings, in_force, action);
                }
                conflict_button(ui, state, bindings, action);
            }
        }
    });
    if let Some(taken) = capture.and_then(|c| c.taken) {
        dialog::warn(ui, taken);
    }
}

fn conflict_button(
    ui: &mut egui::Ui,
    state: &mut PreferencesUi,
    bindings: &Bindings,
    action: Action,
) {
    let conflicting = bindings.conflicting(action);
    let Some(&first) = conflicting.first() else {
        return;
    };
    let mut others: Vec<&str> = Vec::new();
    for &combo in &conflicting {
        for other in bindings.owners(action.panel(), combo) {
            if other != action && !others.contains(&other.title()) {
                others.push(other.title());
            }
        }
    }
    let warn = RichText::new(icon::WARNING).color(ui.visuals().warn_fg_color);
    if ui
        .button(warn)
        .on_hover_text(format!("Also on {}", others.join(", ")))
        .clicked()
    {
        state.keyboard.select(first);
    }
}

fn default_keys_button(
    ui: &mut egui::Ui,
    state: &mut PreferencesUi,
    bindings: &Bindings,
    in_force: &Bindings,
    action: Action,
) {
    let shown: Vec<String> = bindings.set_keys(action).iter().map(Combo::shown).collect();
    let tip = match shown.is_empty() {
        true => "Default: No Key".to_string(),
        false => format!("Default: {}", shown.join(", ")),
    };
    if ui
        .button(icon::ARROW_COUNTER_CLOCKWISE)
        .on_hover_text(tip)
        .clicked()
    {
        let custom = bindings.reset(Some(action));
        state.key_sets.change(in_force, custom);
    }
}

impl Workspace {
    pub(crate) fn open_preferences(&mut self, ctx: &egui::Context) {
        self.dialogs.preferences.open = true;
        self.dialogs.preferences.ask = Some(Ask::send_request(
            &self.live,
            ctx,
            Request::Project(ProjectCommand::PreferencesGet {}),
        ));
        self.dialogs.preferences.listing = Some(Ask::send_request(
            &self.live,
            ctx,
            Request::Project(ProjectCommand::Doctor {}),
        ));
    }

    pub(crate) fn reread_preferences(&mut self, ctx: &egui::Context) {
        if self.dialogs.preferences.open && self.dialogs.preferences.ask.is_none() {
            self.dialogs.preferences.ask = Some(Ask::send_request(
                &self.live,
                ctx,
                Request::Project(ProjectCommand::PreferencesGet {}),
            ));
        }
    }

    pub(crate) fn capture_key(&mut self, ctx: &egui::Context) -> bool {
        if let Some(action) = self.pages.capturing() {
            let mut canceled = false;
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    if let egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        modifiers,
                        ..
                    } = e
                        && !modifiers.any()
                    {
                        canceled = true;
                        return false;
                    }
                    true
                });
            });
            if canceled {
                self.pages.end_capture(None);
                return true;
            }
            let in_force = self.snap.bindings.clone();
            let panel = action.panel();
            let caught = ctx.input_mut(|i| {
                let mut found = None;
                i.events.retain(|e| {
                    if found.is_none() {
                        found = crate::frame::shortcuts::caught(&in_force, panel, e);
                    }
                    !matches!(
                        e,
                        egui::Event::Key { .. }
                            | egui::Event::Text(_)
                            | egui::Event::Copy
                            | egui::Event::Cut
                            | egui::Event::Paste(_)
                    )
                });
                found
            });
            let Some((combo, owner)) = caught else {
                return true;
            };
            let had = in_force.keys(action).contains(&combo);
            let shared = || {
                in_force
                    .owners(panel, combo)
                    .into_iter()
                    .find(|o| *o != action)
            };
            if let Some(other) = owner.or_else(shared).filter(|o| *o != action && !had) {
                let why = format!("{} is used by {}", combo.shown(), other.title());
                self.pages.capture_failed(why);
                return true;
            }
            let mut keys = in_force.keys(action).to_vec();
            if keys.is_empty() {
                keys.push(combo);
            } else {
                keys[0] = combo;
            }
            keys.dedup();
            self.pages.end_capture(Some(Ask::send_request(
                &self.live,
                ctx,
                Request::Project(ProjectCommand::KeysSet { action, keys }),
            )));
            return true;
        }
        if self.dialogs.preferences.capture.is_none() {
            return false;
        }
        let in_force = self.snap.bindings.clone();
        let bindings = self.dialogs.preferences.key_sets.shown(&in_force).clone();
        let Some(capture) = &mut self.dialogs.preferences.capture else {
            return false;
        };
        let panel = capture.action.panel();
        let caught = ctx.input_mut(|i| {
            let mut found = None;
            i.events.retain(|e| {
                if found.is_none() {
                    found = crate::frame::shortcuts::caught(&bindings, panel, e);
                }
                !matches!(
                    e,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                )
            });
            found
        });
        let Some((combo, owner)) = caught else {
            return true;
        };
        let had = bindings.keys(capture.action).contains(&combo);
        let action = capture.action;
        let shared = || {
            let mut others = bindings.owners(panel, combo).into_iter();
            others.find(|o| *o != action)
        };
        if let Some(other) = owner
            .or_else(shared)
            .filter(|o| *o != capture.action && !had)
        {
            capture.taken = Some(format!("{} is used by {}", combo.shown(), other.title()));
            return true;
        }
        let custom = with_key(&bindings, capture.action, capture.slot, combo);
        self.dialogs.preferences.capture = None;
        self.dialogs.preferences.key_sets.change(&in_force, custom);
        true
    }

    pub(crate) fn keys_window(&mut self, ctx: &egui::Context) {
        if self.dialogs.preferences.keys_open {
            self.key_sets(ctx);
        }
        let owner = self.desk.main_window;
        let in_force = self.snap.bindings.clone();
        let state = &mut self.dialogs.preferences;
        if !state.keys_open {
            state.keys_window.close();
            state.capture = None;
            state.confirm_keys = false;
            state.key_sets.close();
            return;
        }
        let mut window = std::mem::take(&mut state.keys_window);
        let mut open = true;
        let hold = state.key_sets.drafting();
        let (close, asked) = crate::frame::window::held_window(
            ctx,
            &mut window,
            owner,
            &KEYS,
            &mut open,
            hold,
            |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| keys_page(ui, state, &in_force))
                    .inner
            },
        );
        if asked {
            state.key_sets.may_close();
        }
        if close == Some(true) {
            open = false;
            window.close();
        }
        state.keys_window = window;
        state.keys_open = open;
    }

    pub(crate) fn preferences_window(&mut self, ctx: &egui::Context) {
        self.reset_answered(ctx);
        self.reset_window(ctx);
        let project = self.project_folder();
        let ui_state = &mut self.dialogs.preferences;
        if !ui_state.open {
            return;
        }
        for path in ui_state.reveal.drain(..) {
            self.live.reveal_file(path);
        }
        if let Some(answer) = ui_state.ask.as_ref().and_then(Ask::take) {
            ui_state.ask = None;
            match answer {
                Ok(r) => {
                    let result = r.result.to_public_json(&r.track_names);
                    let p = &result["preferences"];
                    let n = |v: &Value| v.as_u64().unwrap_or(0).to_string();
                    ui_state.limit = match p["cache"]["limit"].as_str() {
                        Some("gb") => n(&p["cache"]["gb"]),
                        _ => n(&p["cache"]["percent"]),
                    };
                    let size = |key: &str, auto: &str| match p["player"][key].as_u64().unwrap_or(0)
                    {
                        0 => gb(result[auto].as_u64().unwrap_or(1024)),
                        mb => gb(mb),
                    };
                    ui_state.player_memory = size("memory_mb", "player_memory_auto_mb");
                    ui_state.video_memory = size("video_memory_mb", "player_video_memory_auto_mb");
                    ui_state.shuttle_step =
                        format_secs(p["player"]["shuttle_step"].as_f64().unwrap_or(2.0));
                    if let (Some(tiles), Ok(t)) = (
                        &mut self.desk.tiles,
                        serde_json::from_value(p["thumbnails"].clone()),
                    ) {
                        tiles.set_prefs(&t);
                    }
                    self.sound.reread_plugins();
                    ui_state.larger_w = n(&p["proxies"]["larger_than"][0]);
                    ui_state.larger_h = n(&p["proxies"]["larger_than"][1]);
                    ui_state.mbps = n(&p["proxies"]["above_mbps"]);
                    ui_state.size = n(&p["proxies"]["size"]);
                    ui_state.after_secs = n(&p["render_cache"]["after_secs"]);
                    ui_state.glide = n(&p["editing"]["automation_glide_ms"]);
                    ui_state.still = still_number(p).to_string();
                    ui_state.fast_nudge = n(&p["editing"]["fast_nudge_frames"]);
                    ui_state.pre_roll =
                        format_secs(p["editing"]["pre_roll_secs"].as_f64().unwrap_or(2.0));
                    ui_state.post_roll =
                        format_secs(p["editing"]["post_roll_secs"].as_f64().unwrap_or(2.0));
                    ui_state.pre_shadow = n(&p["editing"]["pre_playhead_shadow_frames"]);
                    ui_state.post_shadow = n(&p["editing"]["post_playhead_shadow_frames"]);
                    ui_state.folders = Folder::ALL.map(|f| f.saved(p).to_string());
                    ui_state.braw_sdk = p["camera_raw"]["braw_sdk"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    ui_state.state = Some(result);
                    ui_state.error = None;
                }
                Err(e) => {
                    if let Some(state) = &ui_state.state {
                        let p = &state["preferences"];
                        let n = |v: &Value| v.as_u64().unwrap_or(0).to_string();
                        ui_state.folders = Folder::ALL.map(|f| f.saved(p).to_string());
                        ui_state.still = still_number(p).to_string();
                        ui_state.fast_nudge = n(&p["editing"]["fast_nudge_frames"]);
                        ui_state.pre_roll =
                            format_secs(p["editing"]["pre_roll_secs"].as_f64().unwrap_or(2.0));
                        ui_state.post_roll =
                            format_secs(p["editing"]["post_roll_secs"].as_f64().unwrap_or(2.0));
                        ui_state.pre_shadow = n(&p["editing"]["pre_playhead_shadow_frames"]);
                        ui_state.post_shadow = n(&p["editing"]["post_playhead_shadow_frames"]);
                        ui_state.shuttle_step =
                            format_secs(p["player"]["shuttle_step"].as_f64().unwrap_or(2.0));
                    }
                    ui_state.error = Some(e.message);
                }
            }
        }
        let mut open = true;
        let mut patch: Option<PreferencesPatch> = None;
        if let Some(picked) = ui_state.importing.as_ref().and_then(Picked::take) {
            ui_state.importing = None;
            if let Some(path) = picked {
                patch = Some(PreferencesPatch {
                    appearance: Some(AppearancePatch {
                        theme: Some(path.to_string_lossy().into_owned()),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
        }
        if let Some((which, picked)) = ui_state
            .choosing_folder
            .as_ref()
            .and_then(|(which, p)| p.take().map(|picked| (*which, picked)))
        {
            ui_state.choosing_folder = None;
            if let Some(path) = picked {
                patch = Some(which.patch(&path));
            }
        }
        if let Some(picked) = ui_state.adding_lut_folder.as_ref().and_then(Picked::take) {
            ui_state.adding_lut_folder = None;
            let mut folders = lut_folders(ui_state.state.as_ref().unwrap_or(&Value::Null));
            if let Some(path) = picked.filter(|p| !folders.contains(p)) {
                folders.push(path);
                patch = Some(PreferencesPatch {
                    luts: Some(LutPrefsPatch {
                        folders: Some(folders),
                    }),
                    ..Default::default()
                });
            }
        }
        if let Some(picked) = ui_state
            .adding_plugin_folder
            .as_ref()
            .and_then(Picked::take)
        {
            ui_state.adding_plugin_folder = None;
            let mut folders = plugin_folders(ui_state.state.as_ref().unwrap_or(&Value::Null));
            if let Some(path) = picked.filter(|p| !folders.contains(p)) {
                folders.push(path);
                patch = Some(PreferencesPatch {
                    audio_plugins: Some(AudioPluginPrefsPatch {
                        folders: Some(folders),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
        }
        let live = self.live.clone();
        let sound_ui = &mut self.sound;
        if let Some(res) = ui_state.listing.as_ref().and_then(Ask::take) {
            ui_state.audio_outputs = Some(match res {
                Ok(r) => match r.result {
                    vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::Doctor(d)) => {
                        match d.audio_outputs {
                            vidcut_commands::DevicesValue::Devices(list) => Ok(list),
                            vidcut_commands::DevicesValue::Error(e) => Err(e),
                        }
                    }
                    _ => Err("unexpected answer for doctor".to_string()),
                },
                Err(e) => Err(e.message),
            });
            ui_state.listing = None;
        }
        let dialogs = self.desk.pickers.clone();
        let display = self.desk.display.clone();
        let height = (ctx.content_rect().height() * 0.7).clamp(240.0, 420.0);
        let mut reset = false;
        egui::Window::new("Preferences")
            .collapsible(false)
            .resizable(false)
            .default_pos(near_center(ctx, SIDEBAR + PAGE + 40.0, height))
            .open(&mut open)
            .show(ctx, |ui| {
                let Some(state) = ui_state.state.clone() else {
                    let Some(e) = &ui_state.error else {
                        ui.spinner();
                        return;
                    };
                    ui.set_max_width(PAGE);
                    ui.add(egui::Label::new(RichText::new(e).color(theme::colors().error)).wrap());
                    ui.horizontal(|ui| {
                        if ui.button("Show in Folder").clicked() {
                            ui_state
                                .reveal
                                .push(crate::bridge::ask().preferences_path());
                        }
                        reset = ui
                            .add_enabled(
                                ui_state.ask.is_none(),
                                egui::Button::new("Reset Preferences"),
                            )
                            .clicked();
                    });
                    return;
                };
                let busy = ui_state.ask.is_some() || ui_state.resetting.is_some();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(SIDEBAR);
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                            ui.spacing_mut().button_padding.y = 6.0;
                            for (page, icon, name) in PAGES {
                                if ui
                                    .selectable_label(
                                        ui_state.page == page,
                                        format!("{icon}  {name}"),
                                    )
                                    .clicked()
                                {
                                    ui_state.page = page;
                                }
                            }
                        });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_width(PAGE);
                        ui.set_min_height(height);
                        egui::ScrollArea::vertical()
                            .max_height(height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(PAGE - 16.0);
                                ui.spacing_mut().item_spacing.y = 8.0;
                                match ui_state.page {
                                    Page::General => {
                                        general(ui, &state, busy, ui_state, &dialogs, &mut patch)
                                    }
                                    Page::Editing => {
                                        editing(ui, &state, busy, ui_state, &mut patch)
                                    }
                                    Page::Color => color(ui, &state, busy, ui_state, &mut patch),
                                    Page::Gpu => {
                                        gpu(ui, &state, busy, display.as_deref(), &mut patch)
                                    }
                                    Page::Memory => memory(ui, &state, busy, ui_state, &mut patch),
                                    Page::Sound => sound(ui, &state, busy, ui_state, &mut patch),
                                    Page::AudioPlugins => audio_plugins(
                                        ui,
                                        &state,
                                        busy,
                                        ui_state,
                                        (sound_ui, &live),
                                        &dialogs,
                                        &mut patch,
                                    ),
                                    Page::Cache => cache(ui, &state, busy, ui_state, &mut patch),
                                    Page::Services => {
                                        services(ui, &state, busy, ui_state, &mut patch)
                                    }
                                    Page::Proxies => {
                                        let folders = Folders {
                                            dialogs: &dialogs,
                                            project: project.as_deref(),
                                        };
                                        proxies(ui, &state, busy, ui_state, &folders, &mut patch);
                                    }
                                    Page::Fillers => {
                                        fillers(ui, &state, busy, ui_state, &mut patch)
                                    }
                                }
                                if let Some(e) = &ui_state.error {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(e).color(theme::colors().error),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                    });
                });
            });
        ui_state.open = open;
        if reset {
            ui_state.ask = Some(Ask::send_request(
                &self.live,
                ctx,
                Request::Project(ProjectCommand::PreferencesReset {}),
            ));
        }
        if let Some(p) = patch {
            ui_state.ask = Some(Ask::send_request(
                &self.live,
                ctx,
                Request::Project(ProjectCommand::PreferencesSet(p)),
            ));
        }
        if let Some(request) = ui_state.keyed.take() {
            self.send_request(request);
            self.dialogs.preferences.ask = Some(Ask::send_request(
                &self.live,
                ctx,
                Request::Project(ProjectCommand::PreferencesGet {}),
            ));
        }
    }

    fn reset_window(&mut self, ctx: &egui::Context) {
        let ui_state = &mut self.dialogs.preferences;
        if !ui_state.confirm_reset {
            return;
        }
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("reset-vidcut")).show(ctx, |ui| {
            ui.set_width(dialog::WIDTH);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.heading("Reset vidcut?");
            ui.add(
                egui::Label::new(
                    "Deletes the preferences, caches, undo histories, recent projects and view \
                     settings.",
                )
                .wrap(),
            );
            dialog::note(
                ui,
                "Projects, media and your proxy folder stay. It can't be undone.",
            );
            ui.checkbox(
                &mut ui_state.reset_saved,
                "Also delete my presets, themes, looks and LUTs",
            );
            ui.checkbox(
                &mut ui_state.reset_keep,
                "Keep downloaded models and paid replies",
            );
            dialog::footer(ui, |ui| {
                if ui
                    .button(RichText::new("Reset").color(theme::colors().error))
                    .clicked()
                {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        if choice.is_none() && crate::frame::workspace::escape_cancels(ctx, &modal) {
            choice = Some(false);
        }
        match choice {
            Some(true) => {
                let saved = ui_state.reset_saved;
                let keep = ui_state.reset_keep;
                ui_state.confirm_reset = false;
                let forgotten = self.forget_view_state();
                self.dialogs.preferences.forgotten = Some(forgotten);
                self.dialogs.preferences.resetting = Some(Ask::send_request(
                    &self.live,
                    ctx,
                    Request::Project(ProjectCommand::Reset {
                        saved,
                        keep_downloads: keep,
                    }),
                ));
            }
            Some(false) => ui_state.confirm_reset = false,
            None => {}
        }
    }

    fn reset_answered(&mut self, ctx: &egui::Context) {
        let Some(answer) = self
            .dialogs
            .preferences
            .resetting
            .as_ref()
            .and_then(Ask::take)
        else {
            return;
        };
        self.dialogs.preferences.resetting = None;
        match answer {
            Ok(r) => {
                let n = match &r.result {
                    vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::Reset(a)) => {
                        a.removed.len()
                    }
                    _ => 0,
                };
                self.dialogs.preferences.forgotten = None;
                self.after_reset();
                self.update_luts();
                self.say(format!("Reset: {n} files and folders removed"));
                if self.dialogs.preferences.open {
                    self.dialogs.preferences.ask = Some(Ask::send_request(
                        &self.live,
                        ctx,
                        Request::Project(ProjectCommand::PreferencesGet {}),
                    ));
                }
            }
            Err(e) => {
                if let Some(old) = self.dialogs.preferences.forgotten.take() {
                    self.restore_view_state(old);
                }
                self.dialogs.preferences.error = Some(e.message);
            }
        }
    }
}

fn general(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    dialogs: &std::sync::Arc<dyn crate::panels::export::Dialogs>,
    patch: &mut Option<PreferencesPatch>,
) {
    page(ui, "General", "", |ui| {
        grid(ui, "preferences-general", |ui| {
            let chosen = state["preferences"]["appearance"]["theme"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let themes = state["themes"].as_array().cloned().unwrap_or_default();
            let title = |name: &str| {
                themes
                    .iter()
                    .find(|t| t["name"] == name)
                    .and_then(|t| t["title"].as_str())
                    .unwrap_or(name)
                    .to_string()
            };
            let mut pick = chosen.clone();
            label(ui, "Theme");
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    egui::ComboBox::from_id_salt("preferences-theme")
                        .selected_text(title(&chosen))
                        .show_ui(ui, |ui| {
                            for t in &themes {
                                let name = t["name"].as_str().unwrap_or_default();
                                let shown = match t["error"].as_str() {
                                    Some(e) => format!("{} · {e}", title(name)),
                                    None => title(name),
                                };
                                let r = ui.add_enabled(
                                    t["error"].is_null(),
                                    egui::Button::selectable(pick == name, shown),
                                );
                                if r.clicked() {
                                    pick = name.to_string();
                                }
                            }
                        });
                });
                if ui
                    .add_enabled(
                        !busy && ui_state.importing.is_none(),
                        egui::Button::new("Import…"),
                    )
                    .clicked()
                {
                    let dialogs = dialogs.clone();
                    ui_state.importing = Some(Picked::ask(
                        ui.ctx(),
                        dialogs.pick_file("Import Theme", &std::path::PathBuf::new(), &["toml"]),
                    ));
                }
            });
            if pick != chosen {
                *patch = Some(PreferencesPatch {
                    appearance: Some(AppearancePatch {
                        theme: Some(pick),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            ui.end_row();
            lut_folders_row(ui, state, busy, ui_state, dialogs, patch);
            let path = state["path"].as_str().unwrap_or_default();
            label(ui, "Preferences File");
            ui.horizontal(|ui| {
                if ui.button("Show in Folder").clicked() {
                    ui_state.reveal.push(PathBuf::from(path));
                }
            });
            ui.end_row();
            label(ui, "Reset");
            if ui
                .add_enabled(
                    ui_state.resetting.is_none(),
                    egui::Button::new("Reset vidcut…"),
                )
                .clicked()
            {
                ui_state.confirm_reset = true;
                ui_state.reset_saved = false;
                ui_state.reset_keep = true;
            }
            ui.end_row();
        });
        let ignored: Vec<&str> = state["ignored"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if !ignored.is_empty() {
            dialog::note(
                ui,
                format!(
                    "No longer preferences, dropped at the next change: {}",
                    ignored.join(", ")
                ),
            );
        }
    });
}

fn lut_folders(state: &Value) -> Vec<PathBuf> {
    serde_json::from_value(state["preferences"]["luts"]["folders"].clone()).unwrap_or_default()
}

fn lut_folders_row(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    dialogs: &std::sync::Arc<dyn crate::panels::export::Dialogs>,
    patch: &mut Option<PreferencesPatch>,
) {
    let folders = lut_folders(state);
    dialog::tall_row(ui, "LUT Locations", |ui| {
        for folder in &folders {
            let on = ui_state.lut_folder.as_ref() == Some(folder);
            let text = folder.display().to_string();
            if ui
                .add(egui::Button::selectable(on, text.clone()).truncate())
                .on_hover_text(text)
                .clicked()
            {
                ui_state.lut_folder = (!on).then(|| folder.clone());
            }
        }
        ui.horizontal(|ui| {
            let add = !busy && ui_state.adding_lut_folder.is_none();
            if ui.add_enabled(add, egui::Button::new("Add…")).clicked() {
                let dialogs = dialogs.clone();
                ui_state.adding_lut_folder = Some(Picked::ask(
                    ui.ctx(),
                    dialogs.pick_folder("Add a LUT Folder", &PathBuf::new()),
                ));
            }
            let chosen = ui_state.lut_folder.clone().filter(|f| folders.contains(f));
            let remove = !busy && chosen.is_some();
            if ui
                .add_enabled(remove, egui::Button::new("Remove"))
                .clicked()
            {
                let rest: Vec<PathBuf> = folders
                    .into_iter()
                    .filter(|f| Some(f) != chosen.as_ref())
                    .collect();
                *patch = Some(PreferencesPatch {
                    luts: Some(LutPrefsPatch {
                        folders: Some(rest),
                    }),
                    ..Default::default()
                });
                ui_state.lut_folder = None;
            }
        });
    });
}

fn still_number(preferences: &Value) -> &str {
    preferences["editing"]["still_duration"]
        .as_str()
        .unwrap_or_default()
        .trim_end_matches(['s', 'f'])
}

fn editing(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    patch: &mut Option<PreferencesPatch>,
) {
    let p = &state["preferences"];
    let saved = p["editing"]["still_duration"].as_str().unwrap_or_default();
    let frames = saved.ends_with('f');
    page(ui, "Editing", "", |ui| {
        grid(ui, "preferences-editing", |ui| {
            let named = label(ui, "Standard Still Duration");
            ui.horizontal(|ui| {
                let r = ui
                    .add_enabled(
                        !busy,
                        egui::TextEdit::singleline(&mut ui_state.still).desired_width(56.0),
                    )
                    .labelled_by(named.id);
                if r.changed() {
                    ui_state
                        .still
                        .retain(|c| c.is_ascii_digit() || (!frames && c == '.'));
                }
                let unit = if frames { "f" } else { "s" };
                let typed = format!("{}{unit}", ui_state.still);
                if r.lost_focus() && typed != saved {
                    match TimeSpec::parse(&typed) {
                        Ok(d) => {
                            *patch = Some(PreferencesPatch {
                                editing: Some(EditingPatch {
                                    still_duration: Some(d),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            });
                        }
                        Err(_) => {
                            ui_state.still = still_number(p).to_string();
                            ui_state.error = Some(
                                "editing.still_duration: seconds or frames, from a frame to 17 h 40 min"
                                    .into(),
                            );
                        }
                    }
                }
                dialog::switch(ui, |ui| {
                    for (to_frames, name) in [(false, "Seconds"), (true, "Frames")] {
                        if ui
                            .add_enabled(!busy, egui::Button::selectable(frames == to_frames, name))
                            .clicked()
                            && frames != to_frames
                        {
                            let n: f64 = still_number(p).parse().unwrap_or(1.0);
                            let value = match to_frames {
                                true => TimeSpec::Frames(n.round().max(1.0) as i64),
                                false => TimeSpec::Seconds(n),
                            };
                            *patch = Some(PreferencesPatch {
                                editing: Some(EditingPatch {
                                    still_duration: Some(value),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            });
                        }
                    }
                });
            });
            ui.end_row();
            let named = label(ui, "Automation Glide Time");
            ui.horizontal(|ui| {
                let most = u64::from(vidcut_settings::preferences::GLIDE_MOST_MS);
                let field = NumberField {
                    label: named.id,
                    saved: p["editing"]["automation_glide_ms"].as_u64().unwrap_or(250),
                    range: 0..=most,
                    unit: Unit::Plain,
                    enabled: !busy,
                    refusal: "The time is 0 to 10000 ms",
                };
                if let Some(n) = field.show(ui, &mut ui_state.glide, &mut ui_state.error) {
                    *patch = Some(PreferencesPatch {
                        editing: Some(EditingPatch {
                            automation_glide_ms: Some(n as u32),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.label("ms");
            });
            ui.end_row();
            let named = label(ui, "Pre-Roll Time");
            ui.horizontal(|ui| {
                let field = SecsField {
                    label: named.id,
                    saved: p["editing"]["pre_roll_secs"].as_f64().unwrap_or(2.0),
                    range: 0.0..=vidcut_settings::preferences::ROLL_MOST_SECS,
                    enabled: !busy,
                    refusal: "The time is 0 to 60 s",
                };
                if let Some(s) = field.show(ui, &mut ui_state.pre_roll, &mut ui_state.error) {
                    *patch = Some(PreferencesPatch {
                        editing: Some(EditingPatch {
                            pre_roll_secs: Some(s),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.label("s");
            });
            ui.end_row();
            let named = label(ui, "Post-Roll Time");
            ui.horizontal(|ui| {
                let field = SecsField {
                    label: named.id,
                    saved: p["editing"]["post_roll_secs"].as_f64().unwrap_or(2.0),
                    range: 0.0..=vidcut_settings::preferences::ROLL_MOST_SECS,
                    enabled: !busy,
                    refusal: "The time is 0 to 60 s",
                };
                if let Some(s) = field.show(ui, &mut ui_state.post_roll, &mut ui_state.error) {
                    *patch = Some(PreferencesPatch {
                        editing: Some(EditingPatch {
                            post_roll_secs: Some(s),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.label("s");
            });
            ui.end_row();
            let named = label(ui, "Fast Nudge Length");
            ui.horizontal(|ui| {
                let most = u64::from(vidcut_settings::preferences::FAST_NUDGE_MOST);
                let field = NumberField {
                    label: named.id,
                    saved: p["editing"]["fast_nudge_frames"].as_u64().unwrap_or(5),
                    range: 1..=most,
                    unit: Unit::Plain,
                    enabled: !busy,
                    refusal: "The length is 1 to 1000 frames",
                };
                if let Some(n) = field.show(ui, &mut ui_state.fast_nudge, &mut ui_state.error) {
                    *patch = Some(PreferencesPatch {
                        editing: Some(EditingPatch {
                            fast_nudge_frames: Some(n as u32),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.label("frames");
            });
            ui.end_row();
            let mut show_shadow = p["editing"]["show_playhead_shadow"] == true;
            label(ui, "Playhead Shadow");
            if ui
                .add_enabled(
                    !busy,
                    egui::Checkbox::new(&mut show_shadow, "Show Playhead Shadow"),
                )
                .changed()
            {
                *patch = Some(PreferencesPatch {
                    editing: Some(EditingPatch {
                        show_playhead_shadow: Some(show_shadow),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            ui.end_row();
            let shadow_most = u64::from(vidcut_settings::preferences::PLAYHEAD_SHADOW_MOST);
            let named = label(ui, "Pre-Playhead Shadow");
            ui.horizontal(|ui| {
                let field = NumberField {
                    label: named.id,
                    saved: p["editing"]["pre_playhead_shadow_frames"]
                        .as_u64()
                        .unwrap_or(5),
                    range: 0..=shadow_most,
                    unit: Unit::Plain,
                    enabled: !busy && show_shadow,
                    refusal: "The shadow is 0 to 1000 frames",
                };
                if let Some(n) = field.show(ui, &mut ui_state.pre_shadow, &mut ui_state.error) {
                    *patch = Some(PreferencesPatch {
                        editing: Some(EditingPatch {
                            pre_playhead_shadow_frames: Some(n as u32),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.label("frames");
            });
            ui.end_row();
            let named = label(ui, "Post-Playhead Shadow");
            ui.horizontal(|ui| {
                let field = NumberField {
                    label: named.id,
                    saved: p["editing"]["post_playhead_shadow_frames"]
                        .as_u64()
                        .unwrap_or(5),
                    range: 0..=shadow_most,
                    unit: Unit::Plain,
                    enabled: !busy && show_shadow,
                    refusal: "The shadow is 0 to 1000 frames",
                };
                if let Some(n) = field.show(ui, &mut ui_state.post_shadow, &mut ui_state.error) {
                    *patch = Some(PreferencesPatch {
                        editing: Some(EditingPatch {
                            post_playhead_shadow_frames: Some(n as u32),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.label("frames");
            });
            ui.end_row();
            let mut single = p["editing"]["trim_editor_single_viewer"]
                .as_bool()
                .unwrap_or(true);
            label(ui, "Trim Editor");
            if ui
                .add_enabled(
                    !busy,
                    egui::Checkbox::new(&mut single, "Single Viewer Mode for Trim Editor"),
                )
                .changed()
            {
                *patch = Some(PreferencesPatch {
                    editing: Some(EditingPatch {
                        trim_editor_single_viewer: Some(single),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            ui.end_row();
            let mut prioritize = p["editing"]["prioritize_in_out_paste"] == true;
            label(ui, "In and Out Paste");
            if ui
                .add_enabled(
                    !busy,
                    egui::Checkbox::new(&mut prioritize, "Prioritize Pasting to In and Out Range"),
                )
                .changed()
            {
                *patch = Some(PreferencesPatch {
                    editing: Some(EditingPatch {
                        prioritize_in_out_paste: Some(prioritize),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            ui.end_row();
        });
    });
}

fn color(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    patch: &mut Option<PreferencesPatch>,
) {
    let p = &state["preferences"]["color"];
    page(ui, "Color", "", |ui| {
        grid(ui, "preferences-color", |ui| {
            let current: Option<SwitchingClips> =
                serde_json::from_value(p["switching_clips"].clone()).ok();
            let choices = crate::pages::color_page::SWITCHING;
            let shown = choices.iter().find(|(v, _)| Some(*v) == current);
            label(ui, "Switching Clips Selects");
            ui.add_enabled_ui(!busy, |ui| {
                egui::ComboBox::from_id_salt("preferences-switching-clips")
                    .selected_text(shown.map_or("", |(_, name)| *name))
                    .show_ui(ui, |ui| {
                        for (value, name) in choices {
                            if ui.selectable_label(Some(value) == current, name).clicked() {
                                *patch = Some(PreferencesPatch {
                                    color: Some(ColorPrefsPatch {
                                        switching_clips: Some(value),
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                });
                            }
                        }
                    });
            });
            ui.end_row();
            let mut legacy = p["use_legacy_auto_color"] == true;
            label(ui, "Auto Color");
            if ui
                .add_enabled(
                    !busy,
                    egui::Checkbox::new(&mut legacy, "Use Legacy Auto Color"),
                )
                .changed()
            {
                *patch = Some(PreferencesPatch {
                    color: Some(ColorPrefsPatch {
                        use_legacy_auto_color: Some(legacy),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            ui.end_row();
        });
        ui.add_space(10.0);
        ui.label(RichText::new("Printer Light Step Calibration").strong());
        egui::Grid::new("preferences-printer")
            .num_columns(4)
            .min_col_width(LABEL / 2.0)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label("");
                for name in ["Red", "Green", "Blue"] {
                    ui.label(dim(name));
                }
                ui.end_row();
                for (i, (key, name)) in [
                    ("printer_density", "Density Increment"),
                    ("printer_step", "Step Size"),
                ]
                .into_iter()
                .enumerate()
                {
                    label(ui, name);
                    let mut values: [f64; 3] =
                        std::array::from_fn(|i| p[key][i].as_f64().unwrap_or(1.0));
                    let mut changed = false;
                    for v in &mut values {
                        let r = ui.add_enabled(
                            !busy,
                            Number::new(v)
                                .speed(0.0)
                                .fixed_decimals(2)
                                .update_while_editing(false),
                        );
                        changed |= r.changed();
                    }
                    if changed {
                        let c = if i == 0 {
                            ColorPrefsPatch {
                                printer_density: Some(values),
                                ..Default::default()
                            }
                        } else {
                            ColorPrefsPatch {
                                printer_step: Some(values),
                                ..Default::default()
                            }
                        };
                        *patch = Some(PreferencesPatch {
                            color: Some(c),
                            ..Default::default()
                        });
                    }
                    ui.end_row();
                }
            });
        ui.add_space(10.0);
        ui.label(RichText::new("Camera Raw").strong());
        grid(ui, "preferences-camera-raw", |ui| {
            label(ui, "Blackmagic RAW SDK");
            ui.horizontal(|ui| {
                ui.add_enabled(
                    !busy,
                    egui::TextEdit::singleline(&mut ui_state.braw_sdk)
                        .hint_text("Automatic")
                        .desired_width(220.0),
                );
                let saved = state["preferences"]["camera_raw"]["braw_sdk"]
                    .as_str()
                    .unwrap_or_default();
                let dirty = ui_state.braw_sdk != saved;
                if ui
                    .add_enabled(!busy && dirty, egui::Button::new("Apply"))
                    .clicked()
                {
                    *patch = Some(PreferencesPatch {
                        camera_raw: Some(CameraRawPrefsPatch {
                            braw_sdk: Some(PathBuf::from(&ui_state.braw_sdk)),
                        }),
                        ..Default::default()
                    });
                }
                if ui
                    .add_enabled(!busy && !saved.is_empty(), egui::Button::new("Clear"))
                    .clicked()
                {
                    ui_state.braw_sdk.clear();
                    *patch = Some(PreferencesPatch {
                        camera_raw: Some(CameraRawPrefsPatch {
                            braw_sdk: Some(PathBuf::new()),
                        }),
                        ..Default::default()
                    });
                }
            });
            ui.end_row();
        });
    });
}

fn gpu(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    display: Option<&str>,
    patch: &mut Option<PreferencesPatch>,
) {
    page(
        ui,
        "GPU",
        "Decoding, scaling and encoding on the graphics card",
        |ui| {
            grid(ui, "preferences-gpu", |ui| {
                let mut on = state["preferences"]["gpu"]["acceleration"] != false;
                label(ui, "Acceleration");
                if ui
                    .add_enabled(
                        !busy,
                        egui::Checkbox::new(&mut on, "Decode, scale and encode on the GPU"),
                    )
                    .changed()
                {
                    *patch = Some(PreferencesPatch {
                        gpu: Some(GpuPatch {
                            acceleration: Some(on),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.end_row();
                let mut decoding = state["preferences"]["gpu"]["decoding"] != false;
                label(ui, "Decoding");
                if ui
                    .add_enabled(
                        !busy && on,
                        egui::Checkbox::new(&mut decoding, "Decode on the GPU too"),
                    )
                    .changed()
                {
                    *patch = Some(PreferencesPatch {
                        gpu: Some(GpuPatch {
                            decoding: Some(decoding),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.end_row();
                label(ui, "GPU in Use");
                let gpus = state["gpus"].as_array().cloned().unwrap_or_default();
                let name = |g: &Value| g["name"].as_str().unwrap_or_default().to_string();
                if !on {
                    ui.label(dim("None: everything runs on the CPU"));
                } else if gpus.len() > 1 {
                    gpu_choice(ui, state, busy, &gpus, patch);
                } else if let Some(g) = gpus.first() {
                    ui.label(name(g));
                } else {
                    ui.label(display.unwrap_or("This computer's GPU"));
                }
                ui.end_row();
            });
        },
    );
}

fn gpu_choice(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    gpus: &[Value],
    patch: &mut Option<PreferencesPatch>,
) {
    let name = |g: &Value| g["name"].as_str().unwrap_or_default().to_string();
    let automatic = match state["gpu_automatic"].is_object() {
        true => format!("Automatic ({})", name(&state["gpu_automatic"])),
        false => "Automatic".to_string(),
    };
    let chosen = state["preferences"]["gpu"]["device"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let found = state["gpu_chosen"]["id"].as_str().map(String::from);
    let shown = match &found {
        _ if chosen.is_empty() => automatic.clone(),
        Some(_) => name(&state["gpu_chosen"]),
        None if state["gpu_automatic"].is_object() => {
            format!("{chosen} (not here: {})", name(&state["gpu_automatic"]))
        }
        None => format!("{chosen} (not here: automatic)"),
    };
    let current = found.unwrap_or_else(|| chosen.clone());
    let mut pick = current.clone();
    ui.add_enabled_ui(!busy, |ui| {
        egui::ComboBox::from_id_salt("preferences-gpu-device")
            .selected_text(shown)
            .width(300.0)
            .truncate()
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut pick, String::new(), &automatic);
                for g in gpus {
                    let id = g["id"].as_str().unwrap_or_default();
                    ui.selectable_value(&mut pick, id.to_string(), name(g));
                }
            });
    });
    if pick != current {
        *patch = Some(PreferencesPatch {
            gpu: Some(GpuPatch {
                device: Some(pick),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
}

fn memory(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    patch: &mut Option<PreferencesPatch>,
) {
    page(
        ui,
        "Memory",
        "Pictures kept around the playhead, so stepping and playback wait less",
        |ui| {
            grid(ui, "preferences-memory", |ui| {
                let player = &state["preferences"]["player"];
                let system = state["system_memory_mb"].as_u64();
                let auto_mb = state["player_memory_auto_mb"].as_u64().unwrap_or(1024);
                let viewer = match system {
                    Some(m) if auto_mb > 1024 => {
                        format!(
                            "{} GB, half of this computer's {} GB",
                            about_gb(auto_mb),
                            about_gb(m)
                        )
                    }
                    _ => format!("{} GB", about_gb(auto_mb)),
                };
                let in_use = if state["gpu_chosen"].is_object() {
                    &state["gpu_chosen"]
                } else {
                    &state["gpu_automatic"]
                };
                let video_auto = state["player_video_memory_auto_mb"]
                    .as_u64()
                    .unwrap_or(1024);
                let gpu = &state["preferences"]["gpu"];
                let gpu_decodes = gpu["acceleration"] != false && gpu["decoding"] != false;
                let video = match in_use["memory_mb"].as_u64() {
                    _ if state["player_video_memory_shared"] == true => {
                        format!("Shares the {} GB above", about_gb(video_auto))
                    }
                    Some(m) if gpu_decodes && video_auto > 1024 => {
                        format!(
                            "{} GB, half of the GPU's {} GB",
                            about_gb(video_auto),
                            about_gb(m)
                        )
                    }
                    _ => format!("{} GB", about_gb(video_auto)),
                };
                let video_set = match player["video_memory_mb"].as_u64() {
                    Some(0) | None => video_auto,
                    Some(mb) => mb,
                };
                let viewer_set = match player["memory_mb"].as_u64() {
                    Some(0) | None => auto_mb,
                    Some(mb) => mb,
                };
                let viewer_about = state["player_memory_lent_mb"]
                    .as_u64()
                    .filter(|&mb| mb < viewer_set)
                    .map(|mb| format!("{} GB now, while AI Upscale works", about_gb(mb)));
                let video_about = if gpu_decodes {
                    state["player_video_memory_lent_mb"]
                        .as_u64()
                        .filter(|&mb| mb < video_set)
                        .map(|mb| format!("{} GB now, while AI Upscale works", about_gb(mb)))
                } else {
                    Some("Not used while the CPU decodes".to_string())
                };
                for (is_video, key, name, text, auto, about) in [
                    (
                        false,
                        "memory_mb",
                        "Viewer Pictures",
                        &mut ui_state.player_memory,
                        viewer,
                        viewer_about,
                    ),
                    (
                        true,
                        "video_memory_mb",
                        "Pictures on the GPU",
                        &mut ui_state.video_memory,
                        video,
                        video_about,
                    ),
                ] {
                    let set_mb = |mb: u64| {
                        let p = if is_video {
                            PlayerPatch {
                                video_memory_mb: Some(mb),
                                ..Default::default()
                            }
                        } else {
                            PlayerPatch {
                                memory_mb: Some(mb),
                                ..Default::default()
                            }
                        };
                        PreferencesPatch {
                            player: Some(p),
                            ..Default::default()
                        }
                    };
                    let saved = player[key].as_u64().unwrap_or(0);
                    let label = label(ui, name);
                    ui.horizontal(|ui| {
                        let custom = saved != 0;
                        dialog::switch(ui, |ui| {
                            if ui
                                .add_enabled(!busy, egui::Button::selectable(!custom, "Automatic"))
                                .clicked()
                                && custom
                            {
                                *patch = Some(set_mb(0));
                            }
                            if ui
                                .add_enabled(!busy, egui::Button::selectable(custom, "Custom"))
                                .clicked()
                                && !custom
                                && let Some(mb) = mb_of(text)
                            {
                                *patch = Some(set_mb(mb.max(64)));
                            }
                        });
                        if custom {
                            let field = NumberField {
                                label: label.id,
                                saved,
                                range: 64..=100_000_000,
                                unit: Unit::Gb,
                                enabled: !busy,
                                refusal: "Custom memory is at least 0.0625 GB (64 MB)",
                            };
                            if let Some(mb) = field.show(ui, text, &mut ui_state.error) {
                                *patch = Some(set_mb(mb));
                            }
                            ui.label("GB");
                        } else {
                            ui.label(dim(auto));
                        }
                    });
                    ui.end_row();
                    if let Some(about) = about {
                        ui.label("");
                        ui.label(dim(about));
                        ui.end_row();
                    }
                }
            });
        },
    );
}

fn plugin_folders(state: &Value) -> Vec<PathBuf> {
    state["preferences"]["audio_plugins"]["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(PathBuf::from))
        .collect()
}

fn plugin_disabled(state: &Value) -> Vec<String> {
    state["preferences"]["audio_plugins"]["disabled"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect()
}

fn plugin_categories(state: &Value) -> std::collections::BTreeMap<String, String> {
    state["preferences"]["audio_plugins"]["categories"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
        .collect()
}

fn audio_plugins(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    (sound, live): (&mut crate::panels::sound::SoundUi, &bridge::Bridge),
    dialogs: &std::sync::Arc<dyn crate::panels::export::Dialogs>,
    patch: &mut Option<PreferencesPatch>,
) {
    let ap = &state["preferences"]["audio_plugins"];
    let vst3 = ap["vst3"].as_bool().unwrap_or(true);
    let au = ap["au"].as_bool().unwrap_or(true);
    let clap = ap["clap"].as_bool().unwrap_or(true);
    let folders = plugin_folders(state);
    let disabled = plugin_disabled(state);
    let categories = plugin_categories(state);

    page(ui, "Audio Plugins", "VST3, Audio Units and CLAP", |ui| {
        grid(ui, "preferences-audio-plugins", |ui| {
            label(ui, "Formats");
            ui.horizontal(|ui| {
                let mut v = vst3;
                if ui
                    .add_enabled(!busy, egui::Checkbox::new(&mut v, "VST3"))
                    .changed()
                {
                    *patch = Some(PreferencesPatch {
                        audio_plugins: Some(AudioPluginPrefsPatch {
                            vst3: Some(v),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                if cfg!(target_os = "macos") {
                    let mut a = au;
                    if ui
                        .add_enabled(!busy, egui::Checkbox::new(&mut a, "Audio Units"))
                        .changed()
                    {
                        *patch = Some(PreferencesPatch {
                            audio_plugins: Some(AudioPluginPrefsPatch {
                                au: Some(a),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                    }
                }
                let mut c = clap;
                if ui
                    .add_enabled(!busy, egui::Checkbox::new(&mut c, "CLAP"))
                    .changed()
                {
                    *patch = Some(PreferencesPatch {
                        audio_plugins: Some(AudioPluginPrefsPatch {
                            clap: Some(c),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
            });
            ui.end_row();
            dialog::tall_row(ui, "Plugin Folders", |ui| {
                for folder in &folders {
                    let on = ui_state.plugin_folder.as_ref() == Some(folder);
                    let text = folder.display().to_string();
                    if ui
                        .add(egui::Button::selectable(on, text.clone()).truncate())
                        .on_hover_text(text)
                        .clicked()
                    {
                        ui_state.plugin_folder = (!on).then(|| folder.clone());
                    }
                }
                ui.horizontal(|ui| {
                    let add = !busy && ui_state.adding_plugin_folder.is_none();
                    if ui.add_enabled(add, egui::Button::new("Add…")).clicked() {
                        let dialogs = dialogs.clone();
                        ui_state.adding_plugin_folder = Some(Picked::ask(
                            ui.ctx(),
                            dialogs.pick_folder("Add Plugin Folder", &PathBuf::new()),
                        ));
                    }
                    let chosen = ui_state
                        .plugin_folder
                        .clone()
                        .filter(|f| folders.contains(f));
                    let remove = !busy && chosen.is_some();
                    if ui
                        .add_enabled(remove, egui::Button::new("Remove"))
                        .clicked()
                    {
                        let rest: Vec<PathBuf> = folders
                            .iter()
                            .filter(|f| Some(*f) != chosen.as_ref())
                            .cloned()
                            .collect();
                        *patch = Some(PreferencesPatch {
                            audio_plugins: Some(AudioPluginPrefsPatch {
                                folders: Some(rest),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                        ui_state.plugin_folder = None;
                    }
                });
            });
        });

        ui.horizontal(|ui| {
            let scanning = sound.scanning_plugins();
            if ui
                .add_enabled(!scanning, egui::Button::new("Rescan"))
                .clicked()
            {
                sound.scan_plugins(live, ui.ctx(), false);
            }
            let has_failed = sound.plugin_catalog().is_some_and(|c| !c.failed.is_empty());
            if has_failed
                && ui
                    .add_enabled(!scanning, egui::Button::new("Retry Failed"))
                    .clicked()
            {
                sound.scan_plugins(live, ui.ctx(), true);
            }
            if scanning {
                ui.spinner();
            }
            let all_ids: Vec<String> = sound
                .plugin_catalog()
                .map(|c| c.plugins.iter().map(|p| p.id.clone()).collect())
                .unwrap_or_default();
            if ui
                .add_enabled(
                    !busy && !all_ids.is_empty(),
                    egui::Button::new("Enable All"),
                )
                .clicked()
            {
                *patch = Some(PreferencesPatch {
                    audio_plugins: Some(AudioPluginPrefsPatch {
                        disabled: Some(Vec::new()),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            if ui
                .add_enabled(
                    !busy && !all_ids.is_empty(),
                    egui::Button::new("Disable All"),
                )
                .clicked()
            {
                *patch = Some(PreferencesPatch {
                    audio_plugins: Some(AudioPluginPrefsPatch {
                        disabled: Some(all_ids),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
        });

        ui.label(RichText::new("Available Plugins").strong());
        let Some(cat) = sound.plugin_catalog().cloned() else {
            ui.label(dim("Scanning Audio Plugins"));
            return;
        };
        if cat.plugins.is_empty() && cat.failed.is_empty() {
            ui.label(dim("No Audio Plugins"));
            return;
        }
        egui::Grid::new("audio-plugins-table")
            .num_columns(5)
            .striped(true)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                ui.label(dim(""));
                ui.label(dim("Name"));
                ui.label(dim("Type"));
                ui.label(dim("Status"));
                ui.label(dim("Category"));
                ui.end_row();
                for info in &cat.plugins {
                    let is_disabled = disabled.iter().any(|d| d.eq_ignore_ascii_case(&info.id));
                    let format_on = match info.format {
                        vidcut_project::model::PluginFormat::Vst3 => vst3,
                        vidcut_project::model::PluginFormat::Au => au,
                        vidcut_project::model::PluginFormat::Clap => clap,
                    };
                    let mut enabled = !is_disabled;
                    if ui
                        .add_enabled(!busy && format_on, egui::Checkbox::new(&mut enabled, ""))
                        .changed()
                    {
                        let mut next = disabled.clone();
                        next.retain(|d| !d.eq_ignore_ascii_case(&info.id));
                        if !enabled {
                            next.push(info.id.clone());
                        }
                        *patch = Some(PreferencesPatch {
                            audio_plugins: Some(AudioPluginPrefsPatch {
                                disabled: Some(next),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                    }
                    ui.add(egui::Label::new(&info.name).truncate())
                        .on_hover_text(info.path.display().to_string());
                    ui.label(info.format.label());
                    let status = if !format_on || is_disabled {
                        dim("Disabled")
                    } else {
                        RichText::new("Loaded")
                    };
                    ui.label(status);
                    let current_cat = info.effective_category(&categories);
                    egui::ComboBox::from_id_salt(("plugin-cat", &info.id))
                        .width(110.0)
                        .selected_text(current_cat)
                        .show_ui(ui, |ui| {
                            for cat_name in vidcut_project::plugins::CATEGORIES {
                                if ui
                                    .selectable_label(current_cat == cat_name, cat_name)
                                    .clicked()
                                {
                                    let mut next = categories.clone();
                                    next.insert(info.id.clone(), cat_name.to_string());
                                    *patch = Some(PreferencesPatch {
                                        audio_plugins: Some(AudioPluginPrefsPatch {
                                            categories: Some(next),
                                            ..Default::default()
                                        }),
                                        ..Default::default()
                                    });
                                }
                            }
                        });
                    ui.end_row();
                }
                for f in &cat.failed {
                    ui.label("");
                    ui.add(egui::Label::new(&f.name).truncate())
                        .on_hover_text(f.path.display().to_string());
                    ui.label(f.format.label());
                    ui.label(RichText::new("Failed").color(theme::colors().error))
                        .on_hover_text(&f.error);
                    ui.label(dim("—"));
                    ui.end_row();
                }
            });
    });
}

fn sound(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    patch: &mut Option<PreferencesPatch>,
) {
    page(ui, "Sound", "Where the viewer's sound plays", |ui| {
        grid(ui, "preferences-sound", |ui| {
            let chosen = state["preferences"]["player"]["audio_device"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            label(ui, "Output");
            match &ui_state.audio_outputs {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(theme::colors().error));
                }
                Some(Ok(devices)) => {
                    let usual = devices.iter().find(|d| d.default);
                    let default = usual.map_or(String::new(), |d| format!(" ({})", d.name));
                    let plays = usual.map_or("the default", |d| d.name.as_str());
                    let shown = match devices.iter().find(|d| d.id == chosen) {
                        _ if chosen.is_empty() => format!("System default{default}"),
                        Some(d) => d.name.clone(),
                        None => format!("{chosen} (not connected: {plays} plays)"),
                    };
                    let mut pick = chosen.clone();
                    ui.add_enabled_ui(!busy, |ui| {
                        egui::ComboBox::from_id_salt("preferences-audio-device")
                            .selected_text(shown)
                            .width(300.0)
                            .truncate()
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut pick,
                                    String::new(),
                                    format!("System default{default}"),
                                );
                                for d in devices {
                                    ui.selectable_value(&mut pick, d.id.clone(), &d.name);
                                }
                            });
                    });
                    if pick != chosen {
                        *patch = Some(PreferencesPatch {
                            player: Some(PlayerPatch {
                                audio_device: Some(pick),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                    }
                }
            }
            ui.end_row();
            let audio_mode: vidcut_settings::preferences::ShuttleAudio =
                serde_json::from_value(state["preferences"]["player"]["shuttle_audio"].clone())
                    .unwrap_or_default();
            let mut next_mode = audio_mode;
            label(ui, "Audio at Speed");
            ui.add_enabled_ui(!busy, |ui| {
                egui::ComboBox::from_id_salt("preferences-shuttle-audio")
                    .selected_text(audio_mode.name())
                    .show_ui(ui, |ui| {
                        for mode in vidcut_settings::preferences::ShuttleAudio::ALL {
                            ui.selectable_value(&mut next_mode, mode, mode.name());
                        }
                    });
            });
            if next_mode != audio_mode {
                *patch = Some(PreferencesPatch {
                    player: Some(PlayerPatch {
                        shuttle_audio: Some(next_mode),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            ui.end_row();
            let mut ramp = state["preferences"]["player"]["shuttle_ramp"]
                .as_bool()
                .unwrap_or(true);
            label(ui, "Shuttle Hold Ramp");
            if ui
                .add_enabled(!busy, egui::Checkbox::new(&mut ramp, "Ramp Speed on Hold"))
                .changed()
            {
                *patch = Some(PreferencesPatch {
                    player: Some(PlayerPatch {
                        shuttle_ramp: Some(ramp),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            ui.end_row();
            let named = label(ui, "Shuttle Step");
            ui.horizontal(|ui| {
                let saved = state["preferences"]["player"]["shuttle_step"]
                    .as_f64()
                    .unwrap_or(2.0);
                let field = SecsField {
                    label: named.id,
                    saved,
                    range: 1.25..=8.0,
                    enabled: !busy,
                    refusal: "Shuttle step is 1.25 to 8",
                };
                if let Some(v) = field.show(ui, &mut ui_state.shuttle_step, &mut ui_state.error) {
                    *patch = Some(PreferencesPatch {
                        player: Some(PlayerPatch {
                            shuttle_step: Some(v),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.label("×");
            });
            ui.end_row();
        });
    });
}

fn folder_row(ui: &mut egui::Ui, name: &str, held: &Value, what: &str, reveal: &mut Vec<PathBuf>) {
    label(ui, name);
    ui.horizontal(|ui| {
        ui.label(dim(format!(
            "{} MB in {} {what}",
            held["mb"], held["files"]
        )));
        if ui.button("Show in Folder").clicked() {
            reveal.push(PathBuf::from(held["path"].as_str().unwrap_or_default()));
        }
    });
    ui.end_row();
}

fn cache(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    patch: &mut Option<PreferencesPatch>,
) {
    let saved = &state["preferences"]["cache"];
    let held = &state["cache"];
    page(
        ui,
        "Cache",
        "Kept here, so it isn't made, downloaded or paid for again",
        |ui| {
            grid(ui, "preferences-cache", |ui| {
                folder_row(
                    ui,
                    "Speech Models",
                    &held["models"],
                    "files",
                    &mut ui_state.reveal,
                );
                folder_row(
                    ui,
                    "Paid Replies",
                    &held["replies"],
                    "replies",
                    &mut ui_state.reveal,
                );
                folder_row(ui, "Other Files", held, "files", &mut ui_state.reveal);
                let fixed = saved["limit"] == "gb";
                let named = label(ui, "Size Limit");
                ui.horizontal(|ui| {
                    dialog::switch(ui, |ui| {
                        if ui
                            .add_enabled(!busy, egui::Button::selectable(!fixed, "Share of Disk"))
                            .clicked()
                            && fixed
                        {
                            *patch = Some(PreferencesPatch {
                                cache: Some(CachePatch {
                                    limit: Some(CacheLimit::Percent),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            });
                        }
                        if ui
                            .add_enabled(!busy, egui::Button::selectable(fixed, "Fixed Size"))
                            .clicked()
                            && !fixed
                        {
                            let gb = saved["gb"].as_u64().unwrap_or_else(|| {
                                (held["chosen_mb"].as_u64().unwrap_or(0) / 1024).max(1)
                            });
                            *patch = Some(PreferencesPatch {
                                cache: Some(CachePatch {
                                    limit: Some(CacheLimit::Gb),
                                    gb: Some(gb),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            });
                        }
                    });
                    let (key, range, unit, refusal) = if fixed {
                        ("gb", 1..=u64::MAX, "GB", "The size limit is at least 1 GB")
                    } else {
                        ("percent", 1..=100, "%", "The share is 1 to 100%")
                    };
                    let field = NumberField {
                        label: named.id,
                        saved: saved[key].as_u64().unwrap_or(1),
                        range,
                        unit: Unit::Plain,
                        enabled: !busy,
                        refusal,
                    };
                    if let Some(n) = field.show(ui, &mut ui_state.limit, &mut ui_state.error) {
                        let c = if fixed {
                            CachePatch {
                                gb: Some(n),
                                ..Default::default()
                            }
                        } else {
                            CachePatch {
                                percent: Some(n as u32),
                                ..Default::default()
                            }
                        };
                        *patch = Some(PreferencesPatch {
                            cache: Some(c),
                            ..Default::default()
                        });
                    }
                    ui.label(unit);
                });
                ui.end_row();
                if let Some(limit) = held["limit_mb"].as_u64() {
                    let now = format!("{} GB now", about_gb(limit));
                    ui.label("");
                    ui.label(dim(match held["chosen_mb"].as_u64() {
                        Some(chosen) if limit < chosen => format!(
                            "{now}, keeping {}% of the disk free",
                            held["keep_free_percent"]
                        ),
                        _ => now,
                    }));
                    ui.end_row();
                } else {
                    ui.label("");
                    ui.label(dim("The disk's size can't be read, so nothing is removed"));
                    ui.end_row();
                }
                let mut disk = state["preferences"]["thumbnails"]["disk_cache"] == true;
                label(ui, "Thumbnails");
                if ui
                    .add_enabled(!busy, egui::Checkbox::new(&mut disk, "Keep them on disk"))
                    .changed()
                {
                    *patch = Some(PreferencesPatch {
                        thumbnails: Some(ThumbnailsPatch {
                            disk_cache: Some(disk),
                        }),
                        ..Default::default()
                    });
                }
                ui.end_row();
            });
        },
    );
}

fn services(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    patch: &mut Option<PreferencesPatch>,
) {
    let saved = &state["preferences"]["services"];
    page(
        ui,
        "Services",
        "Paid speech recognition: xAI and Google",
        |ui| {
            for (i, (svc, service, name)) in [
                (SpeechService::Xai, "xai", "xAI"),
                (SpeechService::Google, "google", "Google"),
            ]
            .into_iter()
            .enumerate()
            {
                ui.add_space(4.0);
                ui.label(RichText::new(name).strong());
                let info = &state["services"][service];
                let variable = info["variable"].as_str().unwrap_or_default();
                grid(ui, &format!("preferences-{service}"), |ui| {
                    label(ui, "Key");
                    ui.label(match info["key"].as_str() {
                        Some("environment") => format!("From {variable}"),
                        Some("keychain") => "In the keychain".into(),
                        _ => "Not set".into(),
                    });
                    ui.end_row();
                    label(ui, "New Key");
                    ui.horizontal(|ui| {
                        ui.add_enabled(
                            !busy,
                            egui::TextEdit::singleline(&mut ui_state.keys[i])
                                .password(true)
                                .desired_width(200.0),
                        );
                        let typed = !ui_state.keys[i].trim().is_empty();
                        if ui
                            .add_enabled(!busy && typed, egui::Button::new("Save"))
                            .clicked()
                        {
                            let key = std::mem::take(&mut ui_state.keys[i]);
                            ui_state.keyed =
                                Some(Request::Project(ProjectCommand::ServicesSetKey {
                                    service: svc,
                                    key: Some(key.trim().to_string()),
                                }));
                        }
                        if info["key"] == "keychain"
                            && ui.add_enabled(!busy, egui::Button::new("Remove")).clicked()
                        {
                            ui_state.keyed =
                                Some(Request::Project(ProjectCommand::ServicesRemoveKey {
                                    service: svc,
                                }));
                        }
                    });
                    ui.end_row();
                    let ask = format!("ask_{service}");
                    let mut on = saved[&ask] != false;
                    label(ui, "Before Sending");
                    if ui
                        .add_enabled(!busy, egui::Checkbox::new(&mut on, "Ask"))
                        .changed()
                    {
                        let s = match svc {
                            SpeechService::Xai => ServicesPatch {
                                ask_xai: Some(on),
                                ..Default::default()
                            },
                            SpeechService::Google => ServicesPatch {
                                ask_google: Some(on),
                                ..Default::default()
                            },
                        };
                        *patch = Some(PreferencesPatch {
                            services: Some(s),
                            ..Default::default()
                        });
                    }
                    ui.end_row();
                });
            }
            if state["services"]["xai"]["keychain"] == false {
                dialog::note(ui, "No keychain answers here: use the variables");
            }
        },
    );
}

fn fillers(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    patch: &mut Option<PreferencesPatch>,
) {
    let lists: crate::panels::text::fillers::Lists =
        serde_json::from_value(state["preferences"]["transcripts"]["fillers"].clone())
            .unwrap_or_default();
    page(
        ui,
        "Filler Words",
        "Words Delete Filler Words takes out, unless a project has its own",
        |ui| {
            ui_state.fillers.scope = crate::panels::text::fillers::Scope::All;
            if let Some(change) =
                crate::panels::text::fillers::editor(ui, &mut ui_state.fillers, None, &lists, busy)
            {
                *patch = Some(change.preferences_patch());
            }
        },
    );
}

struct Folders<'a> {
    dialogs: &'a std::sync::Arc<dyn crate::panels::export::Dialogs>,
    project: Option<&'a Path>,
}

fn proxies(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    folders: &Folders,
    patch: &mut Option<PreferencesPatch>,
) {
    let proxies = &state["preferences"]["proxies"];
    page(
        ui,
        "Proxies and Render Cache",
        "Copies the viewer plays for speed; exports read the originals",
        |ui| {
            grid(ui, "preferences-proxies", |ui| {
                let size = label(ui, "Size");
                ui.horizontal(|ui| {
                    let saved = proxies["size"].as_u64().unwrap_or(960);
                    let field = NumberField {
                        label: size.id,
                        saved,
                        range: 16..=7680,
                        unit: Unit::Plain,
                        enabled: !busy,
                        refusal: "The proxy size is even, from 16 to 7680",
                    };
                    if let Some(n) = field.show(ui, &mut ui_state.size, &mut ui_state.error) {
                        if n.is_multiple_of(2) {
                            *patch = Some(PreferencesPatch {
                                proxies: Some(ProxiesPatch {
                                    size: Some(n as u32),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            });
                        } else {
                            ui_state.error = Some("The proxy size is even, from 16 to 7680".into());
                            ui_state.size = saved.to_string();
                        }
                    }
                    ui.label("px, longest side");
                });
                ui.end_row();
                codec(ui, state, busy, patch);
                folder(ui, Folder::Files, state, busy, ui_state, folders, patch);
                let mut auto = proxies["auto"] == true;
                label(ui, "Automatic");
                if ui
                    .add_enabled(
                        !busy,
                        egui::Checkbox::new(&mut auto, "Make proxies by themselves, for:"),
                    )
                    .changed()
                {
                    *patch = Some(PreferencesPatch {
                        proxies: Some(ProxiesPatch {
                            auto: Some(auto),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                ui.end_row();
                let indent = ui.spacing().icon_width + ui.spacing().icon_spacing;
                let mut seq = proxies["image_sequences"] == true;
                ui.label("");
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    if ui
                        .add_enabled(
                            !busy && auto,
                            egui::Checkbox::new(&mut seq, "Image sequences"),
                        )
                        .changed()
                    {
                        *patch = Some(PreferencesPatch {
                            proxies: Some(ProxiesPatch {
                                image_sequences: Some(seq),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                    }
                });
                ui.end_row();
                ui.label("");
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    let label = ui.label("Videos larger than");
                    let saved = |i: usize| proxies["larger_than"][i].as_u64().unwrap_or(1);
                    let field = |i: usize| NumberField {
                        label: label.id,
                        saved: saved(i),
                        range: 1..=100_000,
                        unit: Unit::Plain,
                        enabled: !busy && auto,
                        refusal: "The size needs a width and height of at least 1",
                    };
                    let w = field(0).show(ui, &mut ui_state.larger_w, &mut ui_state.error);
                    ui.label("×");
                    let h = field(1).show(ui, &mut ui_state.larger_h, &mut ui_state.error);
                    if w.is_some() || h.is_some() {
                        let size = [w.unwrap_or(saved(0)) as u32, h.unwrap_or(saved(1)) as u32];
                        *patch = Some(PreferencesPatch {
                            proxies: Some(ProxiesPatch {
                                larger_than: Some(size),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                    }
                });
                ui.end_row();
                ui.label("");
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    let label = ui.label("Videos above");
                    let field = NumberField {
                        label: label.id,
                        saved: proxies["above_mbps"].as_u64().unwrap_or(1),
                        range: 1..=100_000,
                        unit: Unit::Plain,
                        enabled: !busy && auto,
                        refusal: "The bitrate is at least 1 Mb/s",
                    };
                    if let Some(n) = field.show(ui, &mut ui_state.mbps, &mut ui_state.error) {
                        *patch = Some(PreferencesPatch {
                            proxies: Some(ProxiesPatch {
                                above_mbps: Some(n as u32),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                    }
                    ui.label("Mb/s");
                });
                ui.end_row();
            });
            ui.add_space(10.0);
            ui.label(RichText::new("Render Cache").strong());
            render_cache(ui, state, busy, ui_state, folders, patch);
        },
    );
}

fn render_cache(
    ui: &mut egui::Ui,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    folders: &Folders,
    patch: &mut Option<PreferencesPatch>,
) {
    let saved = &state["preferences"]["render_cache"];
    grid(ui, "preferences-render-cache", |ui| {
        let named = label(ui, "Background Render");
        ui.horizontal(|ui| {
            let mut on = saved["background"] == true;
            if ui
                .add_enabled(!busy, egui::Checkbox::new(&mut on, "After"))
                .changed()
            {
                *patch = Some(PreferencesPatch {
                    render_cache: Some(RenderCachePatch {
                        background: Some(on),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            let field = NumberField {
                label: named.id,
                saved: saved["after_secs"].as_u64().unwrap_or(5),
                range: 1..=30,
                unit: Unit::Plain,
                enabled: !busy && on,
                refusal: "The time is 1 to 30 seconds",
            };
            if let Some(n) = field.show(ui, &mut ui_state.after_secs, &mut ui_state.error) {
                *patch = Some(PreferencesPatch {
                    render_cache: Some(RenderCachePatch {
                        after_secs: Some(n as u32),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            ui.label("seconds without activity");
        });
        ui.end_row();
        label(ui, "User Mode");
        ui.horizontal(|ui| {
            for (i, (key, text)) in [
                ("transitions", "Transitions"),
                ("composites", "Composites"),
                ("ai", "AI"),
            ]
            .into_iter()
            .enumerate()
            {
                let mut on = saved[key] == true;
                if ui
                    .add_enabled(!busy, egui::Checkbox::new(&mut on, text))
                    .changed()
                {
                    let rc = match i {
                        0 => RenderCachePatch {
                            transitions: Some(on),
                            ..Default::default()
                        },
                        1 => RenderCachePatch {
                            composites: Some(on),
                            ..Default::default()
                        },
                        _ => RenderCachePatch {
                            ai: Some(on),
                            ..Default::default()
                        },
                    };
                    *patch = Some(PreferencesPatch {
                        render_cache: Some(rc),
                        ..Default::default()
                    });
                }
            }
        });
        ui.end_row();
    });
    let current = saved["codec"].as_str().unwrap_or("auto");
    let own = !Folder::RenderCache.saved(&state["preferences"]).is_empty();
    dialog::advanced(
        ui,
        "render-cache-advanced",
        current != "auto" || own,
        |ui| {
            grid(ui, "preferences-render-cache-advanced", |ui| {
                cache_codec(ui, state, busy, patch);
                folder(
                    ui,
                    Folder::RenderCache,
                    state,
                    busy,
                    ui_state,
                    folders,
                    patch,
                );
            });
        },
    );
}

fn cache_codec(ui: &mut egui::Ui, state: &Value, busy: bool, patch: &mut Option<PreferencesPatch>) {
    let current = state["preferences"]["render_cache"]["codec"]
        .as_str()
        .unwrap_or("auto");
    let choices = state["cache_codecs"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let name = |c: &Value| c["name"].as_str().unwrap_or_default().to_string();
    let selected = choices.iter().find(|c| c["codec"] == current);
    label(ui, "Codec");
    ui.add_enabled_ui(!busy, |ui| {
        egui::ComboBox::from_id_salt("render-cache-codec")
            .selected_text(selected.map_or(current.to_string(), name))
            .show_ui(ui, |ui| {
                for c in &choices {
                    if ui
                        .selectable_label(c["codec"] == current, name(c))
                        .clicked()
                        && let Ok(codec) = serde_json::from_value::<CacheCodec>(c["codec"].clone())
                    {
                        *patch = Some(PreferencesPatch {
                            render_cache: Some(RenderCachePatch {
                                codec: Some(codec),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                    }
                }
            });
    });
    ui.end_row();
    let line = match (current, selected.and_then(|c| c["uses"].as_str())) {
        ("auto", _) => None,
        (_, Some(uses)) => Some(dim(format!("Made by {}", by(uses)))),
        (_, None) => Some(
            RichText::new("Nothing here makes it: the cache stays empty")
                .color(ui.visuals().warn_fg_color),
        ),
    };
    if let Some(line) = line {
        ui.label("");
        ui.add(egui::Label::new(line).wrap());
        ui.end_row();
    }
}

fn by(uses: &str) -> &str {
    uses.split_once(", ").map_or(uses, |(_, by)| by)
}

fn folder(
    ui: &mut egui::Ui,
    which: Folder,
    state: &Value,
    busy: bool,
    ui_state: &mut PreferencesUi,
    folders: &Folders,
    patch: &mut Option<PreferencesPatch>,
) {
    let saved = which.saved(&state["preferences"]);
    let own = !Folder::RenderCache.saved(&state["preferences"]).is_empty();
    let (hint, title, every) = match which {
        Folder::Files if own => (
            "Project Folder",
            "Folder",
            "Every project's proxies are here",
        ),
        Folder::Files => (
            "Project Folder",
            "Folder",
            "Every project's proxies and render cache are here",
        ),
        Folder::RenderCache => (
            "Folder Above",
            "Render Cache Folder",
            "Every project's render cache is here",
        ),
    };
    let label = label(ui, "Folder");
    let text = &mut ui_state.folders[which as usize];
    ui.horizontal(|ui| {
        let r = ui
            .add_enabled(
                !busy,
                egui::TextEdit::singleline(text)
                    .hint_text(hint)
                    .desired_width(230.0),
            )
            .labelled_by(label.id);
        let typed = text.trim();
        if r.lost_focus() && !busy && typed != saved {
            *patch = Some(which.patch(Path::new(typed)));
        }
        let choose = ui.add_enabled(
            !busy && ui_state.choosing_folder.is_none(),
            egui::Button::new("Choose…"),
        );
        if choose.clicked() {
            let dialogs = folders.dialogs.clone();
            let start = match folders.project {
                Some(dir) => dir.join(saved),
                None => PathBuf::from(saved),
            };
            let start = if start.is_dir() {
                start
            } else {
                folders.project.map(Path::to_path_buf).unwrap_or_default()
            };
            let picked = Picked::ask(ui.ctx(), dialogs.pick_folder(title, &start));
            ui_state.choosing_folder = Some((which, picked));
        }
        if !saved.is_empty() && ui.add_enabled(!busy, egui::Button::new("Reset")).clicked() {
            *patch = Some(which.patch(Path::new("")));
        }
    });
    ui.end_row();
    if which == Folder::RenderCache && saved.is_empty() {
        return;
    }
    let shown = match folders.project {
        _ if Path::new(saved).is_absolute() => every.to_string(),
        Some(dir) if saved.is_empty() => format!("This project's: {}", dir.display()),
        Some(dir) => format!("This project's: {}", dir.join(saved).display()),
        None => "In each project's folder".to_string(),
    };
    ui.label("");
    ui.add(egui::Label::new(dim(shown)).wrap());
    ui.end_row();
}

fn codec(ui: &mut egui::Ui, state: &Value, busy: bool, patch: &mut Option<PreferencesPatch>) {
    let current = state["preferences"]["proxies"]["codec"]
        .as_str()
        .unwrap_or("auto");
    let choices = state["proxy_codecs"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let made = |c: &Value| {
        let uses = c["uses"].as_str().unwrap_or_default();
        let (codec, by) = uses.split_once(", ").unwrap_or((uses, ""));
        (codec.to_string(), by.to_string())
    };
    let name = |c: &Value| {
        let (codec, _) = made(c);
        match c["codec"].as_str().unwrap_or_default() {
            "auto" if codec.is_empty() => "Automatic".to_string(),
            "auto" => format!("Automatic ({codec})"),
            _ if codec.is_empty() => c["codec"].as_str().unwrap_or_default().to_string(),
            _ => codec,
        }
    };
    let how = |c: &Value| {
        let (_, by) = made(c);
        let plays = match c["plays_on"].as_str() {
            Some(decoder) => format!("played on the GPU ({decoder})"),
            None => "played on the CPU".to_string(),
        };
        match by.as_str() {
            "" => "Nothing here makes it".to_string(),
            by => format!("Made by {by}, {plays}"),
        }
    };
    let selected = choices.iter().find(|c| c["codec"] == current);
    label(ui, "Codec");
    ui.add_enabled_ui(!busy, |ui| {
        egui::ComboBox::from_id_salt("proxy-codec")
            .selected_text(selected.map_or(current.to_string(), name))
            .show_ui(ui, |ui| {
                for c in &choices {
                    if ui
                        .selectable_label(c["codec"] == current, name(c))
                        .clicked()
                        && let Ok(codec) = serde_json::from_value::<ProxyCodec>(c["codec"].clone())
                    {
                        *patch = Some(PreferencesPatch {
                            proxies: Some(ProxiesPatch {
                                codec: Some(codec),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                    }
                }
            });
    });
    ui.end_row();
    if let Some(c) = selected {
        ui.label("");
        ui.add(egui::Label::new(dim(how(c))).wrap());
        ui.end_row();
    }
}

#[cfg(test)]
mod tests {
    use vidcut_settings::shortcuts::{Action, Bindings};

    use super::{about_gb, gb, mb_of, without_key};

    #[test]
    fn remove_takes_the_key_out_of_its_slot() {
        assert_eq!(
            without_key(&Bindings::default(), Action::PlayOrStop, 0).and_then(Result::ok),
            Some([(Action::PlayOrStop, Vec::new())].into_iter().collect())
        );
    }

    #[test]
    fn remove_sends_nothing_when_the_key_is_already_gone() {
        assert!(without_key(&Bindings::default(), Action::PlayOrStop, 1).is_none());
    }

    #[test]
    fn whole_gigabytes_show_without_decimals() {
        assert_eq!(gb(8192), "8");
    }

    #[test]
    fn a_part_of_a_gigabyte_shows_two_decimals_at_most() {
        assert_eq!(gb(1536), "1.5");
    }

    #[test]
    fn a_large_size_reads_in_whole_gigabytes() {
        assert_eq!(about_gb(31569), "31");
    }

    #[test]
    fn a_comma_reads_as_a_decimal_point() {
        assert_eq!(mb_of("1,5"), Some(1536));
    }
}
