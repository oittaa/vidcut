use std::collections::VecDeque;
use std::path::Path;

use eframe::egui::{self, text::LayoutJob};
use serde_json::Value;
use vidcut_commands::{
    EditCommand, GuiPanel, GuiShow, OneOrMany, PlayerStep, ProjectCommand, Request,
    TimecodeDisplay, TimelineCommand, ViewerBackground, WindowCommand,
};
use vidcut_project::time::{Keyword, TimeSpec};
use vidcut_settings::preferences::ShuttleAudio;
use vidcut_settings::shortcuts::Action;

use crate::controls::ask::Ask;
use crate::controls::command::vidcut_command;

pub(crate) const MRU_CAP: usize = 20;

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
    pub(crate) const ALL: [Self; 5] = [
        Self::All,
        Self::Actions,
        Self::Settings,
        Self::Navigate,
        Self::Recent,
    ];

    pub(crate) fn label(self) -> &'static str {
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
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Pages => "Switch Page",
            Self::Layouts => "Load Layout Preset",
            Self::Themes => "Switch Theme",
            Self::Timelines => "Jump to Timeline",
            Self::Markers => "Jump to Marker",
        }
    }

    pub(crate) const ALL: [Self; 5] = [
        Self::Pages,
        Self::Layouts,
        Self::Themes,
        Self::Timelines,
        Self::Markers,
    ];

    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::Pages => "page:",
            Self::Layouts => "layout:",
            Self::Themes => "theme:",
            Self::Timelines => "timeline:",
            Self::Markers => "marker:",
        }
    }

    pub(crate) fn key(self, pick: &str) -> String {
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
    pub(crate) fn record_recent(&mut self, key: String) {
        self.recent.retain(|k| k != &key);
        self.recent.push_front(key);
        while self.recent.len() > MRU_CAP {
            self.recent.pop_back();
        }
    }

    pub(crate) fn recent_rank(&self, key: &str) -> Option<usize> {
        self.recent.iter().position(|k| k == key)
    }
}

#[derive(Clone)]
pub(crate) enum EntryKind {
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

pub(crate) struct PaletteEntry {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) category: &'static str,
    pub(crate) filter: PaletteFilter,
    pub(crate) available: bool,
    pub(crate) kind: EntryKind,
}

pub(crate) struct ScoredEntry {
    pub(crate) entry: PaletteEntry,
    pub(crate) score: i32,
    pub(crate) positions: Vec<usize>,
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

pub(crate) fn split_query(raw: &str, current: PaletteFilter) -> (PaletteFilter, &str) {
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

pub(crate) fn highlighted_label(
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

pub(crate) fn action_cli(action: Action) -> Option<Request> {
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

pub(crate) fn shuttle_audio_label(mode: ShuttleAudio) -> &'static str {
    match mode {
        ShuttleAudio::Speech => "Speech",
        ShuttleAudio::Spectral => "Spectral",
        ShuttleAudio::Varispeed => "Varispeed",
    }
}

pub(crate) fn viewer_bg_label(bg: ViewerBackground) -> &'static str {
    match bg {
        ViewerBackground::Black => "Black",
        ViewerBackground::Checkerboard => "Checkerboard",
        ViewerBackground::Grey => "Grey",
        ViewerBackground::AlertRed => "Alert Red",
    }
}

pub(crate) fn tc_display_label(tc: TimecodeDisplay) -> &'static str {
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

pub(crate) fn pref_bool(state: Option<&Value>, group: &str, key: &str, default: bool) -> bool {
    state
        .and_then(|v| v["preferences"][group][key].as_bool())
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_settings::shortcuts::{Keys, SHORTCUTS};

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
