use std::collections::VecDeque;
use std::path::Path;

use eframe::egui::{self, Key, Modifiers, RichText, text::LayoutJob};
use serde_json::Value;
use vidcut_commands::{
    ClipView, EditCommand, GuiPage, GuiPanel, GuiShow, OfflineCompare, OneOrMany, Page, PlayerStep,
    ProjectCommand, Request, ScrollbarMode, TimecodeDisplay, TimelineCommand, TimelineOptions,
    TimelineRef, ViewerBackground, ViewerMode, ViewerSet, WaveformStyle, WindowCommand,
};
use vidcut_project::model::SheetId;
use vidcut_project::time::{Keyword, TimeSpec};
use vidcut_settings::preferences::{
    AppearancePatch, ColorPrefsPatch, EditingPatch, GpuPatch, PlayerPatch, PreferencesPatch,
    ShuttleAudio, ThumbnailsPatch, ViewerPrefsPatch,
};
use vidcut_settings::shortcuts::{Action, Keys, Panel, SHORTCUTS};

use crate::bridge;
use crate::controls::ask::Ask;
use crate::controls::command::vidcut_command;
use crate::controls::dialog::escape_cancels;
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;

const MRU_CAP: usize = 20;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PaletteFilter {
    #[default]
    All,
    Actions,
    Settings,
    Navigate,
    Recent,
}

impl PaletteFilter {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Actions,
        Self::Settings,
        Self::Navigate,
        Self::Recent,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Actions => "Actions",
            Self::Settings => "Settings",
            Self::Navigate => "Navigate",
            Self::Recent => "Recent",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubPicker {
    Pages,
    Layouts,
    Themes,
    Timelines,
    Markers,
}

impl SubPicker {
    fn title(self) -> &'static str {
        match self {
            Self::Pages => "Switch Page",
            Self::Layouts => "Load Layout Preset",
            Self::Themes => "Switch Theme",
            Self::Timelines => "Jump to Timeline",
            Self::Markers => "Jump to Marker",
        }
    }

    const ALL: [Self; 5] = [
        Self::Pages,
        Self::Layouts,
        Self::Themes,
        Self::Timelines,
        Self::Markers,
    ];

    fn prefix(self) -> &'static str {
        match self {
            Self::Pages => "page:",
            Self::Layouts => "layout:",
            Self::Themes => "theme:",
            Self::Timelines => "timeline:",
            Self::Markers => "marker:",
        }
    }

    fn key(self, pick: &str) -> String {
        format!("{}{pick}", self.prefix())
    }
}

#[derive(Debug, Default)]
pub(crate) struct PaletteState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) focus: bool,
    pub(crate) selected: usize,
    pub(crate) filter: PaletteFilter,
    pub(crate) picker: Option<SubPicker>,
    pub(crate) recent: VecDeque<String>,
    pub(crate) prefs_ask: Option<Ask>,
    pub(crate) prefs_state: Option<Value>,
    pub(crate) rebind_ask: Option<Ask>,
    pub(crate) capturing: Option<Action>,
    pub(crate) capture_error: Option<String>,
    pub(crate) scroll_to_selected: bool,
    pub(crate) themes_cache: Vec<(String, String)>,
}

impl PaletteState {
    fn record_recent(&mut self, key: String) {
        self.recent.retain(|k| k != &key);
        self.recent.push_front(key);
        while self.recent.len() > MRU_CAP {
            self.recent.pop_back();
        }
    }

    fn recent_rank(&self, key: &str) -> Option<usize> {
        self.recent.iter().position(|k| k == key)
    }
}

#[derive(Clone)]
enum EntryKind {
    Action {
        action: Action,
        shortcut: String,
        cli: Option<Request>,
    },
    Toggle {
        value: bool,
        request: Request,
    },
    Cycle {
        current: String,
        options: Vec<(String, Request)>,
    },
    Picker {
        picker: SubPicker,
    },
    Command {
        request: Request,
        active: bool,
    },
}

struct PaletteEntry {
    key: String,
    label: String,
    category: &'static str,
    filter: PaletteFilter,
    available: bool,
    kind: EntryKind,
}

struct ScoredEntry {
    entry: PaletteEntry,
    score: i32,
    positions: Vec<usize>,
}

pub(crate) fn fuzzy_score(query: &str, haystack: &str) -> Option<(i32, Vec<usize>)> {
    let query = query.trim();
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let q: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let h: Vec<(usize, char)> = haystack
        .chars()
        .enumerate()
        .map(|(i, c)| (i, c.to_lowercase().next().unwrap_or(c)))
        .collect();
    let mut qi = 0usize;
    let mut score = 0i32;
    let mut prev_match: Option<usize> = None;
    let mut positions = Vec::with_capacity(q.len());
    let chars: Vec<char> = haystack.chars().collect();
    for (hi, (_, ch)) in h.iter().enumerate() {
        if qi < q.len() && *ch == q[qi] {
            positions.push(hi);
            score += 10;
            if hi == 0 {
                score += 20;
            } else {
                let prev = chars[hi - 1];
                if !prev.is_alphanumeric() || (prev.is_lowercase() && chars[hi].is_uppercase()) {
                    score += 14;
                }
            }
            if hi > 0 && prev_match == Some(hi - 1) {
                score += 16;
            } else if let Some(p) = prev_match {
                score -= ((hi - p) as i32).min(8);
            }
            prev_match = Some(hi);
            qi += 1;
        }
    }
    if qi == q.len() {
        score -= (chars.len() as i32) / 6;
        Some((score, positions))
    } else {
        None
    }
}

pub(crate) fn format_cli_command(project: Option<&Path>, request: &Request) -> String {
    let method = request.method();
    let mut params = serde_json::to_value(request)
        .ok()
        .and_then(|mut v| v.as_object_mut().and_then(|o| o.remove("params")))
        .unwrap_or_else(|| Value::Object(Default::default()));
    if let Some(obj) = params.as_object_mut() {
        obj.retain(|_, v| !v.is_null());
    }
    let project = (!request.is_projectless()).then_some(project).flatten();
    vidcut_command(project, &method, &params)
}

fn split_query(raw: &str, current: PaletteFilter) -> (PaletteFilter, &str) {
    let trimmed = raw.trim_start();
    if let Some(rest) = trimmed.strip_prefix('>') {
        (PaletteFilter::Actions, rest.trim_start())
    } else if let Some(rest) = trimmed.strip_prefix('@') {
        (PaletteFilter::Settings, rest.trim_start())
    } else if let Some(rest) = trimmed.strip_prefix('/') {
        (PaletteFilter::Navigate, rest.trim_start())
    } else {
        (current, trimmed)
    }
}

fn highlighted_label(
    text: &str,
    positions: &[usize],
    base_color: egui::Color32,
    accent: egui::Color32,
    font: egui::FontId,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut buf = String::new();
    let mut last_hot = None;
    for (idx, ch) in text.chars().enumerate() {
        let hot = positions.contains(&idx);
        if last_hot.is_some_and(|w| w != hot) && !buf.is_empty() {
            let color = if last_hot == Some(true) {
                accent
            } else {
                base_color
            };
            job.append(&buf, 0.0, egui::TextFormat::simple(font.clone(), color));
            buf.clear();
        }
        last_hot = Some(hot);
        buf.push(ch);
    }
    if !buf.is_empty() {
        let color = if last_hot == Some(true) {
            accent
        } else {
            base_color
        };
        job.append(&buf, 0.0, egui::TextFormat::simple(font, color));
    }
    job
}

fn action_cli(action: Action) -> Option<Request> {
    Some(match action {
        Action::PlayOrStop => Request::Window(WindowCommand::PlayerToggle { viewer: None }),
        Action::Stop => Request::Window(WindowCommand::PlayerPause { viewer: None }),
        Action::FrameBack => Request::Window(WindowCommand::PlayerStep(PlayerStep {
            frames: -1,
            viewer: None,
        })),
        Action::FrameForward => Request::Window(WindowCommand::PlayerStep(PlayerStep {
            frames: 1,
            viewer: None,
        })),
        Action::TimelineStart => Request::Window(WindowCommand::PlayerSeek {
            at: TimeSpec::Keyword(Keyword::Start),
            viewer: None,
            fast: false,
        }),
        Action::AudioScrubbing => Request::Window(WindowCommand::PlayerAudioScrubbing { on: None }),
        Action::Loop => Request::Window(WindowCommand::PlayerLoop { on: None }),
        Action::MarkIn => Request::Timeline(TimelineCommand::MarksSet {
            part: None,
            mark_in: Some(TimeSpec::Keyword(Keyword::Playhead)),
            out: None,
            duration: None,
        }),
        Action::MarkOut => Request::Timeline(TimelineCommand::MarksSet {
            part: None,
            mark_in: None,
            out: Some(TimeSpec::Keyword(Keyword::Playhead)),
            duration: None,
        }),
        Action::ClearMarks => Request::Timeline(TimelineCommand::MarksClear { part: None }),
        Action::Split => Request::Edit(EditCommand::EditSplit {
            at: OneOrMany::One(TimeSpec::Keyword(Keyword::Playhead)),
            clips: Vec::new(),
            alone: false,
        }),
        Action::Undo => Request::Project(ProjectCommand::HistoryUndo(Default::default())),
        Action::Redo => Request::Project(ProjectCommand::HistoryRedo(Default::default())),
        Action::PinInspector => Request::Window(WindowCommand::GuiInspectorPin {
            clip: None,
            pinned: None,
        }),
        Action::Preferences => {
            Request::Window(WindowCommand::GuiShow(GuiShow::new(GuiPanel::Preferences)))
        }
        Action::Help => Request::Window(WindowCommand::GuiShow(GuiShow::new(GuiPanel::Help))),
        Action::CommandPalette => Request::Window(WindowCommand::GuiShow(GuiShow::new(
            GuiPanel::CommandPalette,
        ))),
        _ => return None,
    })
}

fn shuttle_audio_label(mode: ShuttleAudio) -> &'static str {
    match mode {
        ShuttleAudio::Speech => "Speech",
        ShuttleAudio::Spectral => "Spectral",
        ShuttleAudio::Varispeed => "Varispeed",
    }
}

fn viewer_bg_label(bg: ViewerBackground) -> &'static str {
    match bg {
        ViewerBackground::Black => "Black",
        ViewerBackground::Checkerboard => "Checkerboard",
        ViewerBackground::Grey => "Grey",
        ViewerBackground::AlertRed => "Alert Red",
    }
}

fn tc_display_label(tc: TimecodeDisplay) -> &'static str {
    match tc {
        TimecodeDisplay::Auto => "Auto",
        TimecodeDisplay::SourceTimecode => "Source TC",
        TimecodeDisplay::SourceFrame => "Source Frame",
        TimecodeDisplay::RecordTimecode => "Record TC",
        TimecodeDisplay::RecordFrame => "Record Frame",
        TimecodeDisplay::Timer1 => "Timer 1",
        TimecodeDisplay::Timer2 => "Timer 2",
    }
}

fn pref_bool(state: Option<&Value>, group: &str, key: &str, default: bool) -> bool {
    state
        .and_then(|v| v["preferences"][group][key].as_bool())
        .unwrap_or(default)
}

impl Workspace {
    pub(crate) fn open_palette(&mut self, ctx: &egui::Context) {
        self.pages.palette.open = true;
        self.pages.palette.focus = true;
        self.pages.palette.query.clear();
        self.pages.palette.selected = 0;
        self.pages.palette.picker = None;
        self.pages.end_capture(None);
        self.pages.saved_layouts = bridge::ask().saved_layouts();
        self.pages.palette.themes_cache = crate::bridge::ask()
            .themes()
            .into_iter()
            .filter(|t| t.error.is_none())
            .map(|t| (t.name, t.title))
            .collect();
        self.pages.palette.prefs_ask = Some(Ask::send_request(
            &self.live,
            ctx,
            Request::Project(ProjectCommand::PreferencesGet {}),
        ));
    }

    fn action_available(&self, sheet_id: &SheetId, action: Action) -> bool {
        if matches!(
            action,
            Action::Preferences | Action::Help | Action::CommandPalette
        ) {
            return true;
        }
        if self.project().is_none() {
            return false;
        }
        if matches!(action, Action::SaveToRegister) {
            return self.desk.page != Page::Export
                && (!self.snap.selection.clips.is_empty()
                    || self.valid_pinned_clip(sheet_id).is_some());
        }
        if matches!(action, Action::PasteFromRegister) {
            return self.desk.page != Page::Export && !self.snap.selection.clips.is_empty();
        }
        if matches!(action, Action::PinInspector) {
            return self.valid_pinned_clip(sheet_id).is_some()
                || !self.snap.selection.clips.is_empty();
        }
        match action.panel() {
            Panel::Color => self.desk.page == Page::Color,
            Panel::Effects => self.desk.page == Page::Effects,
            Panel::Keyframes => self.keys_in_view(),
            Panel::Transcription => self.text.opened(GuiPanel::Transcription) == Some(true),
            Panel::App => true,
        }
    }

    fn build_root_entries(&self, sheet_id: &SheetId) -> Vec<PaletteEntry> {
        let mut out = Vec::new();
        let has_project = self.project().is_some();
        for picker in SubPicker::ALL {
            let avail = match picker {
                SubPicker::Pages | SubPicker::Timelines | SubPicker::Markers => has_project,
                SubPicker::Layouts | SubPicker::Themes => true,
            };
            out.push(PaletteEntry {
                key: format!("pick:{:?}", picker),
                label: format!("{}…", picker.title()),
                category: "Navigate",
                filter: PaletteFilter::Navigate,
                available: avail,
                kind: EntryKind::Picker { picker },
            });
        }
        self.push_settings_entries(sheet_id, &mut out);
        let bindings = &self.snap.bindings;
        for s in SHORTCUTS {
            let Keys::Own(action, _) = s.keys else {
                continue;
            };
            let keys: Vec<String> = bindings.keys(action).iter().map(|k| k.shown()).collect();
            out.push(PaletteEntry {
                key: format!("act:{}", action.name()),
                label: s.title.to_string(),
                category: s.group.title(),
                filter: PaletteFilter::Actions,
                available: self.action_available(sheet_id, action),
                kind: EntryKind::Action {
                    action,
                    shortcut: keys.join(" / "),
                    cli: action_cli(action),
                },
            });
        }
        out
    }

    fn push_settings_entries(&self, sheet_id: &SheetId, out: &mut Vec<PaletteEntry>) {
        let tl = self.timeline.options();
        let prefs = self.pages.palette.prefs_state.as_ref();
        let timeline_toggle = |set: fn(&mut TimelineOptions, bool), v: bool| {
            let mut options = TimelineOptions::default();
            set(&mut options, v);
            Request::Window(WindowCommand::GuiTimeline {
                options,
                track_heights: Default::default(),
            })
        };
        let pref_toggle =
            |patch: PreferencesPatch| Request::Project(ProjectCommand::PreferencesSet(patch));
        let pinned = self.valid_pinned_clip(sheet_id).is_some();
        let toggles: Vec<(&str, &str, bool, Request, bool)> = vec![
            (
                "set:layout_locked",
                "Lock Workspace Layout",
                self.pages.layout_locked,
                Request::Window(WindowCommand::GuiLayoutLock {
                    locked: Some(!self.pages.layout_locked),
                }),
                true,
            ),
            (
                "set:pin_inspector",
                "Pin Inspector",
                pinned,
                Request::Window(WindowCommand::GuiInspectorPin {
                    clip: None,
                    pinned: Some(!pinned),
                }),
                self.project().is_some() && (pinned || !self.snap.selection.clips.is_empty()),
            ),
            (
                "set:snap",
                "Timeline Snap",
                tl.snapping,
                timeline_toggle(|o, v| o.snap = Some(v), !tl.snapping),
                true,
            ),
            (
                "set:linked",
                "Linked Selection",
                tl.linked_selection,
                timeline_toggle(|o, v| o.linked_selection = Some(v), !tl.linked_selection),
                true,
            ),
            (
                "set:waveforms",
                "Show Waveforms",
                tl.waveforms,
                timeline_toggle(|o, v| o.waveforms = Some(v), !tl.waveforms),
                true,
            ),
            (
                "set:non_rectified",
                "Non-Rectified Waveforms",
                tl.non_rectified,
                timeline_toggle(|o, v| o.non_rectified = Some(v), !tl.non_rectified),
                true,
            ),
            (
                "set:full_waveforms",
                "Full Waveforms",
                tl.full_waveforms,
                timeline_toggle(|o, v| o.full_waveforms = Some(v), !tl.full_waveforms),
                true,
            ),
            (
                "set:waveform_borders",
                "Waveform Borders",
                tl.waveform_borders,
                timeline_toggle(|o, v| o.waveform_borders = Some(v), !tl.waveform_borders),
                true,
            ),
            (
                "set:layered",
                "Layered Audio",
                tl.layered,
                timeline_toggle(|o, v| o.layered = Some(v), !tl.layered),
                true,
            ),
            (
                "set:preview_marks",
                "Show Preview Marks",
                tl.preview_marks,
                timeline_toggle(|o, v| o.preview_marks = Some(v), !tl.preview_marks),
                true,
            ),
            (
                "set:follow_playhead",
                "Selection Follows Playhead",
                tl.selection_follows_playhead,
                timeline_toggle(
                    |o, v| o.selection_follows_playhead = Some(v),
                    !tl.selection_follows_playhead,
                ),
                true,
            ),
            (
                "set:exclusive_solo",
                "Exclusive Solo",
                tl.exclusive_solo,
                timeline_toggle(|o, v| o.exclusive_solo = Some(v), !tl.exclusive_solo),
                true,
            ),
            (
                "set:min_subs",
                "Minimize Subtitle Tracks",
                tl.minimize_subtitles,
                timeline_toggle(
                    |o, v| o.minimize_subtitles = Some(v),
                    !tl.minimize_subtitles,
                ),
                true,
            ),
            (
                "set:audio_scrub",
                "Audio Scrubbing",
                self.snap.audio_scrubbing,
                Request::Window(WindowCommand::PlayerAudioScrubbing {
                    on: Some(!self.snap.audio_scrubbing),
                }),
                self.project().is_some(),
            ),
            (
                "set:loop",
                "Loop Playback",
                self.snap.looping,
                Request::Window(WindowCommand::PlayerLoop {
                    on: Some(!self.snap.looping),
                }),
                self.project().is_some(),
            ),
            (
                "set:post_roll",
                "Playback Post-Roll",
                self.snap.playback_post_roll,
                Request::Window(WindowCommand::PlayerPostRoll {
                    on: Some(!self.snap.playback_post_roll),
                }),
                self.project().is_some(),
            ),
            (
                "set:fast_review",
                "Fast Review",
                self.snap.fast_review,
                Request::Window(WindowCommand::PlayerFastReview {
                    on: Some(!self.snap.fast_review),
                }),
                self.project().is_some(),
            ),
            (
                "set:shuttle_ramp",
                "Shuttle Ramp Speed",
                self.snap.shuttle_ramp,
                pref_toggle(PreferencesPatch {
                    player: Some(PlayerPatch {
                        shuttle_ramp: Some(!self.snap.shuttle_ramp),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:gpu_accel",
                "GPU Acceleration",
                pref_bool(prefs, "gpu", "acceleration", true),
                pref_toggle(PreferencesPatch {
                    gpu: Some(GpuPatch {
                        acceleration: Some(!pref_bool(prefs, "gpu", "acceleration", true)),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:gpu_dec",
                "GPU Hardware Decoding",
                pref_bool(prefs, "gpu", "decoding", true),
                pref_toggle(PreferencesPatch {
                    gpu: Some(GpuPatch {
                        decoding: Some(!pref_bool(prefs, "gpu", "decoding", true)),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:thumb_cache",
                "Thumbnail Disk Cache",
                pref_bool(prefs, "thumbnails", "disk_cache", true),
                pref_toggle(PreferencesPatch {
                    thumbnails: Some(ThumbnailsPatch {
                        disk_cache: Some(!pref_bool(prefs, "thumbnails", "disk_cache", true)),
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:upscale",
                "Upscale Viewer Preview",
                self.snap.show_upscale,
                pref_toggle(PreferencesPatch {
                    viewer: Some(ViewerPrefsPatch {
                        upscale: Some(!self.snap.show_upscale),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:decompose",
                "Decompose Compounds on Edit",
                self.snap.decompose_on_edit,
                pref_toggle(PreferencesPatch {
                    editing: Some(EditingPatch {
                        decompose_on_edit: Some(!self.snap.decompose_on_edit),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:create_tracks",
                "Create Tracks on Edit",
                self.snap.create_tracks_on_edit,
                pref_toggle(PreferencesPatch {
                    editing: Some(EditingPatch {
                        create_tracks_on_edit: Some(!self.snap.create_tracks_on_edit),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:shadow",
                "Show Playhead Shadow",
                self.snap.show_playhead_shadow,
                pref_toggle(PreferencesPatch {
                    editing: Some(EditingPatch {
                        show_playhead_shadow: Some(!self.snap.show_playhead_shadow),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:single_trim",
                "Single Viewer Trim Editor",
                self.snap.trim_editor_single_viewer,
                pref_toggle(PreferencesPatch {
                    editing: Some(EditingPatch {
                        trim_editor_single_viewer: Some(!self.snap.trim_editor_single_viewer),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:in_out_paste",
                "Prioritize In/Out Paste",
                self.snap.prioritize_in_out_paste,
                pref_toggle(PreferencesPatch {
                    editing: Some(EditingPatch {
                        prioritize_in_out_paste: Some(!self.snap.prioritize_in_out_paste),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:color_thumbs",
                "Show Color Thumbnails",
                self.snap.show_thumbnails,
                pref_toggle(PreferencesPatch {
                    color: Some(ColorPrefsPatch {
                        show_thumbnails: Some(!self.snap.show_thumbnails),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
            (
                "set:no_thumb_refresh",
                "Disable Color Thumb Refresh",
                self.snap.disable_thumbnail_refresh,
                pref_toggle(PreferencesPatch {
                    color: Some(ColorPrefsPatch {
                        disable_thumbnail_refresh: Some(!self.snap.disable_thumbnail_refresh),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                true,
            ),
        ];
        for (key, label, value, request, available) in toggles {
            out.push(PaletteEntry {
                key: key.into(),
                label: label.into(),
                category: "Settings",
                filter: PaletteFilter::Settings,
                available,
                kind: EntryKind::Toggle { value, request },
            });
        }
        out.push(PaletteEntry {
            key: "set:shuttle_audio".into(),
            label: "Shuttle Audio Mode".into(),
            category: "Settings",
            filter: PaletteFilter::Settings,
            available: true,
            kind: EntryKind::Cycle {
                current: shuttle_audio_label(self.snap.shuttle_audio).into(),
                options: ShuttleAudio::ALL
                    .into_iter()
                    .map(|m| {
                        (
                            shuttle_audio_label(m).to_string(),
                            pref_toggle(PreferencesPatch {
                                player: Some(PlayerPatch {
                                    shuttle_audio: Some(m),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            }),
                        )
                    })
                    .collect(),
            },
        });
        out.push(PaletteEntry {
            key: "set:shuttle_step".into(),
            label: "Shuttle Step Multiplier".into(),
            category: "Settings",
            filter: PaletteFilter::Settings,
            available: true,
            kind: EntryKind::Cycle {
                current: format!("{:.1}x", self.snap.shuttle_step),
                options: [1.5, 2.0, 3.0]
                    .into_iter()
                    .map(|v| {
                        (
                            format!("{v:.1}x"),
                            pref_toggle(PreferencesPatch {
                                player: Some(PlayerPatch {
                                    shuttle_step: Some(v),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            }),
                        )
                    })
                    .collect(),
            },
        });
        out.push(PaletteEntry {
            key: "set:clip_view".into(),
            label: "Timeline Clip View".into(),
            category: "Settings",
            filter: PaletteFilter::Settings,
            available: true,
            kind: EntryKind::Cycle {
                current: match tl.clip_view {
                    ClipView::ColorStrip => "Color Strip".into(),
                    v => format!("{v:?}"),
                },
                options: [
                    (ClipView::Filmstrip, "Filmstrip"),
                    (ClipView::Thumbnail, "Thumbnail"),
                    (ClipView::ColorStrip, "Color Strip"),
                    (ClipView::None, "None"),
                ]
                .into_iter()
                .map(|(v, label)| {
                    (
                        label.to_string(),
                        Request::Window(WindowCommand::GuiTimeline {
                            options: TimelineOptions {
                                clip_view: Some(v),
                                ..Default::default()
                            },
                            track_heights: Default::default(),
                        }),
                    )
                })
                .collect(),
            },
        });
        out.push(PaletteEntry {
            key: "set:waveform_style".into(),
            label: "Waveform Style".into(),
            category: "Settings",
            filter: PaletteFilter::Settings,
            available: true,
            kind: EntryKind::Cycle {
                current: tl.waveform_style.label().into(),
                options: WaveformStyle::ALL
                    .into_iter()
                    .map(|v| {
                        (
                            v.label().to_string(),
                            Request::Window(WindowCommand::GuiTimeline {
                                options: TimelineOptions {
                                    waveform_style: Some(v),
                                    ..Default::default()
                                },
                                track_heights: Default::default(),
                            }),
                        )
                    })
                    .collect(),
            },
        });
        out.push(PaletteEntry {
            key: "set:scrollbar_mode".into(),
            label: "Scrollbar Mode".into(),
            category: "Settings",
            filter: PaletteFilter::Settings,
            available: true,
            kind: EntryKind::Cycle {
                current: tl.scrollbar_mode.label().into(),
                options: ScrollbarMode::ALL
                    .into_iter()
                    .map(|v| {
                        (
                            v.label().to_string(),
                            Request::Window(WindowCommand::GuiTimeline {
                                options: TimelineOptions {
                                    scrollbar_mode: Some(v),
                                    ..Default::default()
                                },
                                track_heights: Default::default(),
                            }),
                        )
                    })
                    .collect(),
            },
        });
        out.push(PaletteEntry {
            key: "set:viewer_bg".into(),
            label: "Viewer Background".into(),
            category: "Settings",
            filter: PaletteFilter::Settings,
            available: true,
            kind: EntryKind::Cycle {
                current: viewer_bg_label(self.viewer.background()).into(),
                options: [
                    ViewerBackground::Black,
                    ViewerBackground::Grey,
                    ViewerBackground::Checkerboard,
                    ViewerBackground::AlertRed,
                ]
                .into_iter()
                .map(|v| {
                    (
                        viewer_bg_label(v).to_string(),
                        Request::Window(WindowCommand::GuiTimeline {
                            options: TimelineOptions {
                                viewer_background: Some(v),
                                ..Default::default()
                            },
                            track_heights: Default::default(),
                        }),
                    )
                })
                .collect(),
            },
        });
        out.push(PaletteEntry {
            key: "set:offline_compare".into(),
            label: "Offline Compare Mode".into(),
            category: "Settings",
            filter: PaletteFilter::Settings,
            available: true,
            kind: EntryKind::Cycle {
                current: tl.offline_compare.label().into(),
                options: OfflineCompare::ALL
                    .into_iter()
                    .map(|v| {
                        (
                            v.label().to_string(),
                            Request::Window(WindowCommand::GuiTimeline {
                                options: TimelineOptions {
                                    offline_compare: Some(v),
                                    ..Default::default()
                                },
                                track_heights: Default::default(),
                            }),
                        )
                    })
                    .collect(),
            },
        });
        out.push(PaletteEntry {
            key: "set:tc_display".into(),
            label: "Timecode Display".into(),
            category: "Settings",
            filter: PaletteFilter::Settings,
            available: self.project().is_some(),
            kind: EntryKind::Cycle {
                current: tc_display_label(self.snap.timecode_display).into(),
                options: [
                    TimecodeDisplay::Auto,
                    TimecodeDisplay::SourceTimecode,
                    TimecodeDisplay::SourceFrame,
                    TimecodeDisplay::RecordTimecode,
                    TimecodeDisplay::RecordFrame,
                    TimecodeDisplay::Timer1,
                    TimecodeDisplay::Timer2,
                ]
                .into_iter()
                .map(|v| {
                    (
                        tc_display_label(v).to_string(),
                        Request::Window(WindowCommand::ViewerSet(ViewerSet {
                            display: Some(v),
                            ..Default::default()
                        })),
                    )
                })
                .collect(),
            },
        });
    }

    fn recent_picks(&self, sheet_id: &SheetId) -> Vec<PaletteEntry> {
        let recent = &self.pages.palette.recent;
        (SubPicker::ALL.into_iter())
            .filter(|p| recent.iter().any(|key| key.starts_with(p.prefix())))
            .flat_map(|p| self.build_picker_entries(sheet_id, p))
            .filter(|e| self.pages.palette.recent_rank(&e.key).is_some())
            .collect()
    }

    fn own_key(&self, picker: SubPicker, id: impl std::fmt::Display) -> String {
        let project = self.snap.project.as_ref().map(|p| p.path.display());
        picker.key(&project.map_or_else(String::new, |path| format!("{path}:{id}")))
    }

    fn build_picker_entries(&self, sheet_id: &SheetId, picker: SubPicker) -> Vec<PaletteEntry> {
        match picker {
            SubPicker::Pages => [
                (Page::Cut, "Cut"),
                (Page::Edit, "Edit"),
                (Page::Effects, "Effects"),
                (Page::Color, "Color"),
                (Page::Export, "Export"),
                (Page::Audio, "Audio"),
            ]
            .into_iter()
            .map(|(p, label)| PaletteEntry {
                key: picker.key(&format!("{p:?}")),
                label: label.into(),
                category: "Page",
                filter: PaletteFilter::Navigate,
                available: self.project().is_some() || p == Page::Cut,
                kind: EntryKind::Command {
                    request: Request::Window(WindowCommand::GuiPage(GuiPage::new(p))),
                    active: self.desk.page == p,
                },
            })
            .collect(),
            SubPicker::Layouts => {
                let mut entries: Vec<PaletteEntry> = self
                    .pages
                    .saved_layouts
                    .iter()
                    .map(|name| PaletteEntry {
                        key: picker.key(name),
                        label: name.clone(),
                        category: "Layout",
                        filter: PaletteFilter::Navigate,
                        available: true,
                        kind: EntryKind::Command {
                            request: Request::Window(WindowCommand::GuiLayoutLoad {
                                name: name.clone(),
                            }),
                            active: self.pages.active_layout.eq_ignore_ascii_case(name),
                        },
                    })
                    .collect();
                entries.push(PaletteEntry {
                    key: picker.key(""),
                    label: "Reset Layout".into(),
                    category: "Layout",
                    filter: PaletteFilter::Navigate,
                    available: true,
                    kind: EntryKind::Command {
                        request: Request::Window(WindowCommand::GuiLayoutReset {}),
                        active: false,
                    },
                });
                entries
            }
            SubPicker::Themes => {
                let current = self
                    .pages
                    .palette
                    .prefs_state
                    .as_ref()
                    .and_then(|v| v["preferences"]["appearance"]["theme"].as_str())
                    .unwrap_or("classic");
                self.pages
                    .palette
                    .themes_cache
                    .iter()
                    .map(|(name, title)| PaletteEntry {
                        key: picker.key(name),
                        label: title.clone(),
                        category: "Theme",
                        filter: PaletteFilter::Navigate,
                        available: true,
                        kind: EntryKind::Command {
                            request: Request::Project(ProjectCommand::PreferencesSet(
                                PreferencesPatch {
                                    appearance: Some(AppearancePatch {
                                        theme: Some(name.clone()),
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                },
                            )),
                            active: current == name,
                        },
                    })
                    .collect()
            }
            SubPicker::Timelines => {
                let Some(p) = self.project() else {
                    return Vec::new();
                };
                let cur_id = p.timeline().map(|c| c.id);
                p.timelines
                    .iter()
                    .map(|t| PaletteEntry {
                        key: self.own_key(picker, t.id),
                        label: t.name.clone(),
                        category: "Timeline",
                        filter: PaletteFilter::Navigate,
                        available: true,
                        kind: EntryKind::Command {
                            request: Request::Timeline(TimelineCommand::TimelineOpen {
                                timeline: TimelineRef::Id(t.id),
                            }),
                            active: Some(t.id) == cur_id,
                        },
                    })
                    .collect()
            }
            SubPicker::Markers => {
                let Some(p) = self.project() else {
                    return Vec::new();
                };
                p.markers(sheet_id)
                    .iter()
                    .map(|m| {
                        let tc = p.timecode(m.at);
                        let name = if m.name.is_empty() {
                            tc
                        } else {
                            format!("{} ({tc})", m.name)
                        };
                        PaletteEntry {
                            key: self.own_key(picker, m.id),
                            label: name,
                            category: "Marker",
                            filter: PaletteFilter::Navigate,
                            available: true,
                            kind: EntryKind::Command {
                                request: Request::Window(WindowCommand::PlayerSeek {
                                    at: TimeSpec::Frames(m.at),
                                    viewer: Some(ViewerMode::Timeline),
                                    fast: false,
                                }),
                                active: false,
                            },
                        }
                    })
                    .collect()
            }
        }
    }

    pub(crate) fn palette_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if let Some(answer) = self.pages.palette.prefs_ask.as_ref().and_then(Ask::take) {
            self.pages.palette.prefs_ask = None;
            if let Ok(r) = answer {
                self.pages.palette.prefs_state = Some(r.result.to_public_json(&r.track_names));
            }
        }
        if let Some(answer) = self.pages.palette.rebind_ask.as_ref().and_then(Ask::take) {
            self.pages.palette.rebind_ask = None;
            if let Err(e) = answer {
                self.pages.palette.capture_error = Some(e.to_string());
            }
        }
        if !self.pages.palette.open {
            return;
        }
        let entries = match self.pages.palette.picker {
            Some(p) => self.build_picker_entries(sheet_id, p),
            None => {
                let mut entries = self.build_root_entries(sheet_id);
                entries.extend(self.recent_picks(sheet_id));
                entries
            }
        };
        let (active_filter, q) = split_query(&self.pages.palette.query, self.pages.palette.filter);
        let mut results: Vec<ScoredEntry> = entries
            .into_iter()
            .filter(|e| {
                self.pages.palette.picker.is_some()
                    || match active_filter {
                        PaletteFilter::All => true,
                        PaletteFilter::Recent => self.pages.palette.recent_rank(&e.key).is_some(),
                        f => e.filter == f,
                    }
            })
            .filter_map(|e| {
                let (mut score, positions) = fuzzy_score(q, &e.label)?;
                if let Some(rank) = self.pages.palette.recent_rank(&e.key) {
                    score += (20 - rank as i32).max(1) * 2;
                }
                if !e.available {
                    score -= 40;
                }
                Some(ScoredEntry {
                    entry: e,
                    score,
                    positions,
                })
            })
            .collect();
        if q.is_empty() && active_filter == PaletteFilter::Recent {
            results.sort_by_key(|r| self.pages.palette.recent_rank(&r.entry.key).unwrap_or(999));
        } else {
            results.sort_by(|a, b| {
                b.score
                    .cmp(&a.score)
                    .then_with(|| a.entry.label.cmp(&b.entry.label))
            });
        }
        if self.pages.palette.selected >= results.len() {
            self.pages.palette.selected = results.len().saturating_sub(1);
        }
        let (up, down, enter, tab, back_pop) = ctx.input_mut(|i| {
            if self.pages.palette.capturing.is_some() {
                return (false, false, false, false, false);
            }
            let up = i.consume_key(Modifiers::NONE, Key::ArrowUp);
            let down = i.consume_key(Modifiers::NONE, Key::ArrowDown);
            let enter = i.consume_key(Modifiers::NONE, Key::Enter);
            let tab = i.consume_key(Modifiers::NONE, Key::Tab);
            let back_pop = self.pages.palette.picker.is_some()
                && self.pages.palette.query.is_empty()
                && i.consume_key(Modifiers::NONE, Key::Backspace);
            (up, down, enter, tab, back_pop)
        });
        if up && !results.is_empty() {
            self.pages.palette.selected = self.pages.palette.selected.saturating_sub(1);
            self.pages.palette.scroll_to_selected = true;
        }
        if down && !results.is_empty() {
            self.pages.palette.selected = (self.pages.palette.selected + 1).min(results.len() - 1);
            self.pages.palette.scroll_to_selected = true;
        }
        if back_pop {
            self.pages.palette.picker = None;
            self.pages.palette.selected = 0;
        }
        let mut run_index: Option<usize> = enter.then_some(self.pages.palette.selected);
        let mut rebind_action: Option<Action> = tab
            .then(|| {
                results
                    .get(self.pages.palette.selected)
                    .and_then(|r| match r.entry.kind {
                        EntryKind::Action { action, .. } => Some(action),
                        _ => None,
                    })
            })
            .flatten();
        let mut copy_cli: Option<Request> = None;
        let project = self.snap.project.as_ref().map(|p| p.path.clone());
        let colors = theme::colors();
        let font = egui::TextStyle::Body.resolve(ctx.global_style().as_ref());
        let response =
            egui::Modal::new(egui::Id::unique("command-palette-modal")).show(ctx, |ui| {
                ui.set_width(580.0);
                ui.horizontal(|ui| {
                    if let Some(p) = self.pages.palette.picker {
                        if ui.small_button("←").clicked() {
                            self.pages.palette.picker = None;
                            self.pages.palette.query.clear();
                            self.pages.palette.selected = 0;
                        }
                        ui.label(RichText::new(p.title()).strong());
                    } else {
                        for f in PaletteFilter::ALL {
                            let on = self.pages.palette.filter == f;
                            if ui.selectable_label(on, f.label()).clicked() {
                                self.pages.palette.filter = f;
                                self.pages.palette.selected = 0;
                            }
                        }
                    }
                });
                ui.add_space(4.0);
                let input = ui.add(
                    egui::TextEdit::singleline(&mut self.pages.palette.query)
                        .hint_text("Type a command, > action, @ setting, or / navigate")
                        .desired_width(f32::INFINITY),
                );
                if self.pages.palette.capturing.is_none()
                    && (self.pages.palette.focus || !input.has_focus())
                {
                    input.request_focus();
                    self.pages.palette.focus = false;
                }
                if input.changed() {
                    self.pages.palette.selected = 0;
                }
                if let Some(action) = self.pages.palette.capturing {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "Press new key for {} (Esc cancels)",
                            action.title()
                        ))
                        .color(colors.accent),
                    );
                }
                if let Some(err) = &self.pages.palette.capture_error {
                    ui.label(RichText::new(err).color(colors.error));
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if results.is_empty() {
                            ui.label(dim("No Matching Commands"));
                        }
                        for (idx, item) in results.iter().enumerate() {
                            let selected = idx == self.pages.palette.selected;
                            let frame = if selected {
                                egui::Frame::NONE
                                    .fill(colors.accent.gamma_multiply(0.18))
                                    .inner_margin(egui::Margin::symmetric(6, 4))
                            } else {
                                egui::Frame::NONE.inner_margin(egui::Margin::symmetric(6, 4))
                            };
                            let inner = frame.show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let base = if item.entry.available {
                                        colors.text
                                    } else {
                                        colors.text_dim
                                    };
                                    let job = highlighted_label(
                                        &item.entry.label,
                                        &item.positions,
                                        base,
                                        colors.accent,
                                        font.clone(),
                                    );
                                    let lbl =
                                        ui.add(egui::Label::new(job).sense(egui::Sense::click()));
                                    if lbl.clicked() {
                                        run_index = Some(idx);
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(dim(item.entry.category));
                                            match &item.entry.kind {
                                                EntryKind::Action {
                                                    action,
                                                    shortcut,
                                                    cli,
                                                    ..
                                                } => {
                                                    if let Some(req) = cli
                                                        && ui.small_button("CLI").clicked()
                                                    {
                                                        copy_cli = Some(req.clone());
                                                    }
                                                    let bind_lbl = if shortcut.is_empty() {
                                                        "Bind".into()
                                                    } else {
                                                        shortcut.clone()
                                                    };
                                                    if ui.small_button(bind_lbl).clicked() {
                                                        rebind_action = Some(*action);
                                                    }
                                                }
                                                EntryKind::Toggle { value, request } => {
                                                    if ui.small_button("CLI").clicked() {
                                                        copy_cli = Some(request.clone());
                                                    }
                                                    let pill = if *value { "On" } else { "Off" };
                                                    if ui.selectable_label(*value, pill).clicked() {
                                                        run_index = Some(idx);
                                                    }
                                                }
                                                EntryKind::Cycle { current, options } => {
                                                    if !options.is_empty() {
                                                        let next = options
                                                            .iter()
                                                            .position(|(lbl, _)| lbl == current)
                                                            .map_or(0, |i| (i + 1) % options.len());
                                                        if ui.small_button("CLI").clicked() {
                                                            copy_cli =
                                                                Some(options[next].1.clone());
                                                        }
                                                    }
                                                    if ui.button(current).clicked() {
                                                        run_index = Some(idx);
                                                    }
                                                }
                                                EntryKind::Picker { .. } => {
                                                    ui.label(dim("→"));
                                                }
                                                EntryKind::Command { request, active } => {
                                                    if ui.small_button("CLI").clicked() {
                                                        copy_cli = Some(request.clone());
                                                    }
                                                    if *active {
                                                        ui.label(
                                                            RichText::new("●").color(colors.accent),
                                                        );
                                                    }
                                                }
                                            }
                                        },
                                    );
                                });
                            });
                            if selected && self.pages.palette.scroll_to_selected {
                                inner.response.scroll_to_me(Some(egui::Align::Center));
                                self.pages.palette.scroll_to_selected = false;
                            }
                        }
                    });
                ui.separator();
                ui.label(dim("Enter run · Tab rebind · Esc close"));
            });
        if let Some(request) = copy_cli {
            let method = request.method();
            let cmd = format_cli_command(project.as_deref(), &request);
            ctx.copy_text(cmd);
            self.say(format!("Copied CLI for {method}"));
        }
        if let Some(action) = rebind_action {
            self.pages.palette.capturing = Some(action);
            self.pages.palette.capture_error = None;
            return;
        }
        if self.pages.palette.capturing.is_none() && escape_cancels(ctx, &response) {
            if self.pages.palette.picker.is_some() {
                self.pages.palette.picker = None;
                self.pages.palette.query.clear();
                self.pages.palette.selected = 0;
            } else {
                self.pages.close_palette();
            }
            return;
        }
        if let Some(idx) = run_index
            && let Some(item) = results.get(idx)
        {
            self.run_palette_entry(sheet_id, ctx, &item.entry);
        }
    }

    fn run_palette_entry(&mut self, sheet_id: &SheetId, ctx: &egui::Context, entry: &PaletteEntry) {
        if !entry.available {
            return;
        }
        self.pages.palette.record_recent(entry.key.clone());
        match &entry.kind {
            EntryKind::Action { action, .. } => {
                self.pages.close_palette();
                self.execute_action(sheet_id, ctx, *action);
            }
            EntryKind::Toggle { request, .. } => {
                if matches!(request, Request::Project(ProjectCommand::PreferencesSet(_))) {
                    self.pages.palette.prefs_ask =
                        Some(Ask::send_request(&self.live, ctx, request.clone()));
                } else {
                    self.send_request(request.clone());
                }
            }
            EntryKind::Cycle { current, options } => {
                if !options.is_empty() {
                    let pos = options
                        .iter()
                        .position(|(lbl, _)| lbl == current)
                        .map_or(0, |i| (i + 1) % options.len());
                    let (_, next_request) = &options[pos];
                    if matches!(
                        next_request,
                        Request::Project(ProjectCommand::PreferencesSet(_))
                    ) {
                        self.pages.palette.prefs_ask =
                            Some(Ask::send_request(&self.live, ctx, next_request.clone()));
                    } else {
                        self.send_request(next_request.clone());
                    }
                }
            }
            EntryKind::Picker { picker } => {
                if *picker == SubPicker::Layouts {
                    self.pages.saved_layouts = bridge::ask().saved_layouts();
                } else if *picker == SubPicker::Themes {
                    self.pages.palette.themes_cache = crate::bridge::ask()
                        .themes()
                        .into_iter()
                        .filter(|t| t.error.is_none())
                        .map(|t| (t.name, t.title))
                        .collect();
                }
                self.pages.palette.picker = Some(*picker);
                self.pages.palette.query.clear();
                self.pages.palette.selected = 0;
                self.pages.palette.focus = true;
            }
            EntryKind::Command { request, .. } => {
                if let Request::Project(ProjectCommand::PreferencesSet(patch)) = request {
                    if let (Some(state), Some(theme)) = (
                        &mut self.pages.palette.prefs_state,
                        patch.appearance.as_ref().and_then(|a| a.theme.as_deref()),
                    ) {
                        state["appearance"]["theme"] = Value::String(theme.to_string());
                    }
                    self.pages.palette.prefs_ask =
                        Some(Ask::send_request(&self.live, ctx, request.clone()));
                } else {
                    self.send_request(request.clone());
                }
                self.pages.close_palette();
            }
        }
    }
}

impl crate::pages::PagesUi {
    pub(crate) fn close_palette(&mut self) {
        self.palette.open = false;
        self.palette.picker = None;
        self.end_capture(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_score_prefers_word_boundaries_and_records_indices() {
        let exact = fuzzy_score("spl", "Split at playhead").unwrap();
        let middle = fuzzy_score("spl", "Displace clip").unwrap();
        assert!(exact.0 > middle.0);
        assert_eq!(exact.1, vec![0, 1, 2]);
        assert!(fuzzy_score("zzz", "Split at playhead").is_none());
    }

    #[test]
    fn split_query_handles_category_prefixes() {
        assert_eq!(
            split_query("> split", PaletteFilter::All),
            (PaletteFilter::Actions, "split")
        );
        assert_eq!(
            split_query(" @ snap", PaletteFilter::All),
            (PaletteFilter::Settings, "snap")
        );
        assert_eq!(
            split_query("/ color", PaletteFilter::All),
            (PaletteFilter::Navigate, "color")
        );
    }

    #[test]
    fn cli_command_omits_project_flag_for_projectless_requests() {
        let project = Path::new("show.vidcut");
        assert_eq!(
            format_cli_command(
                Some(project),
                &Request::Project(ProjectCommand::PreferencesSet(Default::default())),
            ),
            "vidcut rpc preferences.set '{}'"
        );
        assert_eq!(
            format_cli_command(
                Some(project),
                &Request::Window(WindowCommand::PlayerToggle { viewer: None }),
            ),
            "vidcut -p show.vidcut rpc player.toggle '{}'"
        );
    }

    #[test]
    fn recent_history_stays_bounded_and_moves_latest_to_front() {
        let mut p = PaletteState::default();
        for i in 0..25 {
            p.record_recent(format!("k{i}"));
        }
        assert_eq!(p.recent.len(), MRU_CAP);
        assert_eq!(p.recent.front().map(String::as_str), Some("k24"));
        p.record_recent("k10".into());
        assert_eq!(p.recent.front().map(String::as_str), Some("k10"));
        assert_eq!(p.recent.len(), MRU_CAP);
    }

    #[test]
    fn highlighted_label_tracks_utf8_char_indices() {
        let font = egui::FontId::default();
        let label = "Ümlaut Split";
        let (_, pos) = fuzzy_score("spl", label).unwrap();
        let job = highlighted_label(
            label,
            &pos,
            egui::Color32::WHITE,
            egui::Color32::YELLOW,
            font,
        );
        assert_eq!(job.text, label);
        assert!(job.sections.len() >= 2);
    }

    #[test]
    fn action_cli_payloads_parse_as_valid_requests() {
        for s in SHORTCUTS {
            if let Keys::Own(action, _) = s.keys
                && let Some(request) = action_cli(action)
            {
                assert!(
                    request.check().is_ok(),
                    "invalid CLI mapping for {}",
                    action.name()
                );
            }
        }
    }

    #[test]
    fn pref_bool_uses_default_when_unset() {
        assert!(pref_bool(None, "gpu", "acceleration", true));
        assert!(!pref_bool(None, "gpu", "acceleration", false));
    }
}
