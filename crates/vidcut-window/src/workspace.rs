use std::path::{Path, PathBuf};
use std::sync::Arc;
use vidcut_project::when::{LocalTime, local_time};

use eframe::egui::{self, Key, RichText};
use serde_json::{Value, json};
use vidcut_commands::{EditCommand, EditTool, Page, Request, ViewerMode};
use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    FindModel, MarkPart, Marker, PictureTool, Project, RenderCache, Subject, WindowFind,
};
use vidcut_project::preferences::Scope;
use vidcut_project::shortcuts::{Action, Panel};
use vidcut_project::time::{Rational, format_timecode};

pub use super::timeline::tools::{DynamicMode, DynamicTarget, heard};
pub use super::timeline::{EditSel, Side, TrackRef};
pub use super::viewer::{TwoUp, TwoUpCell, TwoUpMode};

use super::clipboard::Clipping;
use super::effect_browser::EffectsTab;
use super::placing::Overlay;
use super::shortcuts::Fired;
use super::shuttle::Jkl;
use super::theme::{self, Deco};
use super::timeline::TimelineView;
use super::title_browser::LeftTab;
use crate::bridge;
use crate::bridge::{PlayerId, Snapshot};
use vidcut_project::lookup;
use vidcut_project::lookup::beside::{Toward, clip_beside};
use vidcut_project::lookup::implied::Implied;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct TimecodeEntry {
    pub sign: Option<i64>,
    pub text: String,
    pub focus: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PasteWatch {
    Off,
    Wait,
    Miss,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Drag {
    Scrub(PlayerId),
    SourceMark {
        media: String,
        is_in: bool,
        frame: i64,
        part: Option<MarkPart>,
    },
    TapeMark {
        is_in: bool,
        frame: i64,
    },
    PreviewMark {
        media: String,
        implied: Implied,
        frame: i64,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Picture {
    pub texture: Option<egui::TextureId>,
    pub has_frame: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScopePictures {
    pub textures: Vec<(Scope, egui::TextureId)>,
    pub colors: vidcut_project::model::TimelineSpace,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeShots {
    pub texture: Option<egui::TextureId>,
    pub cells: Vec<(u32, egui::Rect, egui::Vec2)>,
}

#[derive(Clone)]
pub(super) enum PoolHover {
    Media(String, i64),
    Timeline(String, i64),
}

pub struct Workspace {
    pub(super) live: bridge::Bridge,
    pub(super) snap: Arc<Snapshot>,
    pub picture: Picture,
    pub want: [i32; 2],
    pub other_picture: Option<egui::TextureId>,
    pub other_want: Option<[i32; 2]>,
    pub scope_pictures: ScopePictures,
    pub scope_want: Vec<(Scope, [i32; 2])>,
    pub node_shots: NodeShots,
    pub shots_want: Option<vidcut_project::scopes::ShotsWanted>,
    pub curve_hist: Option<vidcut_project::scopes::CurveHistogramBins>,
    pub curve_hist_want: Option<vidcut_project::scopes::CurveHistWanted>,
    pub stats: Option<bridge::PlayerStats>,
    pub display: Option<String>,
    pub levels: Option<vidcut_project::playback::Levels>,
    pub main_window: Option<eframe::wgpu::rwh::RawWindowHandle>,
    pub(super) search: String,
    pub(super) bins: super::pool::BinsUi,
    pub(super) second_window: super::window::Tool,
    pub(super) second_drawn: bool,
    pub(super) primary_display: Option<String>,
    pub(super) timecode: Option<TimecodeEntry>,
    pub(super) timecode_at: [Option<egui::Rect>; 2],
    pub(super) paste_timecode: PasteWatch,
    pub(super) duration_text: Option<String>,
    pub(super) new_subclip: Option<super::subclip::NewSubclip>,
    pub(super) new_compound: Option<super::compound::NewCompound>,
    pub(super) new_multicam: Option<super::compound::NewMulticam>,
    pub(super) multicam_ask: Option<super::export::Ask>,
    pub(super) multicam_sync_failed: bool,
    pub(super) smart_switch: Option<super::multicam::SmartSwitchDialog>,
    pub(super) compound_tc: Option<super::compound::CompoundStartTc>,
    pub(super) compound_click: Option<super::compound::CompoundClick>,
    pub(super) compound_rename: Option<super::compound::CompoundRename>,
    pub(super) edit_subclip: Option<super::subclip::EditSubclip>,
    pub(super) hover: Option<PoolHover>,
    pub(super) pool_hovered_media: Option<String>,
    pub(super) pool_clicked: Option<String>,
    pub(super) left: LeftTab,
    pub(super) titles: super::title_browser::Browser,
    pub(super) inspector: super::inspector::Inspector,
    pub(super) title_thumbs: super::title_browser::Thumbs,
    pub(super) effects_tab: EffectsTab,
    pub(super) transitions_favorites: bool,
    pub(super) effects_search: super::effects_search::EffectsSearch,
    pub(super) looks: super::looks::Looks,
    pub(super) scrub: Option<(PlayerId, i64)>,
    pub(super) recent: Vec<PathBuf>,
    pub(super) flash: Option<(String, std::time::Instant)>,
    notice_shown: Option<(u64, f64)>,
    notices_done: u64,
    title: String,
    theme: Option<Arc<vidcut_project::themes::Theme>>,
    pub(super) pool_buttons: f32,
    pub(super) pool_least: f32,
    pub(super) pool_focus: bool,
    pub(super) removing: Option<Vec<String>>,
    pub(super) video_only: bool,
    pub(super) audio_only: bool,
    pub(super) source_controls: vidcut_commands::SourceControls,
    pub(super) target: Option<String>,
    pub(super) drag: Option<Drag>,
    pub(super) timeline: TimelineView,
    pub(super) offline_ref: super::offline_ref::OfflineRefUi,
    pub(super) viewer_background: vidcut_commands::ViewerBackground,
    pub(super) checker_tex: Option<egui::TextureHandle>,
    pub(super) kept: super::kept::Kept,
    pub(super) trim_anchor: Option<super::trim_strips::TrimAnchor>,
    pub(super) cells: Option<super::video::Cells>,
    pub(super) drawer: Option<super::video::Drawer>,
    pub(super) two_up: Option<TwoUp>,
    pub(super) export: super::export::ExportUi,
    pub(super) show_mixer: bool,
    pub(super) audio_page: super::audio_page::AudioPage,
    pub(super) automation: super::timeline::automation::AutomationView,
    pub(super) edit_page: super::edit_page::EditPage,
    pub(super) index_view: super::edit_index::IndexView,
    pub(super) overlay_area: Option<egui::Rect>,
    pub(super) source_viewer_area: Option<egui::Rect>,
    pub(super) page_clips: super::edit_page::PageClips,
    pub(super) key_tray: bool,
    pub(super) asked: bool,
    pub(super) effects_page: super::effects_page::EffectsPage,
    pub(super) mixer: super::mixer::Mixer,
    pub(super) recording: super::recording::Recorder,
    pub(super) preferences: super::preferences::PreferencesUi,
    pub(super) help: super::help::HelpUi,
    pub(super) history: super::history::HistoryUi,
    pub(super) project_ui: super::project::ProjectUi,
    pub(super) luts: super::luts::Luts,
    pub(super) plugins_ui: super::plugin_window::PluginsUi,
    pub(super) timelines_ui: super::timelines::TimelinesUi,
    pub(super) import: super::import::ImportUi,
    pub(super) relink: super::relink::RelinkUi,
    pub(super) dialogs: Arc<dyn super::export::Dialogs>,
    pub(super) folders: super::folders::Folders,
    pub(super) tiles: Option<Box<dyn bridge::Strips>>,
    pub(super) shuttle: super::shuttle::Shuttle,
    pub(super) speech: super::speech::SpeechUi,
    pub(super) isolation: super::isolation::IsolationUi,
    pub(super) models_asking: Option<(
        &'static str,
        serde_json::Value,
        Vec<vidcut_project::catalog::Need>,
    )>,
    pub(super) ducking: super::ducking::DuckingUi,
    pub(super) track_dynamics: super::track_dynamics::TrackDynamicsUi,
    pub(super) path_settings: super::path_settings::PathSettingsUi,
    pub(super) track_leveler: super::track_leveler::TrackLevelerUi,
    pub(super) track_equalizer: super::track_equalizer::TrackEqualizerUi,
    pub(super) copied_equalizer: Option<super::equalizer::CopiedEqualizer>,
    pub(super) track_pan: super::track_pan::TrackPanUi,
    pub(super) transcription: super::transcription::TranscriptionUi,
    pub(super) voices: super::voices::VoicesUi,
    pub(super) clip_info: super::clip_info::ClipInfo,
    pub(super) cache_manager: super::cache_manager::CacheManager,
    pub(super) metadata_strip: bool,
    pub(super) key_editor: super::keyframe_editor::Editor,
    pub(super) sync_bin: super::sync_bin::SyncBin,
    pub(super) sync_clips: super::sync_clips::SyncClips,
    pub(super) gallery: super::gallery::Gallery,
    pub(super) color_groups: super::color_groups::ColorGroups,
    pub(super) versions: super::versions::Versions,
    pub(super) layout_locked: bool,
    pub(super) active_layout: String,
    pub(super) active_preset: Option<vidcut_commands::LayoutPreset>,
    pub(super) panel_ratios: std::collections::BTreeMap<String, f32>,
    pub(super) pending_panel_sizes: std::collections::HashMap<String, f32>,
    pub(super) pending_panel_reset: std::collections::HashSet<String>,
    pub(super) layout_save: Option<super::layouts::LayoutSaveDialog>,
    pub(super) layout_prefs_rev: u64,
    pub(super) saved_layouts: Vec<String>,
    pub(super) layout_pool_sync: bool,
    pub(super) palette: super::palette::PaletteState,
    pub(super) registers_dialog: Option<super::registers::RegistersDialog>,
}

const ALONE: [&str; 11] = [
    "edit.compound",
    "edit.move",
    "edit.nudge",
    "edit.trim",
    "edit.rate_stretch",
    "edit.roll",
    "edit.roll_to_playhead",
    "edit.slip",
    "edit.slide",
    "edit.delete",
    "edit.split",
];

const LEVELS: [(&str, Action, f64); 4] = [
    ("Increase Audio Level 1dB", Action::LouderBy1, 1.0),
    ("Decrease Audio Level 1dB", Action::QuieterBy1, -1.0),
    ("Increase Audio Level 3dB", Action::LouderBy3, 3.0),
    ("Decrease Audio Level 3dB", Action::QuieterBy3, -3.0),
];

pub(super) fn alone(method: &str, params: &mut Value) {
    if ALONE.contains(&method) {
        params["alone"] = Value::Bool(true);
    } else if method == "apply"
        && let Some(list) = params["commands"].as_array_mut()
    {
        for c in list {
            let m = c["method"].as_str().unwrap_or_default().to_string();
            alone(&m, &mut c["params"]);
        }
    }
}

fn layered(method: &str, params: &mut Value) {
    if method == "edit.trim" {
        params["layered"] = Value::Bool(true);
    } else if method == "apply"
        && let Some(list) = params["commands"].as_array_mut()
    {
        for c in list {
            let m = c["method"].as_str().unwrap_or_default().to_string();
            layered(&m, &mut c["params"]);
        }
    }
}

fn edited_text(edited: &LocalTime, today: &LocalTime) -> String {
    if (edited.year, edited.month, edited.day) == (today.year, today.month, today.day) {
        format!("edited {:02}:{:02}", edited.hour, edited.minute)
    } else {
        format!("edited {}", edited.minutes())
    }
}

pub(super) fn wake(ctx: &egui::Context) -> bridge::Wake {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint())
}

fn decoding(hwdec: &str) -> Option<String> {
    Some(match hwdec {
        "" => return None,
        "no" => "decoding on the CPU".into(),
        other => format!(
            "decoding on the GPU ({})",
            bridge::ask().decoder_label(other).unwrap_or(other)
        ),
    })
}

impl Workspace {
    pub fn new(live: bridge::Bridge) -> Self {
        let options = super::timeline::Options::load();
        let offline_compare = options.offline_compare;
        let prefs = crate::bridge::ask().preferences().unwrap_or_default();
        let tiles = Some(bridge::ask().strips(&prefs.thumbnails));
        let layout_locked = prefs.appearance.layout_locked;
        let active_layout = prefs.appearance.active_layout.clone();
        let active_preset = (!active_layout.is_empty())
            .then(|| bridge::ask().layout(&active_layout).ok())
            .flatten();
        let snap = live.snapshot();
        let layout_prefs_rev = snap.layout_prefs_rev;
        let mut ws = Self {
            snap,
            live,
            picture: Picture::default(),
            other_picture: None,
            other_want: None,
            stats: None,
            want: [640, 360],
            scope_pictures: ScopePictures::default(),
            scope_want: Vec::new(),
            node_shots: NodeShots::default(),
            shots_want: None,
            curve_hist: None,
            curve_hist_want: None,
            display: None,
            levels: None,
            main_window: None,
            search: String::new(),
            bins: Default::default(),
            second_window: Default::default(),
            second_drawn: false,
            primary_display: None,
            timecode: None,
            timecode_at: [None; 2],
            paste_timecode: PasteWatch::Off,
            duration_text: None,
            new_subclip: None,
            new_compound: None,
            new_multicam: None,
            multicam_ask: None,
            multicam_sync_failed: false,
            smart_switch: None,
            compound_tc: None,
            compound_click: None,
            compound_rename: None,
            edit_subclip: None,
            hover: None,
            pool_hovered_media: None,
            pool_clicked: None,
            left: Default::default(),
            titles: Default::default(),
            inspector: Default::default(),
            title_thumbs: Default::default(),
            effects_tab: Default::default(),
            transitions_favorites: false,
            effects_search: Default::default(),
            looks: Default::default(),
            scrub: None,
            recent: recent_projects(),
            flash: None,
            notice_shown: None,
            notices_done: 0,
            title: String::new(),
            theme: None,
            pool_buttons: 84.0,
            pool_least: 0.0,
            pool_focus: false,
            removing: None,
            video_only: false,
            audio_only: false,
            source_controls: vidcut_commands::SourceControls::default(),
            target: None,
            drag: None,
            timeline: TimelineView {
                options,
                ..TimelineView::default()
            },
            offline_ref: super::offline_ref::OfflineRefUi {
                compare: offline_compare,
                ..Default::default()
            },
            viewer_background: load_viewer_background(),
            checker_tex: None,
            kept: Default::default(),
            trim_anchor: None,
            cells: None,
            drawer: None,
            two_up: None,
            export: Default::default(),
            show_mixer: false,
            audio_page: Default::default(),
            automation: Default::default(),
            edit_page: Default::default(),
            index_view: Default::default(),
            overlay_area: None,
            source_viewer_area: None,
            page_clips: Default::default(),
            key_tray: false,
            asked: false,
            effects_page: Default::default(),
            mixer: super::mixer::Mixer::load(),
            recording: Default::default(),
            preferences: Default::default(),
            help: Default::default(),
            history: super::history::HistoryUi::default(),
            project_ui: Default::default(),
            luts: Default::default(),
            plugins_ui: Default::default(),
            timelines_ui: Default::default(),
            import: Default::default(),
            relink: Default::default(),
            dialogs: Arc::new(super::export::RfdDialogs),
            folders: super::folders::Folders::load(),
            tiles,
            shuttle: Default::default(),
            speech: Default::default(),
            isolation: Default::default(),
            models_asking: None,
            ducking: Default::default(),
            track_dynamics: Default::default(),
            path_settings: Default::default(),
            track_leveler: Default::default(),
            track_equalizer: Default::default(),
            copied_equalizer: None,
            track_pan: Default::default(),
            transcription: Default::default(),
            voices: Default::default(),
            clip_info: Default::default(),
            cache_manager: Default::default(),
            metadata_strip: super::pool::strip_kept(),
            key_editor: Default::default(),
            sync_bin: Default::default(),
            sync_clips: Default::default(),
            gallery: Default::default(),
            color_groups: Default::default(),
            versions: Default::default(),
            layout_locked,
            active_layout: active_layout.clone(),
            active_preset: active_preset
                .as_ref()
                .map(super::layouts::preset_with_known_panels),
            panel_ratios: std::collections::BTreeMap::new(),
            pending_panel_sizes: std::collections::HashMap::new(),
            pending_panel_reset: std::collections::HashSet::new(),
            layout_save: None,
            layout_prefs_rev,
            saved_layouts: bridge::ask().saved_layouts(),
            layout_pool_sync: active_preset.is_some(),
            palette: Default::default(),
            registers_dialog: None,
        };
        if let Some(preset) = active_preset.as_ref() {
            ws.apply_layout(preset, false);
        }
        ws
    }

    pub(super) fn project_folder(&self) -> Option<PathBuf> {
        self.snap
            .project
            .as_ref()
            .and_then(|p| p.path.parent().map(Path::to_path_buf))
            .filter(|d| !d.as_os_str().is_empty())
    }

    pub fn show_panel(&mut self, panel: vidcut_commands::GuiPanel, ctx: &egui::Context) {
        use vidcut_commands::GuiPanel;
        if self.project().is_none()
            && matches!(
                panel,
                GuiPanel::QuickExport
                    | GuiPanel::Mixer
                    | GuiPanel::SelectTool
                    | GuiPanel::EffectsSearch
            )
        {
            return;
        }
        if self.effects_page.page == Page::Audio
            && let Some(on) = self.audio_page.panel(panel)
        {
            *on = true;
            return;
        }
        if self.effects_page.page == Page::Edit && self.edit_page.show(panel) {
            return;
        }
        match panel {
            GuiPanel::QuickExport => self.open_quick_export(ctx),
            GuiPanel::Jobs => self.export.show_jobs = true,
            GuiPanel::Mixer => self.show_mixer = true,
            GuiPanel::BusFormat => self.open_bus_format(),
            GuiPanel::BusAssign => {
                let _ = self.open_bus_assign();
            }
            GuiPanel::VcaAssign => {
                let _ = self.open_vca_assign();
            }
            GuiPanel::KeyframeTray => self.key_tray = true,
            GuiPanel::Preferences => self.open_preferences(ctx),
            GuiPanel::KeyboardCustomization => self.preferences.keys_open = true,
            GuiPanel::Help => self.help.open = true,
            GuiPanel::CommandPalette => self.open_palette(ctx),
            GuiPanel::History => self.history.show(),
            GuiPanel::Transcription => self.transcription.open = true,
            GuiPanel::Voices => self.voices.open_list(&self.live, ctx),
            GuiPanel::Media => self.left = LeftTab::Pool,
            GuiPanel::SyncBin => {
                self.left = LeftTab::SyncBin;
                self.show_timeline();
            }
            GuiPanel::SyncClips => self.open_sync_clips(ctx),
            GuiPanel::Transitions => self.left = LeftTab::Transitions,
            GuiPanel::Titles => self.left = LeftTab::Titles,
            GuiPanel::Effects => {
                self.left = LeftTab::Effects;
                self.effects_tab = EffectsTab::Video;
            }
            GuiPanel::Generators => {
                self.left = LeftTab::Effects;
                self.effects_tab = EffectsTab::Generators;
            }
            GuiPanel::Inspector => self.left = LeftTab::Inspector,
            GuiPanel::Keyframes => self.left = LeftTab::Keyframes,
            GuiPanel::KeyframeWindow => {
                self.edit_page.keyframes = true;
                self.edit_page.key_window = true;
            }
            GuiPanel::Metadata => self.show_metadata_strip(true),
            GuiPanel::ClipInfo => self.open_clip_info(None),
            GuiPanel::ManageRenderCache => self.open_cache_manager(ctx),
            GuiPanel::MediaStorage => self.open_media_storage(self.export_folder(), None),
            GuiPanel::Transform => self.show_picture_tool(PictureTool::Transform),
            GuiPanel::Crop => self.show_picture_tool(PictureTool::Crop),
            GuiPanel::DynamicZoom => self.show_picture_tool(PictureTool::DynamicZoom),
            GuiPanel::SpeedTool => self.show_speed_tool(),
            GuiPanel::ColorTool => self.show_color_tool(),
            GuiPanel::SmartReframe => self.show_reframe_tool(),
            GuiPanel::EffectsOverlay => self.show_effects_overlay(),
            GuiPanel::Tools => self.timeline.picture_grab.row = true,
            GuiPanel::TitleText => {
                if let Err(e) = self.type_title_text() {
                    self.say(format!("Title Text: {e}"));
                }
            }
            GuiPanel::TextPlusText => {
                if let Err(e) = self.type_text_plus_text() {
                    self.say(format!("Text+: {e}"));
                }
            }
            GuiPanel::SelectTool => self.open_select_tool(),
            GuiPanel::EffectsSearch => self.open_effects_search(),
            GuiPanel::Equalizer
            | GuiPanel::Dynamics
            | GuiPanel::PathSettings
            | GuiPanel::BusSends
            | GuiPanel::Pan
            | GuiPanel::DialogueLeveler
            | GuiPanel::Insert
            | GuiPanel::Plugin
            | GuiPanel::Meters
            | GuiPanel::SourceViewer
            | GuiPanel::AudioTrack
            | GuiPanel::Offline
            | GuiPanel::AudioTransitions
            | GuiPanel::EffectsLibrary
            | GuiPanel::EditIndex
            | GuiPanel::TrackIndex
            | GuiPanel::MarkerIndex => {}
        }
    }

    pub fn gui_change(
        &mut self,
        changes: Vec<bridge::GuiChange>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        use vidcut_commands::GuiPanel;
        for change in changes {
            match change {
                bridge::GuiChange::SelectEdit {
                    near,
                    track,
                    side,
                    add,
                } => self.select_edit(near, &track, side.into(), add)?,
                bridge::GuiChange::EditSide(side) => self.set_edit_side(side.into())?,
                bridge::GuiChange::Deselect => self.timeline.set_edit(None),
                bridge::GuiChange::Target(t) => {
                    self.target = (t != vidcut_project::model::MAIN).then_some(t)
                }
                bridge::GuiChange::Timeline(o) => self.set_timeline_options(&o)?,
                bridge::GuiChange::Show(GuiPanel::QuickExport | GuiPanel::Mixer)
                    if self.project().is_none() =>
                {
                    return Err("Open a project first".into());
                }
                bridge::GuiChange::Show(GuiPanel::Meters)
                | bridge::GuiChange::Close(GuiPanel::Meters)
                    if self.effects_page.page != Page::Audio =>
                {
                    return Err("The meters are on the Audio page".into());
                }
                bridge::GuiChange::Show(
                    GuiPanel::SourceViewer | GuiPanel::AudioTrack | GuiPanel::Offline,
                )
                | bridge::GuiChange::Close(
                    GuiPanel::SourceViewer | GuiPanel::AudioTrack | GuiPanel::Offline,
                ) if self.effects_page.page != Page::Edit => {
                    return Err("The Source Viewer is on the Edit page".into());
                }
                bridge::GuiChange::Show(GuiPanel::AudioTrack) if !self.two_viewers() => {
                    return Err("The Audio Track mode needs the Source Viewer".into());
                }
                bridge::GuiChange::Show(GuiPanel::Offline) if !self.two_viewers() => {
                    return Err("The Offline mode needs the Source Viewer".into());
                }
                bridge::GuiChange::Show(GuiPanel::KeyframeWindow)
                | bridge::GuiChange::Close(GuiPanel::KeyframeWindow)
                    if self.effects_page.page != Page::Edit =>
                {
                    return Err("The Keyframe Editor window is on the Edit page".into());
                }
                bridge::GuiChange::Show(
                    GuiPanel::AudioTransitions
                    | GuiPanel::EffectsLibrary
                    | GuiPanel::EditIndex
                    | GuiPanel::TrackIndex
                    | GuiPanel::MarkerIndex,
                )
                | bridge::GuiChange::Close(
                    GuiPanel::AudioTransitions
                    | GuiPanel::EffectsLibrary
                    | GuiPanel::EditIndex
                    | GuiPanel::TrackIndex
                    | GuiPanel::MarkerIndex,
                ) if self.effects_page.page != Page::Edit => {
                    return Err("The Effects Library and the Index are on the Edit page".into());
                }
                bridge::GuiChange::AudioZoom(seconds) => self.set_audio_zoom(seconds)?,
                bridge::GuiChange::Workspace(s) => self.set_screens(s, ctx)?,
                bridge::GuiChange::Show(GuiPanel::TitleText) => self.type_title_text()?,
                bridge::GuiChange::Show(GuiPanel::TextPlusText) => self.type_text_plus_text()?,
                bridge::GuiChange::Show(GuiPanel::BusAssign) => self.open_bus_assign()?,
                bridge::GuiChange::Show(GuiPanel::VcaAssign) => self.open_vca_assign()?,
                bridge::GuiChange::Show(panel) => self.show_panel(panel, ctx),
                bridge::GuiChange::InspectTrack(track) => {
                    self.inspect_audio_track(track.as_deref(), ctx)?
                }
                bridge::GuiChange::Equalizer(track) => self.open_track_equalizer(&track)?,
                bridge::GuiChange::Dynamics(track) => self.open_track_dynamics(&track)?,
                bridge::GuiChange::PathSettings(track) => self.open_path_settings(&track)?,
                bridge::GuiChange::BusSends(track) => self.open_bus_sends(&track)?,
                bridge::GuiChange::Pan(track) => self.open_track_pan(&track)?,
                bridge::GuiChange::Leveler(track) => self.open_track_leveler(&track)?,
                bridge::GuiChange::Insert(track, n, native) => {
                    self.open_insert(&track, n, native)?
                }
                bridge::GuiChange::Plugin(clip, index, native) => {
                    self.open_clip_plugin(&clip, index, native)?
                }
                bridge::GuiChange::Close(panel) => self.close_panel(panel),
                bridge::GuiChange::ViewerOverlay(on) => self.viewer_overlay(on),
                bridge::GuiChange::Automation(tracks, pencil) => {
                    self.set_vca_and_track_automation(tracks, pencil)?
                }
                bridge::GuiChange::MixerVca(vca) => {
                    if let Some(on) = vca {
                        self.mixer.options.vca = on;
                        self.mixer.options.save();
                    }
                }
                bridge::GuiChange::ElasticView(clip) => self.show_elastic(clip)?,
                bridge::GuiChange::Page(
                    Page::Edit | Page::Effects | Page::Color | Page::Export | Page::Audio,
                ) if self.project().is_none() => {
                    return Err("Open a project first".into());
                }
                bridge::GuiChange::Page(page) => self.set_page(page),
                bridge::GuiChange::Grade(level) => self.set_grading(level),
                bridge::GuiChange::Layer(layer) => self.set_layer(layer)?,
                bridge::GuiChange::Palette(palette) => {
                    self.effects_page.palette = palette;
                    self.effects_page.window_name = None;
                    if palette == vidcut_commands::GradePalette::Curves {
                        self.effects_page.curve_expanded = false;
                    }
                }
                bridge::GuiChange::Primaries(view) => self.effects_page.primaries = view,
                bridge::GuiChange::Curve(edit) => self.effects_page.curve = edit,
                bridge::GuiChange::CurveMode(mode) => self.effects_page.curve_mode = mode,
                bridge::GuiChange::CurveSplines(on) => self.effects_page.curve_splines = on,
                bridge::GuiChange::CurveHistogram(h) => self.effects_page.curve_histogram = h,
                bridge::GuiChange::CurveExpanded(on) => {
                    let was = self.effects_page.curve_expanded;
                    self.effects_page.curve_expanded = on;
                    if on && self.effects_page.palette == vidcut_commands::GradePalette::Curves {
                        self.effects_page.palette = vidcut_commands::GradePalette::Qualifier;
                    } else if !on && was {
                        self.effects_page.palette = vidcut_commands::GradePalette::Curves;
                    }
                }
                bridge::GuiChange::SoftClip(edit) => self.effects_page.soft_clip = edit,
                bridge::GuiChange::Window(w) => self.effects_page.window = w,
                bridge::GuiChange::TrackerFinds(finds) => {
                    self.effects_page.tracker.finds = WindowFind::ALL.map(|f| finds.contains(&f));
                }
                bridge::GuiChange::TrackerFrame(on) => self.effects_page.tracker.frame_mode = on,
                bridge::GuiChange::TrackerHeight(v) => self.effects_page.tracker.tall = v as f32,
                bridge::GuiChange::TrackerZoom(v) => self.effects_page.tracker.wide = v as f32,
                bridge::GuiChange::MaskSettings(on) => self.effects_page.mask.hide_settings = !on,
                bridge::GuiChange::MaskOverlay(on) => self.effects_page.mask.overlay = on,
                bridge::GuiChange::ShowStrokes(on) => self.effects_page.mask.hide_strokes = !on,
                bridge::GuiChange::QueueJobs(jobs) => self.select_queue_jobs(jobs)?,
                bridge::GuiChange::JobDetails(on) => self.export.job_details = on,
                bridge::GuiChange::ShowAllProjects(on) => {
                    self.export.show_all_projects = on;
                    if on {
                        self.export.refresh_wanted = true;
                    }
                }
                bridge::GuiChange::ReviewBeforeUpload(on) => self.export.review_before_upload = on,
                bridge::GuiChange::ApproveReview(job) => self.approve_review(job.as_deref())?,
                bridge::GuiChange::RefreshQueue => self.export.refresh_wanted = true,
                bridge::GuiChange::RevealJob(job) => self.reveal_queue_job(&job)?,
                bridge::GuiChange::Clips(on) => self.export.hide_clips = !on,
                bridge::GuiChange::ClipLabel(label) => self.export.clip_label = label,
                bridge::GuiChange::EditJob(job) => self.set_edit_job(job)?,
                bridge::GuiChange::Nodes(nodes, active) => self.pick_nodes(nodes, active)?,
                bridge::GuiChange::Element(e) => self.effects_page.element = e,
                bridge::GuiChange::Path(k) => self.pick_path(k)?,
                bridge::GuiChange::PathTool(tool) => self.effects_page.path_tool = tool,
                bridge::GuiChange::EditTool(tool) => self.timeline.tool = tool,
                bridge::GuiChange::GradeNodes(nodes, current) => {
                    self.pick_grade_nodes(nodes, current)?
                }
                bridge::GuiChange::NodeView { zoom, list, wide } => {
                    self.set_node_view(zoom, list, wide)
                }
                bridge::GuiChange::Viewers { left, right, shown } => {
                    self.set_viewers([left, right], shown)?
                }
                bridge::GuiChange::Gallery {
                    album,
                    albums,
                    memories,
                    album_sort,
                    album_sort_order,
                    preview_memory,
                } => self.set_gallery(
                    album,
                    albums,
                    memories,
                    album_sort,
                    album_sort_order,
                    preview_memory,
                )?,
                bridge::GuiChange::Wipe {
                    on,
                    still,
                    style,
                    invert,
                    position,
                    angle,
                    box_rect,
                } => self.set_wipe(super::gallery::WipeSet {
                    on,
                    still,
                    style,
                    invert,
                    position,
                    angle,
                    box_rect,
                })?,
                bridge::GuiChange::SplitScreen { on, mode, outline } => {
                    self.set_split_screen(on, mode, outline);
                }
                bridge::GuiChange::ColorGroup(group) => self.set_color_group(group)?,
                bridge::GuiChange::PageTime(t) => self.page_time(t)?,
                bridge::GuiChange::Keyframes {
                    tab_filter,
                    tray_filter,
                    params,
                    ruler,
                    legacy_speed_mode,
                    reset,
                } => self.set_keyframes(
                    tab_filter,
                    tray_filter,
                    params,
                    ruler,
                    legacy_speed_mode,
                    reset,
                ),
                bridge::GuiChange::StackedTimelines(c) => self.apply_stacked_action(c, ctx)?,
                bridge::GuiChange::OfflineRef {
                    compare,
                    position,
                    invert,
                } => self.set_offline_ref(compare, position, invert),
                bridge::GuiChange::LayoutLock(locked) => {
                    let next = locked.unwrap_or(!self.layout_locked);
                    self.layout_locked = next;
                }
                bridge::GuiChange::LayoutLoad { name, preset } => {
                    self.active_layout = name;
                    self.apply_layout(&preset, true);
                    self.active_preset = Some(super::layouts::preset_with_known_panels(&preset));
                    self.layout_pool_sync = self.project().is_none();
                }
                bridge::GuiChange::LayoutSaved { name, preset } => {
                    self.active_layout = name;
                    self.active_preset = Some(super::layouts::preset_with_known_panels(&preset));
                    self.saved_layouts = bridge::ask().saved_layouts();
                }
                bridge::GuiChange::LayoutDeleted(name) => {
                    self.saved_layouts = bridge::ask().saved_layouts();
                    if self.active_layout.to_lowercase() == name.to_lowercase() {
                        self.active_layout.clear();
                        self.active_preset = None;
                    }
                }
                bridge::GuiChange::LayoutReset => {
                    self.reset_layout();
                }
                bridge::GuiChange::InspectorPin(clip) => {
                    self.inspector.pinned =
                        clip.filter(|id| self.project().is_some_and(|p| p.clip(id).is_some()));
                    self.inspector.seen = None;
                    if let Some(pinned) = self.inspector.pinned.clone() {
                        self.inspector.audio_track = None;
                        self.close_cue_form();
                        self.close_track_form();
                        if self
                            .timeline
                            .title_dialog
                            .as_ref()
                            .is_some_and(|d| d.clip() != pinned)
                        {
                            self.close_title_form();
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn valid_pinned_clip(&self) -> Option<String> {
        let id = self.inspector.pinned.as_ref()?;
        self.project()?.clip(id).map(|_| id.clone())
    }

    pub(crate) fn prune_pinned(&mut self) {
        if self.inspector.pinned.is_some() && self.valid_pinned_clip().is_none() {
            self.inspector.pinned = None;
            self.inspector.seen = None;
        }
    }

    pub(crate) fn sync_snapshot(&mut self) {
        profiling::function_scope!();
        self.snap = self.live.snapshot();
        if self.snap.project.as_ref().map(|p| &p.path) != self.timeline.project.as_ref() {
            let path = self.snap.project.as_ref().map(|p| p.path.clone());
            self.inspector.pinned = None;
            self.inspector.seen = None;
            self.timeline.switch_project(path);
            self.effects_page.switch_project();
            self.export.switch_project();
        }
        self.prune_pinned();
    }

    pub(super) fn register_and_pin_keys(&mut self, fired: &Fired) {
        if self.snap.project.is_none() {
            return;
        }
        let not_export = self.effects_page.page != Page::Export;
        if fired.pressed(Action::PasteAttributes)
            && not_export
            && !self.snap.selection.clips.is_empty()
        {
            self.open_paste_attributes(self.snap.selection.clips.to_vec());
        }
        if fired.pressed(Action::SaveToRegister)
            && not_export
            && (!self.snap.selection.clips.is_empty() || self.valid_pinned_clip().is_some())
        {
            self.open_registers(super::registers::RegisterMode::Save);
        }
        if fired.pressed(Action::PasteFromRegister)
            && not_export
            && !self.snap.selection.clips.is_empty()
        {
            self.open_registers(super::registers::RegisterMode::Paste);
        }
        if fired.pressed(Action::PinInspector)
            && (self.valid_pinned_clip().is_some() || !self.snap.selection.clips.is_empty())
        {
            self.send("gui.inspector.pin", json!({}));
        }
    }

    pub fn close_panel(&mut self, panel: vidcut_commands::GuiPanel) {
        use vidcut_commands::GuiPanel;
        self.timeline.picture_grab.forget_hidden(panel);
        if self.effects_page.page == Page::Audio
            && let Some(on) = self.audio_page.panel(panel)
        {
            *on = false;
            return;
        }
        if self.effects_page.page == Page::Edit && self.edit_page.close(panel) {
            return;
        }
        match panel {
            GuiPanel::QuickExport => self.export.close_quick(),
            GuiPanel::Jobs => self.export.show_jobs = false,
            GuiPanel::Mixer => self.show_mixer = false,
            GuiPanel::BusFormat => self.mixer.bus_format = None,
            GuiPanel::BusAssign => self.close_bus_assign(),
            GuiPanel::VcaAssign => self.close_vca_assign(),
            GuiPanel::KeyframeTray => self.key_tray = false,
            GuiPanel::Preferences => self.preferences.open = false,
            GuiPanel::KeyboardCustomization => self.preferences.keys_open = false,
            GuiPanel::Help => self.help.open = false,
            GuiPanel::CommandPalette => self.close_palette(),
            GuiPanel::History => self.history.close(),
            GuiPanel::Transcription => self.transcription.open = false,
            GuiPanel::Voices => self.voices.open = false,
            GuiPanel::SyncClips => self.close_sync_clips(),
            GuiPanel::Media => {
                if self.left == LeftTab::Pool {
                    self.left = LeftTab::Hidden;
                }
            }
            GuiPanel::SyncBin
            | GuiPanel::Transitions
            | GuiPanel::Titles
            | GuiPanel::Effects
            | GuiPanel::Inspector
            | GuiPanel::Keyframes => {
                let tab = match panel {
                    GuiPanel::SyncBin => LeftTab::SyncBin,
                    GuiPanel::Transitions => LeftTab::Transitions,
                    GuiPanel::Titles => LeftTab::Titles,
                    GuiPanel::Effects => LeftTab::Effects,
                    GuiPanel::Keyframes => LeftTab::Keyframes,
                    _ => LeftTab::Inspector,
                };
                if self.left == tab {
                    self.left = LeftTab::Pool;
                }
            }
            GuiPanel::Generators => {
                if self.left == LeftTab::Effects && self.effects_tab == EffectsTab::Generators {
                    self.left = LeftTab::Pool;
                }
            }
            GuiPanel::Metadata => self.show_metadata_strip(false),
            GuiPanel::ClipInfo => self.clip_info.open = false,
            GuiPanel::ManageRenderCache => self.cache_manager.open = false,
            GuiPanel::MediaStorage => self.export.media_storage = None,
            GuiPanel::Transform | GuiPanel::Crop | GuiPanel::DynamicZoom => {
                let tool = match panel {
                    GuiPanel::Crop => PictureTool::Crop,
                    GuiPanel::DynamicZoom => PictureTool::DynamicZoom,
                    _ => PictureTool::Transform,
                };
                let g = &mut self.timeline.picture_grab;
                if g.tool == Some(tool) {
                    g.tool = None;
                }
            }
            GuiPanel::SpeedTool => self.timeline.picture_grab.speed = false,
            GuiPanel::ColorTool => self.timeline.picture_grab.color = false,
            GuiPanel::SmartReframe => self.timeline.picture_grab.reframe = false,
            GuiPanel::EffectsOverlay => self.timeline.picture_grab.effects = false,
            GuiPanel::Tools => self.timeline.picture_grab.row = false,
            GuiPanel::TitleText => self.stop_title_text(),
            GuiPanel::TextPlusText => self.stop_text_plus_text(),
            GuiPanel::SelectTool => self.close_select_tool(),
            GuiPanel::EffectsSearch => self.close_effects_search(),
            GuiPanel::Equalizer => self.close_track_equalizer(),
            GuiPanel::Dynamics => self.close_track_dynamics(),
            GuiPanel::PathSettings => self.close_path_settings(),
            GuiPanel::BusSends => self.close_bus_sends(),
            GuiPanel::Pan => self.close_track_pan(),
            GuiPanel::DialogueLeveler => self.close_track_leveler(),
            GuiPanel::Insert => self.close_insert(),
            GuiPanel::Plugin => self.close_plugin(),
            GuiPanel::KeyframeWindow => self.edit_page.key_window = false,
            GuiPanel::Meters
            | GuiPanel::SourceViewer
            | GuiPanel::AudioTrack
            | GuiPanel::Offline
            | GuiPanel::AudioTransitions
            | GuiPanel::EffectsLibrary
            | GuiPanel::EditIndex
            | GuiPanel::TrackIndex
            | GuiPanel::MarkerIndex => {}
        }
    }

    pub fn gui_state(&self) -> bridge::GuiState {
        profiling::function_scope!();
        use vidcut_commands::GuiPanel;
        let quick = self.export.quick_open();
        let tool = self.timeline.picture_grab.tool;
        let audio = (self.effects_page.page == Page::Audio).then_some(self.audio_page);
        let edit = (self.effects_page.page == Page::Edit).then_some(self.edit_page);
        let media = match (audio, edit) {
            (Some(a), _) => a.media,
            (_, Some(e)) => e.visible(super::edit_page::EditLeft::Media),
            (None, None) => self.left == LeftTab::Pool,
        };
        let edit_open = |panel: GuiPanel, other: bool| match edit {
            Some(e) => e.open(panel).unwrap_or(false),
            None => other,
        };
        let inspector = match (audio, edit) {
            (Some(a), _) => a.inspector,
            (_, Some(e)) => e.inspector,
            (None, None) => self.left == LeftTab::Inspector,
        };
        let open = [
            (GuiPanel::QuickExport, quick),
            (GuiPanel::Jobs, self.export.show_jobs),
            (GuiPanel::Mixer, audio.map_or(self.show_mixer, |a| a.mixer)),
            (GuiPanel::BusFormat, self.mixer.bus_format.is_some()),
            (GuiPanel::BusAssign, self.bus_assign_open()),
            (GuiPanel::VcaAssign, self.vca_assign_open()),
            (GuiPanel::KeyframeTray, self.key_tray),
            (GuiPanel::Preferences, self.preferences.open),
            (GuiPanel::KeyboardCustomization, self.preferences.keys_open),
            (GuiPanel::Help, self.help.open),
            (GuiPanel::CommandPalette, self.palette.open),
            (GuiPanel::History, self.history.open),
            (GuiPanel::Transcription, self.transcription.open),
            (GuiPanel::Voices, self.voices.open),
            (GuiPanel::Media, media),
            (GuiPanel::SyncBin, self.left == LeftTab::SyncBin),
            (GuiPanel::SyncClips, self.sync_clips.open),
            (
                GuiPanel::Transitions,
                edit_open(GuiPanel::Transitions, self.left == LeftTab::Transitions),
            ),
            (
                GuiPanel::AudioTransitions,
                edit_open(GuiPanel::AudioTransitions, false),
            ),
            (
                GuiPanel::Titles,
                edit_open(GuiPanel::Titles, self.left == LeftTab::Titles),
            ),
            (
                GuiPanel::Effects,
                edit_open(
                    GuiPanel::Effects,
                    self.left == LeftTab::Effects && self.effects_tab == EffectsTab::Video,
                ),
            ),
            (
                GuiPanel::Generators,
                edit_open(
                    GuiPanel::Generators,
                    self.left == LeftTab::Effects && self.effects_tab == EffectsTab::Generators,
                ),
            ),
            (GuiPanel::Inspector, inspector),
            (
                GuiPanel::Keyframes,
                edit.map_or(self.left == LeftTab::Keyframes, |e| e.keyframes),
            ),
            (
                GuiPanel::KeyframeWindow,
                edit.is_some_and(|e| e.keyframes && e.key_window),
            ),
            (GuiPanel::Metadata, self.metadata_strip),
            (GuiPanel::ClipInfo, self.clip_info.open),
            (GuiPanel::ManageRenderCache, self.cache_manager.open),
            (GuiPanel::MediaStorage, self.export.media_storage.is_some()),
            (GuiPanel::Transform, tool == Some(PictureTool::Transform)),
            (GuiPanel::Crop, tool == Some(PictureTool::Crop)),
            (
                GuiPanel::DynamicZoom,
                tool == Some(PictureTool::DynamicZoom),
            ),
            (
                GuiPanel::SpeedTool,
                tool.is_none() && self.timeline.picture_grab.speed,
            ),
            (
                GuiPanel::ColorTool,
                tool.is_none() && self.timeline.picture_grab.color,
            ),
            (GuiPanel::SmartReframe, self.reframe_shown()),
            (GuiPanel::EffectsOverlay, self.effects_overlay_shown()),
            (GuiPanel::Tools, self.timeline.picture_grab.row),
            (GuiPanel::TitleText, self.typing_title_text()),
            (GuiPanel::TextPlusText, self.typing_text_plus_text()),
            (GuiPanel::SelectTool, self.select_tool_open()),
            (GuiPanel::EffectsSearch, self.effects_search_open()),
            (GuiPanel::Equalizer, self.track_equalizer_open()),
            (GuiPanel::Dynamics, self.track_dynamics_open()),
            (GuiPanel::PathSettings, self.path_settings_open()),
            (GuiPanel::BusSends, self.bus_sends_open()),
            (GuiPanel::Pan, self.track_pan_open()),
            (GuiPanel::DialogueLeveler, self.track_leveler_open()),
            (GuiPanel::Insert, self.insert_open()),
            (GuiPanel::Plugin, self.plugin_open()),
            (GuiPanel::Meters, audio.is_some_and(|a| a.meters)),
            (GuiPanel::SourceViewer, edit.is_some_and(|e| e.source)),
            (
                GuiPanel::AudioTrack,
                self.two_viewers() && edit.is_some_and(|e| e.audio_track),
            ),
            (
                GuiPanel::Offline,
                self.two_viewers() && edit.is_some_and(|e| e.offline),
            ),
            (
                GuiPanel::EffectsLibrary,
                edit_open(GuiPanel::EffectsLibrary, false),
            ),
            (GuiPanel::EditIndex, edit_open(GuiPanel::EditIndex, false)),
            (GuiPanel::TrackIndex, edit_open(GuiPanel::TrackIndex, false)),
            (
                GuiPanel::MarkerIndex,
                edit_open(GuiPanel::MarkerIndex, false),
            ),
        ];
        let (edit, edits) = self.selected_edit_points();
        let page = self.effects_page.page;
        bridge::GuiState {
            page,
            grade: self.shown_level(),
            layer: self.shown_layer(),
            palette: self.effects_page.palette,
            primaries: self.effects_page.primaries,
            curve: self.effects_page.curve,
            curve_mode: self.effects_page.curve_mode,
            curve_splines: self.effects_page.curve_splines,
            curve_histogram: self.effects_page.curve_histogram,
            curve_expanded: self.effects_page.curve_expanded,
            soft_clip: self.effects_page.soft_clip,
            window: self.effects_page.window,
            tracker_finds: self.effects_page.tracker.chosen(),
            tracker_frame: self.effects_page.tracker.frame_mode,
            tracker_height: f64::from(self.effects_page.tracker.tall),
            tracker_zoom: f64::from(self.effects_page.tracker.wide),
            mask_settings: !self.effects_page.mask.hide_settings,
            mask_overlay: self.effects_page.mask.overlay,
            show_strokes: !self.effects_page.mask.hide_strokes,
            clip: match (page, self.shown_level()) {
                (Page::Effects, _) => self.effects_clip(),
                (Page::Color, GradeLevel::Timeline)
                | (Page::Cut | Page::Edit | Page::Export | Page::Audio, _) => None,
                (Page::Color, _) => self.color_clip(),
            },
            nodes: self.effects_page.nodes.clone(),
            node: self.effects_page.picked().map(str::to_owned),
            element: self.effects_page.element,
            path: self.picked_path(),
            path_tool: self.effects_page.path_tool,
            edit_tool: self.timeline.tool,
            grade_nodes: match page {
                Page::Color => self.effects_page.picked_grade().to_vec(),
                Page::Effects | Page::Cut | Page::Edit | Page::Export | Page::Audio => Vec::new(),
            },
            grade_node: match page {
                Page::Color => self.effects_page.grade_nodes.last().copied(),
                Page::Effects | Page::Cut | Page::Edit | Page::Export | Page::Audio => None,
            },
            node_zoom: self.node_zoom(),
            node_list: self.effects_page.grade_list,
            node_wide: self.effects_page.grade_wide,
            album: self.shown_album(),
            albums: self.gallery.albums,
            album_sort: self.gallery.album_sort,
            album_sort_order: self.gallery.album_sort_order,
            preview_memory: self.gallery.preview_memory.is_some(),
            wipe_on: self.gallery.wipe_on,
            wipe_still: self.active_wipe_still_id(),
            wipe: self.gallery.wipe,
            split_screen_on: self.gallery.split_screen_on,
            split_screen_mode: self.gallery.split_screen_mode,
            split_screen_outline: self.gallery.split_screen_outline,
            color_group: self.current_color_group(),
            memories: self.gallery.memories,
            viewers: self.viewer_state(),
            time: self.page_clock(),
            edit,
            edits,
            target: self
                .target
                .clone()
                .unwrap_or_else(|| vidcut_project::model::MAIN.into()),
            timeline: crate::bridge::TimelineViewState {
                base: self.timeline_state(),
                viewer_background: self.viewer_background,
            },
            audio_zoom: self.audio_zoom(),
            dual_screen: self.edit_page.dual,
            full_screen_timeline: self.edit_page.full_timeline,
            primary_display: self.primary_display.clone(),
            windows: open
                .into_iter()
                .filter_map(|(panel, open)| open.then_some(panel))
                .collect(),
            hidden_overlay: (self.timeline.picture_grab.hidden()).and_then(Overlay::panel),
            jobs: self.export.selected.clone(),
            job_details: self.export.job_details,
            show_all_projects: self.export.show_all_projects,
            review_before_upload: self.export.review_before_upload,
            pending_review: self
                .export
                .pending_review
                .iter()
                .map(|r| crate::bridge::PendingReview {
                    job: r.job.clone(),
                    title: r.title.clone(),
                    outputs: r.outputs.clone(),
                })
                .collect(),
            media_storage: self
                .export
                .media_storage
                .as_ref()
                .map(|m| m.selected.clone().unwrap_or_else(|| m.folder.clone())),
            clips: !self.export.hide_clips,
            clip_label: self.export.clip_label,
            edit_job: self.export.editing.clone(),
            automation_rows: self.automation_rows_state(),
            automation_pencil: self.automation.pencil,
            mixer_vca: self.mixer.options.vca,
            elastic_view: self
                .project()
                .and_then(|p| self.elastic_clip(p))
                .map(str::to_string),
            inspected_track: self.inspector.audio_track.clone().filter(|id| {
                inspector
                    && self
                        .project()
                        .is_some_and(|p| p.track(id).is_some_and(|t| t.has_sound()))
            }),
            keyframes: self.keyframes_state(),
            stacked_timelines: self.stacked_state(),
            offline_ref: self.offline_ref_state(),
            layout_locked: self.layout_locked,
            active_layout: self.active_layout.clone(),
            layout_modified: self.layout_modified(),
            saved_layouts: self.saved_layouts.clone(),
            pinned_clip: self.valid_pinned_clip(),
            layout_snapshot: self.capture_layout(),
        }
    }

    pub fn two_up_stats(&self) -> crate::bridge::TwoUpStats {
        use crate::bridge::{TwoUpCell, TwoUpShown, TwoUpStats};
        let counts = self
            .cells
            .as_ref()
            .map(|s| s.engine.counts())
            .unwrap_or_default();
        TwoUpStats {
            shown: self.two_up.as_ref().map(|t| TwoUpShown {
                mode: t.mode.to_string(),
                cells: t
                    .cells
                    .iter()
                    .map(|c| {
                        c.as_ref().map(|c| TwoUpCell {
                            frame: c.frame,
                            source_frame: c.source_frame,
                            exact: c.exact,
                        })
                    })
                    .collect(),
            }),
            asked: counts.asked,
            passed_over: counts.passed_over,
        }
    }

    pub(super) fn dissolve_target(&self) -> Value {
        use super::timeline::Side;
        match self.timeline.edit {
            Some(e) => {
                let align = match e.side {
                    Side::Out => "end",
                    Side::In => "start",
                    Side::Both | Side::Audio => "center",
                };
                json!({
                    "at": e.at,
                    "track": e.track.id(),
                    "align": align,
                    "picture": e.side != Side::Audio,
                })
            }
            None => json!({
                "at": self.snap.timeline.position,
                "clips": self.snap.selection.clips,
            }),
        }
    }

    pub(super) fn send(&self, method: &str, params: Value) {
        self.live.request(method, self.linked(method, params));
    }

    pub(super) fn linked(&self, method: &str, mut params: Value) -> Value {
        if !self.linked_selection() {
            alone(method, &mut params);
        }
        if self.layering() {
            layered(method, &mut params);
        }
        params
    }

    pub(super) fn show_timeline(&self) {
        if self.snap.viewer != vidcut_commands::ViewerMode::Timeline {
            self.send("viewer.set", json!({ "mode": "timeline" }));
        }
    }

    pub(super) fn send_drag(&self, method: &str, params: Value) {
        self.live.request_drag(method, self.linked(method, params));
    }

    pub(super) fn project(&self) -> Option<&Project> {
        self.snap.project()
    }

    fn audio_level_menu(&mut self, ui: &mut egui::Ui) {
        let bindings = self.snap.bindings.clone();
        let clips = self.snap.selection.clips.clone();
        ui.add_enabled_ui(!clips.is_empty(), |ui| {
            ui.menu_button("Audio", |ui| {
                for (label, action, by) in LEVELS {
                    let item = egui::Button::new(label)
                        .shortcut_text(bindings.first(action).unwrap_or_default());
                    if ui.add(item).clicked() {
                        self.send("clip.set", json!({ "clips": clips, "gain_by": by }));
                        ui.close();
                    }
                }
            });
        });
    }

    pub(super) fn project_shared(&self) -> Option<Arc<Project>> {
        self.snap.project.as_ref().map(|s| s.project.clone())
    }

    pub(super) fn fonts(&self) -> bridge::Fonts {
        (self.snap.project.as_ref()).map_or_else(Arc::default, |s| s.fonts.clone())
    }

    pub(super) fn timeline_colors(&self) -> vidcut_project::model::TimelineSpace {
        self.snap
            .project
            .as_ref()
            .map_or(vidcut_project::model::TimelineSpace::Sdr, |s| s.colors)
    }

    pub(super) fn fps(&self) -> Rational {
        self.project()
            .map_or(Rational::new(30, 1).expect("valid"), |p| p.fps())
    }

    pub(super) fn dropped(&self) -> i64 {
        match self.project() {
            Some(p) if p.counts_drop_frame() => p.fps().dropped_per_minute(),
            _ => 0,
        }
    }

    pub(super) fn frame_digits(&self) -> usize {
        self.fps().frame_digits()
    }

    pub(super) fn tc(&self, frame: i64) -> String {
        match self.project() {
            Some(p) => p.timecode(frame),
            None => format_timecode(frame, self.fps(), 0, false),
        }
    }

    pub(super) fn src_tc(&self, frame: i64) -> String {
        match self.project() {
            Some(p) => p.length_timecode(frame),
            None => format_timecode(frame, self.fps(), 0, false),
        }
    }

    pub(super) fn clip_frames(&self, media: &str) -> i64 {
        self.project()
            .and_then(|p| p.media(media).map(|m| p.clip_frames(m)))
            .unwrap_or(0)
    }

    pub(super) fn tape_order(&self) -> Vec<String> {
        self.snap.tape.iter().map(|e| e.media.clone()).collect()
    }

    pub(super) fn crossing_span(&self) -> Option<(i64, i64)> {
        let p = self.project()?;
        if p.tape_marks.order != self.tape_order() {
            return None;
        }
        vidcut_project::tape::crossing_span(
            &self.snap.tape,
            p.tape_marks.mark_in,
            p.tape_marks.mark_out,
        )
    }

    pub(super) fn multi_on(&self) -> bool {
        self.snap.viewer == ViewerMode::MultiSource && !self.snap.multi_alone
    }

    pub(super) fn set_viewer_marks(&self, mut params: Value) {
        if self.snap.open_timeline_clip().is_some() && !self.linked_selection() {
            params["alone"] = json!(true);
        }
        let across = matches!(self.trim_ripple(), super::timeline::edits::Ripple::Across);
        if self.snap.open_timeline_clip().is_some() && across && params["slip"] != json!(true) {
            params["ripple"] = json!(true);
        }
        self.send("viewer.marks.set", params);
    }

    pub(super) fn viewer_span(&self) -> Option<(i64, i64)> {
        self.snap.viewer_marks().map(|marks| {
            (
                marks.mark_in.unwrap_or(0),
                marks.mark_out.unwrap_or(self.snap.source.frames),
            )
        })
    }

    fn implied_media<'a>(&self, p: &'a Project) -> Option<&'a vidcut_project::model::Media> {
        let s = &self.snap;
        let mode = match s.viewer.is_source() {
            true => s.viewer,
            false => s.last_source,
        };
        let media = s.source_media.as_deref()?;
        let opened = s.source_timeline.as_ref().is_some_and(|t| t.media == media);
        if self.effects_page.page != Page::Edit || mode != ViewerMode::SourceClip || opened {
            return None;
        }
        p.media(media)
    }

    pub(super) fn implied_mark(&self, p: &Project) -> Option<(String, Implied)> {
        let m = self.implied_media(p)?;
        let implied = lookup::implied::implied(p, m, &m.marks)?;
        Some((m.id.clone(), implied))
    }

    pub(super) fn preview_mark(&self, p: &Project) -> Option<(String, Implied)> {
        self.implied_mark(p)
            .filter(|_| self.timeline.options.preview_marks)
    }

    fn multi_part(&self) -> Option<lookup::multicam::GridPart> {
        self.snap
            .source_grid
            .part(self.snap.source_media.as_deref()?, &self.snap.multi_marks)
    }

    pub(super) fn edit_sources(&self) -> Vec<Value> {
        if self.sync_grid_on() {
            return Vec::new();
        }
        if self.snap.viewer == ViewerMode::SourceTape && self.crossing_span().is_some() {
            return vec![json!({ "tape": true })];
        }
        if let Some(g) = self.snap.open_generator() {
            return vec![g.params()];
        }
        if let Some(k) = self.snap.open_compound() {
            return vec![json!({ "compound": k.id })];
        }
        if let Some(t) = self.snap.open_source_timeline() {
            return vec![json!({ "timeline": t.id })];
        }
        let Some(p) = self.project() else {
            return Vec::new();
        };
        let edit = self.effects_page.page == Page::Edit;
        let range = |media: &str| -> Option<Value> {
            let m = p.media(media)?;
            let own = self
                .snap
                .open_timeline_clip()
                .is_none_or(|t| t.media != media);
            if own && m.marks.audio.is_some() {
                return Some(json!({ "media": media }));
            }
            let (a, b) = self.marked_range(media);
            let mut s = json!({ "media": media, "range": format!("{a}f..{b}f") });
            if edit && self.backtimed(media) {
                s["backtime"] = json!(true);
            }
            (b > a).then_some(s)
        };
        if self.multi_on() {
            return self
                .multi_part()
                .map(|part| {
                    let (a, b) = match p.media(&part.media) {
                        Some(m) => p.clip_span(m, part.range),
                        None => part.range,
                    };
                    json!({
                        "media": part.media,
                        "range": format!("{a}f..{b}f"),
                        "lead": part.lead,
                    })
                })
                .into_iter()
                .collect();
        }
        match self.snap.source_at() {
            Some((media, _)) => range(media).into_iter().collect(),
            None => self
                .snap
                .selection
                .media
                .iter()
                .filter_map(|m| range(m))
                .collect(),
        }
    }

    pub(super) fn forget_view_state(&mut self) -> ViewState {
        ViewState {
            folders: self.folders.forget(),
            options: std::mem::take(&mut self.timeline.options),
            viewer_background: std::mem::take(&mut self.viewer_background),
            recent: std::mem::take(&mut self.recent),
        }
    }

    pub(super) fn restore_view_state(&mut self, old: ViewState) {
        self.folders.restore(old.folders);
        self.timeline.options = old.options;
        self.viewer_background = old.viewer_background;
        self.recent = old.recent;
    }

    pub(super) fn after_reset(&mut self) {
        self.folders = super::folders::Folders::load();
        self.timeline.options = super::timeline::Options::load();
        self.viewer_background = load_viewer_background();
        self.recent = recent_projects();
    }

    pub(super) fn say(&mut self, text: impl Into<String>) {
        self.flash = Some((text.into(), std::time::Instant::now()));
    }

    fn multi_refusal(&self, method: &str) -> Option<&'static str> {
        if self.snap.multi_marks.is_empty() && matches!(method, "edit.append" | "edit.smart_insert")
        {
            return Some("Set an In or Out First");
        }
        self.multi_part()
            .is_none()
            .then_some("This Camera Has No Frames Between the Marks")
    }

    pub(super) fn close_up(&mut self) {
        let at = self.snap.timeline.position;
        let ask = ("edit.close_up", json!({ "at": at }));
        let request = Request::Edit(EditCommand::EditCloseUp {
            at: None,
            zoom: None,
            download: false,
        });
        let faces = self
            .project()
            .is_some_and(|p| bridge::ask().close_up_finds_face(p, &request, at));
        match faces {
            true => {
                let wanted = bridge::Model::Finder(Subject::Face, FindModel::Fast);
                self.ask(vec![ask], wanted)
            }
            false => self.send(ask.0, ask.1),
        }
    }

    pub(super) fn edit_function(&mut self, method: &str) {
        if self.multi_on()
            && let Some(refusal) = self.multi_refusal(method)
        {
            if method == "edit.smart_insert"
                && self.snap.multi_marks.is_empty()
                && let Some(p) = self.project()
            {
                let at = lookup::nearest_edit(p, self.snap.timeline.position);
                self.seek(PlayerId::Timeline, at, false);
            }
            self.say(refusal);
            return;
        }
        self.edit_from(method, self.edit_sources());
    }

    fn source_tracks_to(&self, source: &mut Value, target: Option<&str>) {
        let Some(p) = self.project() else {
            return;
        };
        let text = |key: &str| source.get(key).and_then(Value::as_str);
        let shape = if let Some(m) = text("media").filter(|m| !m.is_empty()) {
            p.media(m)
                .map(|m| (m.info.video.is_some(), m.info.sound_tracks().len()))
        } else if let Some(k) = text("compound") {
            p.pooled_compound(k)
                .filter(|_| !self.snap.decompose_on_edit)
                .map(|k| {
                    (
                        k.has_picture() || !k.has_sound(),
                        usize::from(k.has_sound()),
                    )
                })
        } else if let Some(t) = text("timeline") {
            p.compound(t)
                .filter(|_| !self.snap.decompose_on_edit)
                .map(|k| {
                    (
                        k.has_picture() || !k.has_sound(),
                        usize::from(k.has_sound()),
                    )
                })
        } else if source.get("generator").is_some() || source.get("adjustment").is_some() {
            Some((true, 0))
        } else {
            None
        };
        let Some((picture, sounds)) = shape else {
            return;
        };
        let rows = self
            .source_controls
            .rows_of(picture, sounds, self.audio_only, target);
        let tracks = self.source_controls.edit_tracks(picture, &rows);
        if !tracks.is_empty() {
            source["source_tracks"] = json!(tracks);
        }
    }

    pub(super) fn only_toggles(&self, source: &mut Value) {
        if self.video_only {
            source["video_only"] = json!(true);
        }
        if self.audio_only {
            source["audio_only"] = json!(true);
        }
    }

    pub(super) fn replace_clip(&mut self) {
        let Some((media, frame)) = self.snap.source_at().map(|(m, f)| (m.to_string(), f)) else {
            self.say("Open a clip in the Source Viewer first");
            return;
        };
        let source = json!({ "media": media, "source_at": format!("{frame}f") });
        self.edit_from("edit.replace_clip", vec![source]);
    }

    pub(super) fn edit_from(&mut self, method: &str, sources: Vec<Value>) {
        if self.active_tab_empty() {
            return;
        }
        let playhead = self.snap.timeline.position;
        let multi = self.multi_on();
        let cut = self.effects_page.page == Page::Cut;
        let edit = self.effects_page.page == Page::Edit;
        let with_position = |mut s: Value| {
            match method {
                "edit.smart_insert" => s["playhead"] = json!(playhead),
                "edit.insert" => {
                    s["at"] = json!(playhead);
                    s["use_marks"] = json!(true);
                    if edit {
                        s["across"] = json!(true);
                    }
                }
                "edit.append" if edit => s["across"] = json!(true),
                "edit.overwrite"
                | "edit.ripple_overwrite"
                | "edit.fit_to_fill"
                | "edit.replace_clip" => s["at"] = json!(playhead),
                "edit.place_on_top" => {
                    s["at"] = json!(playhead);
                    s["to_edit"] = json!(cut);
                }
                "edit.source_overwrite" => {
                    s["at"] = json!(playhead);
                    if multi {
                        s["grid"] = json!(true);
                    } else if s.get("generator").is_none()
                        && let Some(params) = s.as_object_mut()
                    {
                        params.remove("range");
                    }
                }
                _ => {}
            }
            s
        };
        let target = self
            .target
            .clone()
            .filter(|_| {
                !matches!(
                    method,
                    "edit.append" | "edit.place_on_top" | "edit.source_overwrite"
                )
            })
            .filter(|t| self.project().is_some_and(|p| p.track(t).is_some()));
        let sources: Vec<Value> = sources
            .into_iter()
            .map(|mut s| {
                self.only_toggles(&mut s);
                self.source_tracks_to(&mut s, target.as_deref());
                if let Some(t) = &target {
                    s["track"] = json!(t);
                }
                s
            })
            .collect();
        match sources.len() {
            0 if self.sync_grid_on() => self.say("Select a Camera First"),
            0 => self.say("Open a clip or select pool media first"),
            1 => self.send(
                method,
                with_position(sources.into_iter().next().expect("one")),
            ),
            _ if method == "edit.append" || method == "edit.source_overwrite" => {
                let last = sources.len() - 1;
                let commands: Vec<Value> = sources
                    .into_iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let mut params = with_position(s);
                        if method == "edit.source_overwrite" && i < last {
                            params["keep_marks"] = json!(true);
                        }
                        json!({ "method": method, "params": params })
                    })
                    .collect();
                let action = method.trim_start_matches("edit.").replace('_', " ");
                let label = format!("{action} {} clips", commands.len());
                self.send("apply", json!({ "commands": commands, "label": label }));
            }
            _ => self.send(
                method,
                with_position(sources.into_iter().next().expect("one")),
            ),
        }
    }

    pub(super) fn seek(&self, player: PlayerId, frame: i64, fast: bool) {
        let viewer = match player {
            PlayerId::Timeline => ViewerMode::Timeline,
            PlayerId::Source => self.snap.last_source,
        };
        self.send(
            "player.seek",
            json!({ "at": frame.max(0), "viewer": viewer, "fast": fast }),
        );
    }

    fn notices(&mut self, ui: &mut egui::Ui) {
        if let Some((text, at)) = &self.flash {
            if at.elapsed().as_secs() < 6 {
                ui.label(RichText::new(text).color(theme::colors().accent));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
                return;
            }
            self.flash = None;
        }
        let Some(n) = self
            .snap
            .notices
            .back()
            .filter(|n| n.seq > self.notices_done)
        else {
            return;
        };
        let now = ui.input(|i| i.time);
        let shown = match self.notice_shown {
            Some((seq, at)) if seq == n.seq => at,
            _ => now,
        };
        let hold = if n.error { 20.0 } else { 6.0 };
        let age = now - shown;
        if age >= hold + NOTICE_FADE {
            self.notices_done = n.seq;
            return;
        }
        let opacity = (1.0 - (age - hold) / NOTICE_FADE).clamp(0.0, 1.0) as f32;
        let color = if n.error {
            theme::colors().error
        } else {
            theme::colors().text_dim
        };
        let text = ui
            .scope(|ui| {
                ui.set_max_width((ui.available_width() - 30.0).max(0.0));
                ui.add(
                    egui::Label::new(RichText::new(&n.text).color(color.gamma_multiply(opacity)))
                        .truncate(),
                )
            })
            .inner;
        let close = ui.add(
            egui::Button::new(
                RichText::new(egui_phosphor::regular::X)
                    .color(theme::colors().text_dim.gamma_multiply(opacity)),
            )
            .frame(false)
            .small(),
        );
        close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Dismiss"));
        if close.clicked() {
            self.notices_done = n.seq;
            return;
        }
        let shown = if text.hovered() || close.hovered() {
            now - age.min(hold)
        } else {
            shown
        };
        self.notice_shown = Some((n.seq, shown));
        let wait = if age < hold { hold - age } else { 1.0 / 30.0 };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(wait));
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        profiling::function_scope!();
        ui.horizontal(|ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New Project…").clicked() {
                    self.open_new_project();
                }
                if ui.button("Open Project…").clicked() {
                    self.pick_project(ui.ctx(), None);
                }
                ui.menu_button("Open Recent", |ui| {
                    for p in self.recent.clone() {
                        if ui.button(p.display().to_string()).clicked() {
                            self.send("project.open", json!({ "path": p }));
                        }
                    }
                });
                ui.separator();
                let open = self.project().is_some();
                if !open {
                    super::dialog::why(ui, "open a project for these");
                }
                if ui
                    .add_enabled(open, egui::Button::new("Project Settings…"))
                    .clicked()
                {
                    self.open_project_settings();
                }
                ui.separator();
                if ui
                    .add_enabled(open, egui::Button::new("Import Media…"))
                    .clicked()
                {
                    self.import_media();
                }
                if ui
                    .add_enabled(open, egui::Button::new("Import Media Folder…"))
                    .clicked()
                {
                    self.import_folder();
                }
                if ui
                    .add_enabled(open, egui::Button::new("Import Subtitle…"))
                    .clicked()
                {
                    self.import_subtitle(ui.ctx());
                }
                if ui.add_enabled(open, egui::Button::new("New Bin")).clicked() {
                    self.new_bin();
                }
                let shortcut = self.snap.bindings.first(Action::NewTimeline);
                let new_timeline =
                    egui::Button::new("New Timeline…").shortcut_text(shortcut.unwrap_or_default());
                if ui.add_enabled(open, new_timeline).clicked() {
                    self.open_new_timeline();
                }
                if ui
                    .add_enabled(open, egui::Button::new("Import Timeline (OTIO)…"))
                    .clicked()
                {
                    self.import_timeline(ui.ctx(), false);
                }
                if ui
                    .add_enabled(
                        open,
                        egui::Button::new("Import Timeline, Decomposing Compound Clips…"),
                    )
                    .clicked()
                {
                    self.import_timeline(ui.ctx(), true);
                }
                if ui
                    .add_enabled(open, egui::Button::new("Export Timeline (OTIO)…"))
                    .clicked()
                {
                    self.export_timeline(ui.ctx(), false);
                }
                if ui
                    .add_enabled(
                        open,
                        egui::Button::new("Export Timeline with Media (OTIOZ)…"),
                    )
                    .clicked()
                {
                    self.export_timeline(ui.ctx(), true);
                }
                let subtitles = self.project().is_some_and(|p| !p.subtitles.is_empty());
                if ui
                    .add_enabled(subtitles, egui::Button::new("Export Subtitle…"))
                    .clicked()
                {
                    self.export_subtitle(ui.ctx(), None);
                }
                if open && !subtitles {
                    super::dialog::why(ui, "no subtitle track yet");
                }
                ui.separator();
                if ui
                    .add(
                        egui::Button::new("Preferences…").shortcut_text(
                            self.snap
                                .bindings
                                .first(Action::Preferences)
                                .unwrap_or_default(),
                        ),
                    )
                    .clicked()
                {
                    self.open_preferences(ui.ctx());
                }
                if ui.button("Keyboard Customization…").clicked() {
                    self.preferences.keys_open = true;
                }
                ui.separator();
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Edit", |ui| {
                let (undo, redo) = self
                    .snap
                    .project
                    .as_ref()
                    .map(|p| {
                        let label = |s: &vidcut_commands::steps::Step| s.label.clone();
                        (p.history.undo().map(label), p.history.redo().map(label))
                    })
                    .unwrap_or_default();
                let named = |verb: &str, label: &Option<String>| match label {
                    Some(l) => format!("{verb} {l}"),
                    None => verb.to_string(),
                };
                let stripes = self
                    .timeline
                    .silence
                    .as_ref()
                    .map(|d| (d.can_undo(), d.can_redo()));
                let (undo, redo) = match stripes {
                    Some((u, r)) => (
                        u.then(|| "Stripe Change".to_string()),
                        r.then(|| "Stripe Change".to_string()),
                    ),
                    None => (undo, redo),
                };
                if ui
                    .add_enabled(
                        undo.is_some(),
                        egui::Button::new(named("Undo", &undo)).shortcut_text(
                            self.snap.bindings.first(Action::Undo).unwrap_or_default(),
                        ),
                    )
                    .clicked()
                {
                    match &mut self.timeline.silence {
                        Some(d) => d.undo(),
                        None => self.send("history.undo", json!({})),
                    }
                }
                if ui
                    .add_enabled(
                        redo.is_some(),
                        egui::Button::new(named("Redo", &redo)).shortcut_text(
                            self.snap.bindings.first(Action::Redo).unwrap_or_default(),
                        ),
                    )
                    .clicked()
                {
                    match &mut self.timeline.silence {
                        Some(d) => d.redo(),
                        None => self.send("history.redo", json!({})),
                    }
                }
                ui.add_enabled_ui(self.snap.project.is_some(), |ui| {
                    ui.menu_button("History", |ui| self.history_menu(ui));
                });
                ui.separator();
                self.clipboard_menu(ui);
                ui.separator();
                let export = self.effects_page.page == Page::Export;
                let clips = self.snap.selection.clips.clone();
                let pasted = !clips.is_empty() && self.snap.copied_clip.is_some();
                let paste = egui::Button::new("Paste Attributes…").shortcut_text(
                    (self.snap.bindings)
                        .first(Action::PasteAttributes)
                        .unwrap_or_default(),
                );
                if ui.add_enabled(pasted && !export, paste).clicked() {
                    self.open_paste_attributes(clips.to_vec());
                }
                let save_reg = egui::Button::new("Save to Register…").shortcut_text(
                    (self.snap.bindings)
                        .first(Action::SaveToRegister)
                        .unwrap_or_default(),
                );
                if ui
                    .add_enabled(
                        (!clips.is_empty() || self.valid_pinned_clip().is_some())
                            && !export
                            && self.snap.project.is_some(),
                        save_reg,
                    )
                    .clicked()
                {
                    self.open_registers(super::registers::RegisterMode::Save);
                }
                let paste_reg = egui::Button::new("Paste from Register…").shortcut_text(
                    (self.snap.bindings)
                        .first(Action::PasteFromRegister)
                        .unwrap_or_default(),
                );
                if ui
                    .add_enabled(!clips.is_empty() && !export, paste_reg)
                    .clicked()
                {
                    self.open_registers(super::registers::RegisterMode::Paste);
                }
                let remove = egui::Button::new("Remove Attributes…");
                if ui
                    .add_enabled(!clips.is_empty() && !export, remove)
                    .clicked()
                {
                    self.open_remove_attributes(clips.to_vec());
                }
                let edit = self.effects_page.page == Page::Edit;
                if ui
                    .add_enabled(
                        edit && self.snap.project.is_some() && !self.active_tab_empty(),
                        egui::Button::new("Delete Gaps"),
                    )
                    .clicked()
                {
                    self.send("edit.delete_gaps", json!({}));
                }
                self.edit_multicam_menu(ui);
                ui.menu_button("Edit Options", |ui| {
                    let mut on = self.snap.decompose_on_edit;
                    if ui
                        .checkbox(&mut on, "Decompose Compound Clips On Edit")
                        .clicked()
                    {
                        let editing = json!({ "decompose_on_edit": on });
                        self.send("preferences.set", json!({ "editing": editing }));
                    }
                    let mut on = self.snap.create_tracks_on_edit;
                    if ui
                        .checkbox(&mut on, "Automatically Create Tracks on Edit")
                        .clicked()
                    {
                        let editing = json!({ "create_tracks_on_edit": on });
                        self.send("preferences.set", json!({ "editing": editing }));
                    }
                });
            });
            ui.menu_button("Timeline", |ui| {
                if ui.button("Keyframes").clicked() {
                    self.open_keyframes();
                    ui.close();
                }
                let swap_key = self
                    .snap
                    .bindings
                    .first(Action::SwapTimelineSource)
                    .unwrap_or_default();
                let can_swap = self.snap.loaded_source_timeline().is_some();
                let swap =
                    egui::Button::new("Swap Timeline and Source Viewer").shortcut_text(swap_key);
                if ui.add_enabled(can_swap, swap).clicked() {
                    self.send("viewer.swap", json!({}));
                    ui.close();
                }
                let mut on = self.snap.audio_scrubbing;
                if ui.checkbox(&mut on, "Audio Scrubbing").clicked() {
                    self.send("player.audio_scrubbing", json!({ "on": on }));
                }
                let mut post_roll = self.snap.playback_post_roll;
                if ui.checkbox(&mut post_roll, "Playback Post-Roll").clicked() {
                    self.send("player.post_roll", json!({ "on": post_roll }));
                }
                if self.effects_page.page == Page::Edit {
                    let o = &mut self.timeline.options;
                    if ui
                        .checkbox(
                            &mut o.selection_follows_playhead,
                            "Selection Follows Playhead",
                        )
                        .changed()
                    {
                        o.save();
                        self.timeline.follow_key = None;
                    }
                }
                if matches!(self.effects_page.page, Page::Edit | Page::Audio) {
                    let layers = (self.project())
                        .is_some_and(|p| p.tracks.iter().any(|t| !t.layers.is_empty()));
                    let o = &mut self.timeline.options;
                    if ui
                        .checkbox(&mut o.layered, "Layered Audio Editing")
                        .changed()
                    {
                        o.save();
                    }
                    let flatten = egui::Button::new("Flatten Audio Track Layers");
                    if ui
                        .add_enabled(layers && !self.active_tab_empty(), flatten)
                        .clicked()
                    {
                        self.send("edit.flatten_layers", json!({}));
                        ui.close();
                    }
                }
                match self.project_shared() {
                    Some(p) => {
                        ui.menu_button("AI Tools", |ui| self.speech_item(ui));
                        ui.menu_button("Select Clips By Flag Color", |ui| {
                            self.select_by_flag_menu(ui, &p);
                        });
                        ui.separator();
                        self.timeline_actions_menu(ui, &p, false);
                    }
                    None => super::dialog::why(ui, "open a project for the rest"),
                }
            });
            ui.add_enabled_ui(self.snap.project.is_some(), |ui| {
                ui.menu_button("Trim", |ui| {
                    ui.menu_button("Roll", |ui| self.roll_menu(ui));
                });
            });
            ui.menu_button("Clip", |ui| {
                self.audio_level_menu(ui);
                ui.separator();
                self.multicam_clip_menu(ui);
                ui.separator();
                self.take_clip_menu(ui);
                if self.effects_page.page == Page::Edit {
                    ui.separator();
                    let open = self.snap.project.is_some();
                    let item = egui::Button::new("Match Frame to Source Clip");
                    if ui.add_enabled(open, item).clicked() {
                        self.send("viewer.match_frame", json!({ "inner": true }));
                        ui.close();
                    }
                }
            });
            ui.menu_button("Mark", |ui| {
                let shared = self.key_menu_why();
                for cmd in super::keyframe_editor::KeyCmd::ALL {
                    let why = self.key_cmd_why(cmd);
                    let mut button = egui::Button::new(cmd.label());
                    if let Some(key) = cmd.action().and_then(|a| self.snap.bindings.first(a)) {
                        button = button.shortcut_text(key);
                    }
                    let r = ui.add_enabled(why.is_none(), button);
                    let r = match why.filter(|_| shared.is_none()) {
                        Some(why) => r.on_disabled_hover_text(why),
                        None => r,
                    };
                    if r.clicked() {
                        self.key_cmd(cmd);
                        ui.close();
                    }
                }
                self.static_key_item(ui);
                self.audio_key_item(ui);
                if let Some(why) = shared {
                    super::dialog::why(ui, why);
                }
                ui.separator();
                let on = self.key_editor.has_selection();
                for step in super::keyframe_editor::Nudge::ALL {
                    if ui
                        .add_enabled(on, egui::Button::new(step.label()))
                        .clicked()
                    {
                        self.nudge_keys(step);
                        ui.close();
                    }
                }
                ui.separator();
                let mark_clip = egui::Button::new("Mark Clip").shortcut_text(
                    self.snap
                        .bindings
                        .first(Action::MarkClip)
                        .unwrap_or_default(),
                );
                let has_project = self.snap.project.is_some()
                    && self.effects_page.page != Page::Export
                    && !self.active_tab_empty();
                if ui.add_enabled(has_project, mark_clip).clicked() {
                    self.mark_clip();
                    ui.close();
                }
                self.create_subclip_button(ui);
                ui.separator();
                ui.menu_button("Add Flag", |ui| self.add_flag_menu(ui));
            });
            ui.menu_button("View", |ui| {
                if self.effects_page.page == Page::Edit {
                    ui.menu_button("Zoom Audio Waveform", |ui| self.zoom_waveform_menu(ui));
                }
                ui.menu_button("Viewer Overlay", |ui| self.viewer_overlay_menu(ui));
                ui.menu_button("Safe Area", |ui| self.safe_area_menu(ui));
                ui.menu_button("Scopes", |ui| self.scopes_menu(ui));
                ui.menu_button("Show Flags", |ui| self.show_flags_menu(ui));
                let mut on = self.snap.show_upscale;
                if ui.checkbox(&mut on, "Show Upscale").clicked() {
                    self.send("preferences.set", json!({ "viewer": { "upscale": on } }));
                    ui.close();
                }
                let audio = matches!(self.effects_page.page, Page::Edit | Page::Audio);
                let o = &mut self.timeline.options;
                if ui
                    .checkbox(&mut o.preview_marks, "Show Preview Marks")
                    .changed()
                {
                    o.save();
                    ui.close();
                }
                let o = &mut self.timeline.options;
                if ui
                    .checkbox(&mut o.multiview, "Enable Multiview Edit Preview")
                    .changed()
                {
                    o.save();
                    ui.close();
                }
                if audio
                    && ui
                        .checkbox(&mut o.layers, "Show Audio Track Layers")
                        .changed()
                {
                    o.save();
                    ui.close();
                }
            });
            ui.menu_button("Playback", |ui| self.playback_menu(ui));
            ui.menu_button("Color", |ui| self.color_menu(ui));
            ui.menu_button("Audio", |ui| self.audio_menu(ui));
            ui.menu_button("Workspace", |ui| self.workspace_menu(ui));
            ui.separator();
            self.bar_buttons(ui);
        });
    }

    fn roll_menu(&mut self, ui: &mut egui::Ui) {
        let clips = &self.snap.selection.clips;
        let alone = self.effects_page.page == Page::Cut && !clips.is_empty();
        for (label, edge) in [("Start to Playhead", "head"), ("End to Playhead", "tail")] {
            if ui.button(label).clicked() {
                self.send(
                    "edit.roll_to_playhead",
                    json!({
                        "edge": edge,
                        "at": self.snap.timeline.position,
                        "clips": clips,
                        "alone": alone,
                    }),
                );
                ui.close();
            }
        }
    }

    fn playback_menu(&mut self, ui: &mut egui::Ui) {
        if self.effects_page.page == Page::Edit {
            for (name, forward) in [("Next", true), ("Previous", false)] {
                ui.menu_button(name, |ui| {
                    if ui.button("Timeline Page").clicked() {
                        self.page_step(forward);
                        ui.close();
                    }
                });
            }
            ui.separator();
        }
        let mode = self.project().map(|p| p.settings.render_cache);
        ui.add_enabled_ui(mode.is_some(), |ui| self.render_cache_menus(ui, mode));
        if ui.button("Manage Render Cache…").clicked() {
            let ctx = ui.ctx().clone();
            self.open_cache_manager(&ctx);
            ui.close();
        }
    }

    fn render_cache_menus(&mut self, ui: &mut egui::Ui, mode: Option<RenderCache>) {
        ui.menu_button("Render Cache", |ui| {
            for m in [RenderCache::Off, RenderCache::Smart, RenderCache::User] {
                if ui.selectable_label(mode == Some(m), m.title()).clicked() {
                    if mode != Some(m) {
                        self.send("project.set", json!({ "render_cache": m }));
                    }
                    ui.close();
                }
            }
        });
        ui.menu_button("Delete Render Cache", |ui| {
            for (label, what) in [("All", "all"), ("Unused", "unused")] {
                if ui.button(label).clicked() {
                    self.send("cache.delete", json!({ "what": what }));
                    ui.close();
                }
            }
            let clips = self.snap.selection.clips.clone();
            if ui
                .add_enabled(!clips.is_empty(), egui::Button::new("Selected Clips"))
                .clicked()
            {
                self.send("cache.delete", json!({ "what": "clips", "clips": clips }));
                ui.close();
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        profiling::function_scope!();
        use Status as S;
        let decoding = decoding(&self.snap.active().hwdec);
        let open = self.project().is_some();
        let left: Vec<Status> = match open {
            true => vec![S::Pages, S::Modes],
            false => Vec::new(),
        };
        let right: Vec<Status> = [
            open.then_some(S::Format),
            open.then_some(S::Edited),
            decoding.is_some().then_some(S::Decoding),
            self.snap.socket.is_some().then_some(S::Pid),
            Some(S::Version),
        ]
        .into_iter()
        .flatten()
        .collect();
        let row = super::row::Row {
            left: &left,
            fill: Some((S::Notices, egui::Align::Min)),
            right: &right,
            leaving: &[
                S::Pid,
                S::Decoding,
                S::Format,
                S::Edited,
                S::Modes,
                S::Version,
            ],
            group: |s| s as u8,
        };
        let dim = |text: String| RichText::new(text).color(theme::colors().text_dim);
        ui.horizontal(|ui| {
            self.fit_row(ui, row, |ws, ui, s| match s {
                S::Pages => {
                    ui.horizontal(|ui| {
                        for (page, text) in [
                            (Page::Cut, "Cut"),
                            (Page::Edit, "Edit"),
                            (Page::Effects, "Effects"),
                            (Page::Color, "Color"),
                            (Page::Audio, "Audio"),
                            (Page::Export, "Export"),
                        ] {
                            let on = ws.effects_page.page == page;
                            if ui.selectable_label(on, text).clicked() && !on {
                                ws.send("gui.page", json!({ "page": page }));
                            }
                        }
                    })
                    .response
                }
                S::Modes => ws.status_modes(ui),
                S::Notices => ui.scope(|ui| ws.notices(ui)).response,
                S::Format => {
                    let p = ws.project().expect("open");
                    ui.label(dim(format!(
                        "{}×{}, {} fps",
                        p.width(),
                        p.height(),
                        p.fps().decimal()
                    )))
                }
                S::Edited => {
                    let p = ws.project().expect("open");
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as u64);
                    match (p.edited.and_then(local_time), local_time(now)) {
                        (Some(edited), Some(today)) => ui.label(dim(edited_text(&edited, &today))),
                        _ => ui.label(dim(format!("revision {}", p.rev))),
                    }
                }
                S::Decoding => ui.label(dim(decoding.clone().expect("decoding"))),
                S::Pid => ui.label(dim(format!("pid {}", ws.snap.pid))),
                S::Version => ui.label(dim(ws.version())),
            });
        });
    }

    fn version(&self) -> String {
        format!(
            "vidcut {} · FFmpeg {}",
            bridge::ask().build(),
            bridge::ask().ffmpeg_release()
        )
    }

    fn start_screen(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.25);
            ui.label(RichText::new("vidcut").size(36.0).strong());
            ui.label(RichText::new("a scriptable video editor").color(theme::colors().text_dim));
            ui.add_space(24.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 260.0).max(0.0) / 2.0);
                if ui.button("New Project…").clicked() {
                    self.open_new_project();
                }
                if ui.button("Open Project…").clicked() {
                    self.pick_project(ui.ctx(), None);
                }
            });
            if !self.recent.is_empty() {
                ui.add_space(24.0);
                ui.label(RichText::new("Recent").color(theme::colors().text_dim));
                for p in self.recent.clone() {
                    if ui.link(p.display().to_string()).clicked() {
                        self.send("project.open", json!({ "path": p }));
                    }
                }
            }
        });
    }

    pub(super) fn pick_project(&self, ctx: &egui::Context, new: Option<Value>) {
        use super::folders::Kind;
        let (live, dialogs, folders) = (
            self.live.clone(),
            self.dialogs.clone(),
            self.folders.clone(),
        );
        let (found, ctx) = (self.project_ui.found.clone(), ctx.clone());
        let folder = folders
            .get(Kind::Projects)
            .or_else(|| self.project_folder())
            .or_else(|| {
                self.recent
                    .first()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
            })
            .unwrap_or_default();
        let _ = vidcut_project::threads::spawn(
            "vidcut-project-dialog",
            vidcut_project::threads::Work::Interactive,
            move || {
                let path = if new.is_some() {
                    dialogs.save_file("New Project", &folder, "untitled.vidcut", &["vidcut"])
                } else {
                    dialogs.pick_file("Open Project", &folder, &["vidcut", "otio", "otioz"])
                };
                if let Some(path) = path.as_ref().filter(|p| {
                    new.is_none() && vidcut_project::lookup::timelines::is_timeline_file(p)
                }) {
                    folders.remember(Kind::Projects, path);
                    let file = super::project::OtioFile::read(path.clone());
                    *found.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
                    ctx.request_repaint();
                } else if let Some(mut path) = path {
                    let mut params = json!({ "path": path });
                    if let Some(format) = new {
                        let force = path.extension().is_some();
                        if path.extension().is_none() {
                            path.set_extension("vidcut");
                        }
                        params = json!({ "path": path, "create": true, "force": force });
                        if let (Some(p), Some(f)) = (params.as_object_mut(), format.as_object()) {
                            p.extend(f.clone());
                        }
                    }
                    folders.remember(Kind::Projects, &path);
                    live.request("project.open", params);
                }
            },
        );
    }

    pub fn asking(&self) -> bool {
        self.import.asking()
            || self.export.asking(&self.snap.jobs)
            || self.removing.is_some()
            || self.key_editor.asking()
            || self.sync_clips.open
            || self.preferences.capturing()
            || self.select_tool_open()
            || self.effects_search_open()
            || self.layout_save.is_some()
            || self.registers_dialog.is_some()
            || self.palette.open
            || self
                .mixer
                .bus_format
                .as_ref()
                .is_some_and(super::bus_format::BusFormat::asking)
    }

    fn take_timecode_paste(&mut self, ctx: &egui::Context) {
        if self.paste_timecode == PasteWatch::Off {
            return;
        }
        let mut text = None;
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Paste(s) => {
                    text = Some(s.clone());
                    false
                }
                _ => true,
            });
        });
        if let Some(text) = text {
            self.paste_timecode = PasteWatch::Off;
            let text = text.trim();
            if !text.is_empty() {
                self.send("viewer.set", json!({ "paste": text }));
            }
            return;
        }
        self.paste_timecode = match self.paste_timecode {
            PasteWatch::Wait => PasteWatch::Miss,
            PasteWatch::Miss | PasteWatch::Off => PasteWatch::Off,
        };
    }

    fn undo_keys(&mut self, fired: &Fired) {
        if fired.pressed(Action::Undo) {
            match &mut self.timeline.silence {
                Some(d) => d.undo(),
                None => self.send("history.undo", json!({})),
            }
        }
        if fired.pressed(Action::Redo) {
            match &mut self.timeline.silence {
                Some(d) => d.redo(),
                None => self.send("history.redo", json!({})),
            }
        }
    }

    fn cancel_shuttle_ramp(&mut self) {
        if let Some(prior) = self.shuttle.cancel_ramp() {
            match prior == 0.0 {
                true => self.send("player.pause", json!({})),
                false => self.send("player.play", json!({ "speed": prior, "smooth": true })),
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        profiling::function_scope!();
        super::dialog::take_forwarded_keys(ctx);
        self.key_focus(ctx);
        if vidcut_project::debug() {
            ctx.input(|i| {
                for e in &i.events {
                    if let egui::Event::Key {
                        key,
                        physical_key,
                        pressed: true,
                        modifiers,
                        ..
                    } = e
                    {
                        eprintln!("[keys] {key:?} (physical {physical_key:?}) {modifiers:?}");
                    }
                }
            });
        }
        if !ctx.input(|i| i.focused) {
            self.cancel_shuttle_ramp();
        }
        if self.capture_key(ctx) {
            self.cancel_shuttle_ramp();
            return;
        }
        let bindings = self.snap.bindings.clone();
        let allow_plain = !ctx.egui_wants_keyboard_input();
        if self.palette.open
            && ctx.input_mut(|i| {
                super::shortcuts::take_struck(&bindings, i, Action::CommandPalette, allow_plain)
            })
        {
            self.close_palette();
            return;
        }
        self.take_timecode_paste(ctx);
        if !ctx.input(|i| i.focused) {
            self.release_tool_holds();
        }
        if ctx.egui_wants_keyboard_input() {
            self.cancel_shuttle_ramp();
            self.release_tool_holds();
            return;
        }
        if self.transcription.over {
            self.transcription.take_keys(ctx, &bindings);
        }
        self.sync_clips_keys(ctx);
        self.registers_keys(ctx);
        if self.asking() {
            self.cancel_shuttle_ramp();
            self.release_tool_holds();
            if !self.palette.open {
                ctx.input_mut(|i| {
                    i.events.retain(|e| match e {
                        egui::Event::Key {
                            key: Key::Escape,
                            pressed: true,
                            modifiers,
                            ..
                        } => !modifiers.any(),
                        egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_) => false,
                        _ => true,
                    });
                });
            }
            return;
        }
        if ctx.input_mut(|i| {
            super::shortcuts::take_struck(&bindings, i, Action::CommandPalette, true)
        }) {
            self.open_palette(ctx);
            return;
        }
        if self.help.open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.help.open = false;
        }
        self.history_keys(ctx);
        self.sync_numbers(ctx);
        self.multi_numbers(ctx);
        self.color_keys(ctx);
        self.keyframe_keys(ctx);
        let input = ctx.input(|i| i.clone());
        let fired = Fired::of(&bindings, &input);
        for combo in super::shortcuts::conflicted(&bindings, Panel::App, &input) {
            let on: Vec<&str> = bindings
                .owners(Panel::App, combo)
                .iter()
                .map(|a| a.title())
                .collect();
            self.say(format!("{} is on {}", combo.shown(), on.join(" and ")));
        }
        self.dispatch_fired(ctx, &fired, &input);
    }

    pub(super) fn execute_action(&mut self, ctx: &egui::Context, action: Action) {
        let input = ctx.input(|i| i.clone());
        match action {
            Action::CommandPalette => {
                self.close_palette();
                return;
            }
            Action::Help => {
                self.help.open = !self.help.open;
                return;
            }
            Action::Preferences => {
                self.open_preferences(ctx);
                return;
            }
            _ => {}
        }
        if self.project().is_none() {
            return;
        }
        match action {
            Action::FullScreen => {
                self.send_frame(vidcut_commands::viewer_frame_after(
                    self.snap.viewer_frame,
                    vidcut_commands::ViewerFrameKey::FullScreen,
                ));
                return;
            }
            Action::EnhancedViewer => {
                self.send_frame(vidcut_commands::viewer_frame_after(
                    self.snap.viewer_frame,
                    vidcut_commands::ViewerFrameKey::Enhanced,
                ));
                return;
            }
            Action::LeaveFullScreen => {
                self.send_frame(vidcut_commands::ViewerFrame::Page);
                return;
            }
            _ => {}
        }
        match action.panel() {
            Panel::Color => {
                if self.effects_page.page == Page::Color {
                    self.grade_keys_struck(&[action]);
                }
            }
            Panel::Keyframes => self.keyframe_actions(&[action]),
            Panel::Effects => {
                if self.effects_page.page == Page::Effects {
                    let empty = Fired::empty();
                    let one = Fired::single(action);
                    self.effects_fired(ctx, &empty, &one, &input);
                }
            }
            Panel::Transcription => {
                if self.transcription.open {
                    self.transcription.trigger_select_sentence();
                }
            }
            Panel::App => {
                let single = Fired::single(action);
                if self.effects_page.page == Page::Effects {
                    let empty = Fired::empty();
                    self.effects_fired(ctx, &single, &empty, &input);
                    self.undo_keys(&single);
                } else {
                    self.dispatch_fired(ctx, &single, &input);
                }
            }
        }
    }

    fn dispatch_fired(&mut self, ctx: &egui::Context, fired: &Fired, input: &egui::InputState) {
        let bindings = self.snap.bindings.clone();
        if fired.pressed(Action::Help) {
            self.help.open = !self.help.open;
        }
        if fired.pressed(Action::Preferences) {
            self.open_preferences(ctx);
        }
        if self.snap.project.is_none() {
            return;
        }
        if self.effects_page.page == Page::Effects {
            self.effects_keys(ctx, fired, input);
            self.undo_keys(fired);
            return;
        }
        if fired.struck(Action::EffectsSearch) {
            self.open_effects_search();
        }
        let viewer = self.snap.viewer;
        let id = PlayerId::of(viewer);
        let player = self.snap.player(id).clone();
        let fps = self.snap.viewer_fps().as_f64().round().max(1.0) as i64;
        self.timeline_keys(fired);
        if fired.struck(Action::AddKeyframe) {
            self.key_cmd(super::keyframe_editor::KeyCmd::Add);
        }
        if fired.struck(Action::DeleteKeyframe) {
            self.key_cmd(super::keyframe_editor::KeyCmd::Delete);
        }

        for (action, how) in [(Action::Copy, Clipping::Copy), (Action::Cut, Clipping::Cut)] {
            let cut = how == Clipping::Cut;
            if !fired.pressed(action) || self.copy_line_keys(cut) || self.copy_automation(cut) {
                continue;
            }
            self.clip_selection(ctx, how);
        }
        if fired.pressed(Action::Paste)
            && !self.paste_line_keys()
            && self.snap.key_clipboard == 0
            && !self.paste_automation()
        {
            self.paste_clips(false);
        }
        if self.effects_page.page == Page::Edit {
            if fired.pressed(Action::RippleCut) {
                self.clip_selection(ctx, Clipping::RippleCut);
            }
            if fired.pressed(Action::PasteInsert) {
                self.paste_clips(true);
            }
            if fired.pressed(Action::MatchFrame) {
                self.send("viewer.match_frame", json!({}));
            }
            if fired.pressed(Action::SwapTimelineSource)
                && self.snap.loaded_source_timeline().is_some()
            {
                self.send("viewer.swap", json!({}));
            }
        }
        self.multicam_keys(fired);
        self.register_and_pin_keys(fired);

        let dynamic = self.timeline.dynamic.is_some();
        let trimming = dynamic && self.dynamic_target().is_some();
        if dynamic {
            self.dynamic_keys(fired);
        }
        if fired.pressed(Action::PlayOrStop) && !dynamic {
            self.send("player.toggle", json!({}));
        }
        if fired.pressed(Action::AudioScrubbing) {
            self.send("player.audio_scrubbing", json!({}));
        }
        if fired.pressed(Action::Loop) {
            self.send("player.loop", json!({}));
        }
        if fired.struck(Action::Stop) && !trimming {
            self.send("player.pause", json!({}));
        }
        let shuttle_ramp = !trimming && self.snap.shuttle_ramp;
        let shuttle_speed = if trimming {
            self.timeline
                .dynamic
                .as_ref()
                .map_or(0.0, super::timeline::tools::Dynamic::speed)
        } else {
            player.speed
        };
        let shuttle_step = self.snap.shuttle_step;
        for jkl in self.shuttle.input_with(
            fired,
            &bindings,
            input,
            shuttle_ramp,
            shuttle_speed,
            shuttle_step,
        ) {
            if trimming {
                self.dynamic_jkl(jkl, input.time);
                continue;
            }
            match jkl {
                Jkl::Play(dir) => {
                    let speed = crate::timeline::tools::faster(player.speed, dir, shuttle_step);
                    self.send("player.play", json!({ "speed": speed }));
                }
                Jkl::Ramp(speed) => {
                    self.send("player.play", json!({ "speed": speed, "smooth": true }));
                }
                Jkl::Step(dir) => self.send("player.step", json!({ "frames": dir as i64 })),
                Jkl::Slow(speed) => self.send("player.play", json!({ "speed": speed })),
                Jkl::Stop => self.send("player.pause", json!({})),
            }
        }
        if let Some(wait) = self.shuttle.due(input.time) {
            super::timeline::repaint_in(ctx, std::time::Duration::from_secs_f64(wait));
        }
        for (action, frames) in [
            (Action::FrameBack, -1),
            (Action::FrameForward, 1),
            (Action::SecondBack, -fps),
            (Action::SecondForward, fps),
        ] {
            if fired.pressed(action) {
                self.send("player.step", json!({ "frames": frames }));
            }
        }
        if fired.pressed(Action::TimelineStart) {
            self.seek(id, 0, false);
        }
        if fired.pressed(Action::TimelineEnd) {
            self.seek(id, player.frames, false);
        }
        let hop = [
            (Action::PreviousCut, true, false),
            (Action::NextCut, false, false),
            (Action::PreviousMarker, true, true),
            (Action::NextMarker, false, true),
        ]
        .into_iter()
        .find(|(action, ..)| fired.pressed(*action));
        if let Some((_, up, markers)) = hop {
            let dynamic_track = self
                .timeline
                .lead_edit()
                .filter(|_| dynamic)
                .map(|e| e.track);
            let (id, player) = match dynamic_track {
                Some(_) => (
                    PlayerId::Timeline,
                    self.snap.player(PlayerId::Timeline).clone(),
                ),
                None => (id, player.clone()),
            };
            let points = match (markers, dynamic_track) {
                (true, _) => self.marker_points(id),
                (false, Some(t)) => self.track_edit_points(&t.id()),
                (false, None) => self.edit_points(id),
            };
            let at = match id {
                PlayerId::Timeline => self.drawn_playhead(),
                PlayerId::Source => player.position,
            };
            let target = if up {
                points.iter().rev().find(|&&f| f < at)
            } else {
                points.iter().find(|&&f| f > at)
            };
            if let Some(&f) = target {
                self.seek(id, f, false);
                if dynamic && !markers {
                    self.dynamic_commit();
                    let (side, track) = self.timeline.lead_edit().map_or(
                        (crate::timeline::Side::Both, crate::timeline::TrackRef::MAIN),
                        |e| (e.side, e.track),
                    );
                    let at = if side == crate::timeline::Side::Audio {
                        self.project()
                            .and_then(|p| {
                                let t = p.track(&track.id())?;
                                Some(crate::timeline::audio_at_cut(p, t, f))
                            })
                            .unwrap_or(f)
                    } else {
                        f
                    };
                    self.timeline
                        .set_edit(Some(crate::timeline::EditSel { at, side, track }));
                } else if !markers
                    && id == PlayerId::Timeline
                    && self.effects_page.page == Page::Edit
                    && self.timeline.lead_edit().is_some()
                    && let Some(e) = self
                        .shown_project()
                        .and_then(|p| crate::timeline::edit_at_on(&p, f, true))
                {
                    self.timeline.set_edit(Some(e));
                }
            }
        }
        let gap_hop = [(Action::PreviousGap, true), (Action::NextGap, false)]
            .into_iter()
            .find(|(action, _)| fired.pressed(*action));
        if let Some((_, prev)) = gap_hop
            && id == PlayerId::Timeline
            && self.effects_page.page != Page::Export
            && !self.active_tab_empty()
            && let Some(p) = self.shown_project()
        {
            let auto_select = self.effects_page.page == Page::Edit;
            let gaps = lookup::gaps_on(&p, auto_select);
            let at = self.drawn_playhead();
            let target = if prev {
                gaps.iter().rev().find(|&&(a, _)| a < at)
            } else {
                gaps.iter().find(|&&(a, _)| a > at)
            };
            if let Some(&(a, _)) = target {
                self.seek(PlayerId::Timeline, a, false);
            }
        }
        if fired.pressed(Action::TimelineOrSource)
            && !matches!(self.effects_page.page, Page::Export | Page::Audio)
        {
            let mode = if viewer == ViewerMode::Timeline {
                self.snap.last_source
            } else {
                ViewerMode::Timeline
            };
            self.send("viewer.set", json!({ "mode": mode }));
        }
        if fired.pressed(Action::SourceTimeline) && self.effects_page.page == Page::Edit {
            self.toggle_source_timeline_view();
        }

        for (is_in, mark, go) in [
            (true, Action::MarkIn, Action::GoToIn),
            (false, Action::MarkOut, Action::GoToOut),
        ] {
            if fired.pressed(mark) {
                self.mark(is_in);
            }
            if fired.pressed(go) {
                self.go_to_mark(is_in);
            }
        }
        if self.timeline.silence.is_none() && fired.pressed(Action::MarkClip) {
            self.mark_clip();
        }
        if fired.pressed(Action::ClearMarks) {
            self.clear_marks();
        }
        for (part, is_in, action) in [
            (MarkPart::Video, true, Action::MarkVideoIn),
            (MarkPart::Video, false, Action::MarkVideoOut),
            (MarkPart::Audio, true, Action::MarkAudioIn),
            (MarkPart::Audio, false, Action::MarkAudioOut),
        ] {
            if fired.pressed(action) {
                self.mark_split(part, is_in);
            }
        }
        for (part, action) in [
            (MarkPart::Video, Action::ClearVideoMarks),
            (MarkPart::Audio, Action::ClearAudioMarks),
        ] {
            if fired.pressed(action) {
                self.clear_split(part);
            }
        }

        let edit_page = self.effects_page.page == Page::Edit;
        if edit_page && fired.pressed(Action::FitToFill) {
            self.edit_function("edit.fit_to_fill");
        }
        if edit_page && fired.pressed(Action::ReplaceClip) {
            self.replace_clip();
        }
        for (action, method) in [
            (
                Action::SmartInsert,
                match edit_page {
                    true => "edit.insert",
                    false => "edit.smart_insert",
                },
            ),
            (Action::Overwrite, "edit.overwrite"),
            (Action::RippleOverwrite, "edit.ripple_overwrite"),
            (Action::PlaceOnTop, "edit.place_on_top"),
            (Action::Append, "edit.append"),
        ] {
            if fired.pressed(action) {
                self.edit_function(method);
            }
        }
        if fired.pressed(Action::CloseUp) && !self.active_tab_empty() {
            self.close_up();
        }
        if fired.pressed(Action::Dissolve) && !self.active_tab_empty() {
            self.send("edit.dissolve", self.dissolve_target());
        }
        if self.effects_page.page == Page::Edit && self.timeline.drag.is_none() {
            for (action, tool) in [
                (Action::SelectionTool, EditTool::Selection),
                (Action::TrimTool, EditTool::Trim),
                (Action::BladeTool, EditTool::Blade),
            ] {
                if fired.struck(action) {
                    if super::shortcuts::held_with_extras(&bindings, input, action) {
                        let was = self
                            .timeline
                            .tool_hold
                            .map_or(self.timeline.tool, |h| h.was);
                        self.timeline.tool_hold = Some(super::timeline::ToolHold {
                            action,
                            was,
                            pressed: std::time::Instant::now(),
                            acted: false,
                        });
                    } else {
                        self.timeline.tool_hold = None;
                    }
                    self.timeline.tool = tool;
                }
            }
        }
        if let Some(mut hold) = self.timeline.tool_hold {
            hold.acted = hold.acted || self.timeline.drag.is_some();
            if input.key_pressed(Key::Escape) {
                self.timeline.tool = hold.was;
                self.timeline.tool_hold = None;
            } else if super::shortcuts::held_with_extras(&bindings, input, hold.action) {
                self.timeline.tool_hold = Some(hold);
            } else {
                if hold.should_revert(std::time::Instant::now()) {
                    self.timeline.tool = hold.was;
                }
                self.timeline.tool_hold = None;
            }
        }
        if fired.struck(Action::ChangeSpeed) && !self.active_tab_empty() {
            if super::shortcuts::held_with_extras(&bindings, input, Action::ChangeSpeed) {
                self.timeline.rate_stretch_hold = Some((std::time::Instant::now(), false));
            } else if !self.snap.selection.clips.is_empty() {
                self.trigger_change_speed();
            }
        }
        if let Some((pressed, mut acted)) = self.timeline.rate_stretch_hold {
            acted = acted
                || matches!(
                    self.timeline.drag.as_ref().map(|d| &d.drag.gesture),
                    Some(super::timeline::gesture::Gesture::RateStretch { .. })
                );
            if input.key_pressed(Key::Escape) {
                self.timeline.rate_stretch_hold = None;
            } else if super::shortcuts::held_with_extras(&bindings, input, Action::ChangeSpeed) {
                self.timeline.rate_stretch_hold = Some((pressed, acted));
            } else {
                self.timeline.rate_stretch_hold = None;
                if !acted
                    && pressed.elapsed() < super::timeline::ToolHold::THRESHOLD
                    && !self.snap.selection.clips.is_empty()
                {
                    self.trigger_change_speed();
                }
            }
        }
        let transform = (self.effects_page.page != Page::Cut)
            .then_some((Action::Transform, PictureTool::Transform));
        for (action, tool) in transform.into_iter().chain([
            (Action::Crop, PictureTool::Crop),
            (Action::DynamicZoom, PictureTool::DynamicZoom),
        ]) {
            if fired.pressed(action) {
                self.picture_tool(tool);
            }
        }
        if fired.pressed(Action::ViewerOverlay) {
            self.viewer_overlay(None);
        }
        if fired.pressed(Action::Automation) {
            self.toggle_automation();
        }
        if fired.pressed(Action::Split) && !self.active_tab_empty() {
            self.split_at_playhead();
        }
        if fired.pressed(Action::CreateSubclip) {
            self.open_new_subclip();
        }
        if fired.pressed(Action::EditSubtitle)
            && let [cue] = &self.snap.selection.cues[..]
        {
            let cue = cue.clone();
            self.open_cue(&cue);
        }
        let lift = fired.pressed(Action::Lift);
        let gap = fired.pressed(Action::DeleteSelected);
        if fired.pressed(Action::Delete) || gap || lift {
            if self.pool_takes_keys() {
                let selected = self.snap.selection.media.clone();
                self.removing = (!selected.is_empty()).then_some(selected);
            } else if self.source_timeline_focused() || self.active_tab_empty() {
            } else if !self.delete_automation_points(!gap && !lift) && !self.delete_keys() {
                self.delete_key(lift, gap);
            }
        }
        self.undo_keys(fired);
        if fired.pressed(Action::Import) {
            self.import_media();
        }
        if fired.pressed(Action::NewBin) {
            self.new_bin();
        }
        if fired.pressed(Action::NewTimeline) {
            self.open_new_timeline();
        }
        let delete_marker = fired.pressed(Action::DeleteMarker);
        if (delete_marker || fired.pressed(Action::AddMarker))
            && let Some((markers, at, media)) = self.viewer_markers()
            && (media.is_some() || !self.active_tab_empty())
        {
            let existing = markers.iter().find(|k| k.at == at).map(|k| k.id.clone());
            let mut add = json!({ "at": at });
            if let Some(media) = media {
                add["media"] = json!(media);
            }
            match (delete_marker, existing, self.project_shared()) {
                (true, Some(id), _) => self.send("markers.remove", json!({ "marker": id })),
                (true, None, _) => {}
                (false, Some(id), Some(p)) => self.open_marker(id, &p),
                (false, _, _) => self.send("markers.add", add),
            }
        }
        self.flag_keys(fired);
        if fired.pressed(Action::Ducking)
            && let Some(track) = self.project().and_then(|p| {
                let id = self.snap.selection.clips.first()?;
                p.find_clip(id).map(|(t, _)| p.tracks.at(t).id.clone())
            })
        {
            self.toggle_duck(&track);
        }
        if fired.pressed(Action::BusAssign) {
            let _ = self.open_bus_assign();
        }
        if fired.pressed(Action::PictureOff) && !self.snap.selection.clips.is_empty() {
            let enabled = self
                .project()
                .and_then(|p| p.clip(&self.snap.selection.clips[0]))
                .is_none_or(|c| c.enabled);
            self.send(
                "clip.set",
                json!({ "clips": self.snap.selection.clips, "enabled": !enabled }),
            );
        }
        for (action, fade) in [
            (Action::FadeInToPlayhead, "in"),
            (Action::FadeOutToPlayhead, "out"),
        ] {
            if fired.pressed(action) && !self.snap.selection.clips.is_empty() {
                self.send(
                    "clip.fade_to_playhead",
                    json!({ "clips": self.snap.selection.clips, "fade": fade }),
                );
            }
        }
        for (_, action, by) in LEVELS {
            if fired.pressed(action) && !self.snap.selection.clips.is_empty() {
                self.send(
                    "clip.set",
                    json!({ "clips": self.snap.selection.clips, "gain_by": by }),
                );
            }
        }
        if fired.pressed(Action::VoiceIsolation) {
            let clips = self.snap.selection.clips.clone();
            let current = self
                .project()
                .and_then(|p| clips.iter().find_map(|id| super::isolation::heard(p, id)));
            if let Some(current) = current {
                self.isolate(
                    super::isolation::Isolate::Clips(clips.to_vec()),
                    super::isolation::Change::Switch(current.is_none()),
                );
            }
        }
        let all = fired.pressed(Action::SelectAll);
        let nothing = fired.pressed(Action::SelectNothing);
        let taken = (all || nothing)
            && (self.select_editor_keys(all)
                || (!self.pool_takes_keys() && self.select_automation(all)));
        let (all, nothing) = match taken {
            true => (false, false),
            false => (all, nothing),
        };
        if (all || nothing) && self.pool_takes_keys() {
            let media: Vec<String> = match self.project() {
                Some(p) if all => super::pool::shown_media(p, &self.snap.pool, &self.search)
                    .iter()
                    .map(|m| m.id.clone())
                    .collect(),
                _ => Vec::new(),
            };
            self.send("selection.set", json!({ "media": media }));
        } else if all || nothing {
            let (clips, cues): (Vec<String>, Vec<String>) = match self.project() {
                Some(p) if all => (
                    p.tracks.low_clips().map(|c| c.id.clone()).collect(),
                    p.subtitles
                        .iter()
                        .flat_map(|t| &t.cues)
                        .map(|c| c.id.clone())
                        .collect(),
                ),
                _ => (Vec::new(), Vec::new()),
            };
            self.send(
                "selection.set",
                json!({ "clips": clips, "cues": cues, "ranges": [] }),
            );
        }
        if fired.pressed(Action::SelectAtPlayhead) {
            let at = self.snap.timeline.position;
            let clips: Vec<String> = self
                .project()
                .map(|p| {
                    p.tracks
                        .iter()
                        .filter_map(|t| t.clip_at(at).map(|i| t.clips[i].id.clone()))
                        .collect()
                })
                .unwrap_or_default();
            self.send("selection.set", json!({ "clips": clips }));
        }
        if fired.pressed(Action::SelectClipAtPlayhead) {
            let at = self.snap.timeline.position;
            let clip = self.project().and_then(|p| {
                p.tracks
                    .iter()
                    .find_map(|t| t.clip_at(at).map(|i| t.clips[i].id.clone()))
            });
            let clips: Vec<String> = clip.into_iter().collect();
            self.send("selection.set", json!({ "clips": clips }));
        }
        let steps = [
            (Action::SelectPrevious, Toward::Previous),
            (Action::SelectNext, Toward::Next),
            (Action::SelectAbove, Toward::Above),
            (Action::SelectBelow, Toward::Below),
        ];
        for (action, toward) in steps {
            if !fired.pressed(action) {
                continue;
            }
            let at = self.snap.timeline.position;
            let picked = &self.snap.selection.clips;
            let linked = self.linked_selection();
            let across = self.effects_page.page != Page::Cut;
            let clip = self.project().and_then(|p| {
                let chosen = match linked {
                    true => lookup::linked::with_ties(p, picked),
                    false => picked.to_vec(),
                };
                clip_beside(p, &chosen, at, toward, across, linked)
            });
            if let Some(clip) = clip {
                self.send("selection.set", json!({ "clips": [clip], "cues": [] }));
            }
        }

        let typed = [
            (Action::GoToTimecode, None),
            (Action::JumpForward, Some(1)),
            (Action::JumpBack, Some(-1)),
        ]
        .into_iter()
        .find(|(action, _)| fired.pressed(*action));
        if let Some((_, sign)) = typed {
            self.timecode = Some(TimecodeEntry {
                sign,
                text: String::new(),
                focus: true,
            });
        }
    }

    fn track_edit_points(&mut self, track: &str) -> Vec<i64> {
        self.shown_project()
            .and_then(|p| {
                p.track(track).map(|t| {
                    let mut v = t.edit_points();
                    v.push(t.end());
                    v.dedup();
                    v
                })
            })
            .unwrap_or_default()
    }

    fn edit_points(&mut self, id: PlayerId) -> Vec<i64> {
        let auto_select = self.effects_page.page == Page::Edit;
        match id {
            PlayerId::Timeline => self
                .shown_project()
                .map(|p| crate::timeline::edit_points_on(&p, auto_select))
                .unwrap_or_default(),
            PlayerId::Source => match self.snap.viewer {
                ViewerMode::SourceTape => {
                    let mut v: Vec<i64> = self.snap.tape.iter().map(|e| e.start).collect();
                    if let Some((a, b)) = self.crossing_span() {
                        v.extend([a, b]);
                    }
                    v.sort_unstable();
                    v.dedup();
                    v
                }
                ViewerMode::MultiSource => {
                    let mut v = vec![0, self.snap.source.frames];
                    v.extend(self.snap.multi_marks.mark_in);
                    v.extend(self.snap.multi_marks.mark_out);
                    v.sort_unstable();
                    v
                }
                _ => {
                    let mut v = vec![0, self.snap.source.frames];
                    if let Some(marks) = self.snap.viewer_marks() {
                        v.extend(marks.mark_in);
                        v.extend(marks.mark_out);
                    } else if let Some((m, _)) = self.snap.source_at()
                        && let Some(media) = self.project().and_then(|p| p.media(m))
                    {
                        v.extend(media.marks.mark_in);
                        v.extend(media.marks.mark_out);
                    }
                    v.sort_unstable();
                    v
                }
            },
        }
    }

    fn viewer_markers(&self) -> Option<(&[Marker], i64, Option<&str>)> {
        let p = self.project()?;
        if self.snap.viewer == ViewerMode::SourceClip
            && let Some((media, at)) = self.snap.source_at()
        {
            let m = p.media(media)?;
            return Some((&m.markers, at, Some(&m.id)));
        }
        Some((&p.markers, self.snap.timeline.position, None))
    }

    fn marker_points(&self, player: PlayerId) -> Vec<i64> {
        let markers = match player {
            PlayerId::Source => self.viewer_markers().map(|v| v.0),
            PlayerId::Timeline => self.project().map(|p| p.markers.as_slice()),
        };
        markers.into_iter().flatten().map(|k| k.at).collect()
    }

    fn timeline_frames(&self, id: &str) -> i64 {
        self.project()
            .and_then(|p| p.sheets().find(|(t, _)| t.id == id).map(|(_, s)| s.end()))
            .unwrap_or(0)
    }

    pub(super) fn mark_clip(&self) {
        if self.effects_page.page == Page::Export {
            return;
        }
        if let Some(PoolHover::Timeline(id, f)) = &self.hover {
            let auto_select = self.effects_page.page == Page::Edit;
            self.send(
                "marks.clip",
                json!({ "timeline": id, "at": f, "auto_select": auto_select }),
            );
            return;
        }
        if self.hover.is_none() && self.snap.viewer == ViewerMode::SourceTape {
            return;
        }
        if self.hover.is_none()
            && let Some(t) = self.snap.open_source_timeline()
        {
            let auto_select = self.effects_page.page == Page::Edit;
            self.send(
                "marks.clip",
                json!({
                    "timeline": t.id,
                    "at": self.snap.source.position,
                    "auto_select": auto_select,
                }),
            );
            return;
        }
        if self.hover.is_none() && self.snap.viewer_marks().is_some() {
            let frames = self.snap.source.frames;
            if frames > 0 {
                self.set_viewer_marks(json!({ "in": 0, "out": frames }));
            }
            return;
        }
        let (media, frame) = self.mark_target();
        match media {
            Some(m) => {
                let frames = self.clip_frames(&m);
                if frames > 0 {
                    self.send(
                        "media.marks.set",
                        json!({ "media": m, "in": 0, "out": frames }),
                    );
                }
            }
            None if self.active_tab_empty() => {}
            None => {
                let auto_select = self.effects_page.page == Page::Edit;
                let Some(p) = self.project() else { return };
                if lookup::mark_clip_span(p, frame, auto_select).is_none() {
                    return;
                }
                let params = json!({ "at": frame, "auto_select": auto_select });
                if matches!(self.effects_page.page, Page::Cut | Page::Edit)
                    && self.render_mode() != vidcut_project::model::RenderRange::InOut
                {
                    let commands = json!([
                        { "method": "marks.clip", "params": params },
                        { "method": "timeline.set", "params": { "render": vidcut_project::model::RenderRange::InOut } },
                    ]);
                    self.send("apply", json!({ "commands": commands }));
                } else {
                    self.send("marks.clip", params);
                }
            }
        }
    }

    pub(super) fn mark(&self, is_in: bool) {
        if self.effects_page.page == Page::Export {
            self.export_mark(is_in);
            return;
        }
        if let Some(PoolHover::Timeline(id, f)) = &self.hover {
            let frames = self.timeline_frames(id);
            if frames > 0 {
                let key = if is_in { "in" } else { "out" };
                let value = if is_in { *f } else { f + 1 };
                self.send(
                    "media.marks.set",
                    json!({ "timeline": id, key: value.clamp(0, frames) }),
                );
            }
            return;
        }
        if self.hover.is_none() && self.snap.viewer == ViewerMode::SourceTape {
            let order = self.tape_order();
            if order.is_empty() {
                return;
            }
            let frame = self.snap.source.position;
            let value = if is_in { frame } else { frame + 1 };
            let key = if is_in { "in" } else { "out" };
            self.send("tape.marks.set", json!({ key: value, "order": order }));
            return;
        }
        if self.hover.is_none() && self.snap.viewer_marks().is_some() {
            let frame = self.snap.source.position;
            let (key, value) = if is_in {
                ("in", frame)
            } else {
                ("out", frame + 1)
            };
            self.set_viewer_marks(json!({ key: value }));
            return;
        }
        let (media, frame) = self.mark_target();
        let key = if is_in { "in" } else { "out" };
        let value = if is_in { frame } else { frame + 1 };
        match media {
            Some(m) => {
                let frames = self.clip_frames(&m);
                self.send(
                    "media.marks.set",
                    json!({ "media": m, key: value.clamp(0, frames) }),
                );
            }
            None if self.active_tab_empty() => {}
            None if matches!(self.effects_page.page, Page::Cut | Page::Edit) => {
                self.mark_in_out(key, value)
            }
            None => self.send("marks.set", json!({ key: value })),
        }
    }

    fn mark_target(&self) -> (Option<String>, i64) {
        match (&self.hover, self.snap.source_at()) {
            (Some(PoolHover::Media(m, f)), _) => (Some(m.clone()), *f),
            (Some(PoolHover::Timeline(_, f)), _) => (None, *f),
            (None, Some((m, f))) => (Some(m.to_string()), f),
            (None, None) => (None, self.snap.timeline.position),
        }
    }

    fn splits_marks(&self) -> bool {
        self.effects_page.page == Page::Edit
            && self.snap.viewer != ViewerMode::SourceTape
            && self.snap.viewer_marks().is_none()
            && self.snap.open_timeline_clip().is_none()
    }

    pub(super) fn mark_split(&self, part: MarkPart, is_in: bool) {
        let (media, frame) = self.mark_target();
        self.mark_split_at(part, is_in, media, frame);
    }

    pub(super) fn mark_split_menu(&self, ui: &mut egui::Ui, media: Option<String>, frame: i64) {
        if !self.splits_marks() {
            return;
        }
        ui.menu_button("Mark Split", |ui| {
            for (part, is_in, action, label) in [
                (MarkPart::Video, true, Action::MarkVideoIn, "Mark Video In"),
                (
                    MarkPart::Video,
                    false,
                    Action::MarkVideoOut,
                    "Mark Video Out",
                ),
                (MarkPart::Audio, true, Action::MarkAudioIn, "Mark Audio In"),
                (
                    MarkPart::Audio,
                    false,
                    Action::MarkAudioOut,
                    "Mark Audio Out",
                ),
            ] {
                let key = self.snap.bindings.first(action).unwrap_or_default();
                if ui
                    .add(egui::Button::new(label).shortcut_text(key))
                    .clicked()
                {
                    self.mark_split_at(part, is_in, media.clone(), frame);
                    ui.close();
                }
            }
        });
    }

    fn mark_split_at(&self, part: MarkPart, is_in: bool, media: Option<String>, frame: i64) {
        if !self.splits_marks() {
            return;
        }
        let key = if is_in { "in" } else { "out" };
        let value = if is_in { frame } else { frame + 1 };
        match media {
            Some(m) => {
                let frames = self.clip_frames(&m);
                self.send(
                    "media.marks.set",
                    json!({ "media": m, "part": part, key: value.clamp(0, frames) }),
                );
            }
            None if self.active_tab_empty() => {}
            None => self.marks_set(json!({ "part": part, key: value })),
        }
    }

    pub(super) fn clear_split(&self, part: MarkPart) {
        if !self.splits_marks() {
            return;
        }
        match self.mark_target().0 {
            Some(media) => self.send("media.marks.clear", json!({ "media": media, "part": part })),
            None if self.active_tab_empty() => {}
            None => self.send("marks.clear", json!({ "part": part })),
        }
    }

    fn implied_frame(&self, is_in: bool, on_timeline: bool) -> Option<i64> {
        let p = self.project()?;
        let m = self.implied_media(p)?;
        let i = lookup::implied::reached(p, m, &m.marks)?;
        (i.is_in() == is_in && i.on_timeline() == on_timeline).then_some(i.frame())
    }

    fn go_to_mark(&self, is_in: bool) {
        if self.snap.viewer == ViewerMode::SourceTape
            && let Some((a, b)) = self.crossing_span()
        {
            self.seek(PlayerId::Source, if is_in { a } else { b - 1 }, false);
            return;
        }
        if let Some(marks) = self.snap.viewer_marks() {
            let mark = if is_in {
                marks.mark_in
            } else {
                marks.mark_out.map(|o| o - 1)
            };
            if let Some(f) = mark {
                self.seek(PlayerId::Source, f, false);
            }
            return;
        }
        match self.snap.source_at() {
            Some((media, _)) => {
                let Some(m) = self.project().and_then(|p| p.media(media)) else {
                    return;
                };
                let base = match self.snap.viewer {
                    ViewerMode::SourceTape | ViewerMode::MultiSource => self
                        .snap
                        .tape
                        .iter()
                        .find(|e| e.media == media)
                        .map_or(0, |e| e.start),
                    _ => 0,
                };
                let mark = if is_in {
                    m.marks.mark_in.or_else(|| self.implied_frame(true, false))
                } else {
                    (m.marks.mark_out.map(|o| o - 1)).or_else(|| self.implied_frame(false, false))
                };
                let tape = matches!(
                    self.snap.viewer,
                    ViewerMode::SourceTape | ViewerMode::MultiSource
                );
                if let (Some(f), Some(p)) = (mark, self.project()) {
                    let f = if tape { p.tape_frame(m, f) } else { f };
                    self.seek(PlayerId::Source, base + f, false);
                }
            }
            None => {
                let marks = self.project().map(|p| p.marks.clone()).unwrap_or_default();
                let mark = if is_in {
                    marks.mark_in.or_else(|| self.implied_frame(true, true))
                } else {
                    (marks.mark_out.map(|o| o - 1)).or_else(|| self.implied_frame(false, true))
                };
                if let Some(f) = mark {
                    self.seek(PlayerId::Timeline, f, false);
                }
            }
        }
    }

    pub(super) fn clear_marks(&self) {
        if self.effects_page.page == Page::Export {
            self.export_clear_marks();
            return;
        }
        match &self.hover {
            Some(PoolHover::Timeline(id, _)) => {
                self.send("media.marks.clear", json!({ "timeline": id }));
                return;
            }
            Some(PoolHover::Media(id, _)) => {
                self.send("media.marks.clear", json!({ "media": id }));
                return;
            }
            None => {}
        }
        if self.snap.viewer == ViewerMode::SourceTape {
            let media = self.snap.source_at().map(|(m, _)| m.to_string());
            self.send("tape.marks.clear", json!({ "media": media }));
            return;
        }
        if self.snap.open_timeline_clip().is_some() {
            return;
        }
        if self.snap.viewer_marks().is_some() {
            self.send("viewer.marks.clear", json!({}));
            return;
        }
        match self.snap.source_at() {
            Some((media, _)) => self.send("media.marks.clear", json!({ "media": media })),
            None if self.active_tab_empty() => {}
            None if matches!(self.effects_page.page, Page::Cut | Page::Edit) => {
                self.export_clear_marks()
            }
            None => self.send("marks.clear", json!({})),
        }
    }

    pub(super) fn delete_key(&mut self, lift: bool, gap: bool) {
        if self.delete_transition() {
            return;
        }
        let edit = self.effects_page.page == Page::Edit;
        if !self.snap.selection.ranges.is_empty() {
            let specs: Vec<String> = self
                .snap
                .selection
                .ranges
                .iter()
                .map(|r| format!("{}f..{}f", r.start, r.end))
                .collect();
            self.send(
                "edit.delete_ranges",
                json!({
                    "ranges": specs,
                    "lift": lift || (gap && edit),
                    "across": edit,
                    "auto_select": edit,
                }),
            );
            return;
        }
        let leaves = lift || (gap && edit);
        if self.delete_edit(lift, edit) || self.delete_gap(lift) {
            return;
        }
        let lift = leaves;
        let Some(p) = self.project() else { return };
        if let (Some(a), Some(b)) = (p.marks.mark_in, p.marks.mark_out)
            && a < p.end()
        {
            self.send(
                "edit.delete_range",
                json!({
                    "range": format!("{a}f..{b}f"),
                    "lift": lift,
                    "across": edit,
                    "auto_select": edit,
                }),
            );
        } else {
            self.delete_selected(lift, edit);
        }
    }

    pub fn flush(&mut self) {
        self.timeline.flush_zoom();
        self.transcription.window.flush();
        self.export.jobs_window.flush();
    }

    fn sync_selection_follow(&mut self) {
        if !self.timeline.options.selection_follows_playhead
            || self.effects_page.page != Page::Edit
            || self.timeline.drag.is_some()
            || self.active_tab_empty()
        {
            self.timeline.follow_key = None;
            return;
        }
        let at = self.snap.timeline.position;
        let Some(key) = self.project().map(|p| super::timeline::FollowKey {
            timeline: p.checked_out_timeline().map(str::to_owned),
            compound_depth: p.compound_path.len(),
            at,
            clip: lookup::beside::clip_at_playhead(p, at),
        }) else {
            self.timeline.follow_key = None;
            return;
        };
        let trimming = self.timeline.edit.is_some()
            || !self.timeline.edits.is_empty()
            || self.timeline.dynamic.is_some();
        let (next, clips) = follow_selection(self.timeline.follow_key.as_ref(), key, trimming);
        self.timeline.follow_key = next;
        if let Some(clips) = clips
            && clips != *self.snap.selection.clips
        {
            self.send("selection.set", json!({ "clips": clips, "cues": [] }));
        }
    }

    pub(super) fn dress(&mut self, ctx: &egui::Context) {
        let theme = &self.snap.theme;
        if (self.theme.as_ref()).is_none_or(|t| !Arc::ptr_eq(t, theme)) {
            theme::apply(ctx, theme);
            self.theme = Some(theme.clone());
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.sync_snapshot();
        self.kept.begin(ui.ctx(), &self.snap);
        self.draw(ui);
        self.kept.end(ui.ctx());
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        profiling::function_scope!();
        let ctx = ui.ctx().clone();
        if !std::mem::take(&mut self.second_drawn) {
            self.second_window.close();
        }
        super::subtitles::show_fonts(&ctx, self.fonts());
        self.shots_want = None;
        self.curve_hist_want = None;
        self.other_want = None;
        if let Some(t) = &mut self.tiles {
            t.set_proxies(self.snap.proxy_dir.clone());
        }
        self.dress(&ctx);
        let sel = &self.snap.selection;
        if sel.clips != self.timeline.chosen.0 || sel.cues != self.timeline.chosen.1 {
            if !sel.clips.is_empty() || !sel.cues.is_empty() {
                self.timeline.set_edit(None);
            }
            self.timeline.chosen = (sel.clips.clone(), sel.cues.clone());
        }
        let tracks = self.project().map_or(0, |p| p.tracks.len());
        if tracks < self.timeline.tracks {
            self.timeline.set_edit(None);
            self.timeline.dynamic = None;
        }
        self.timeline.tracks = tracks;
        let rev = self.project().map_or(0, |p| p.rev);
        if rev != self.timeline.rev {
            self.timeline.rev = rev;
            self.timeline.delete_track = None;
            if let Some(p) = self.shown_project() {
                let exists = |e: &crate::timeline::EditSel| crate::timeline::edit_exists(&p, e);
                let tv = &mut self.timeline;
                if !tv.selected_edits().iter().all(exists) {
                    tv.edit = tv.edit.filter(exists);
                    tv.edits.retain(exists);
                    tv.dynamic = None;
                }
                tv.gap = tv.gap.filter(|&(track, a, b)| {
                    p.track(&track.id())
                        .is_some_and(|t| crate::timeline::gap_at(t, a) == Some((a, b)))
                });
            }
        }
        self.sync_layout_prefs();
        self.follow_pass();
        self.sync_selection_follow();
        let title = match &self.snap.project {
            Some(p) => format!(
                "{} — vidcut",
                p.path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            None => "vidcut".to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if let Some(tiles) = &mut self.tiles {
            let board = &mut self.timeline.board;
            if let Some(drawer) = &self.drawer {
                let (p, thumbs) = (self.snap.project(), &self.snap.thumbs);
                super::tiles::begin_frame(&mut **tiles, (&drawer.render, board), p, thumbs);
            }
        }
        self.asked = self.asking();
        self.keys(&ctx);
        self.export_windows(&ctx);
        self.preferences_window(&ctx);
        self.keys_window(&ctx);
        self.help_window(&ctx);
        self.history_frame(&ctx);
        self.luts_frame();
        self.plugins_frame(&ctx);
        self.project_windows(&ctx);
        self.timeline_windows(&ctx);
        self.import_window(&ctx);
        self.relink_window(&ctx);
        self.remove_media_window(&ctx);
        self.delete_all_window(&ctx);
        self.stop_tracks_window(&ctx);
        self.speech_window(&ctx);
        self.isolation_prompt(&ctx);
        self.models_prompt(&ctx);
        self.motion_prompt(&ctx);
        self.ducking_windows(&ctx);
        self.track_dynamics_window(&ctx);
        self.path_settings_window(&ctx);
        self.bus_assign_window(&ctx);
        self.vca_assign_window(&ctx);
        self.bus_sends_window(&ctx);
        self.vca_clear_window(&ctx);
        self.track_equalizer_window(&ctx);
        self.track_pan_window(&ctx);
        self.track_leveler_window(&ctx);
        self.transcription_window(&ctx);
        self.voices_window(&ctx);
        self.clip_info_window(&ctx);
        self.cache_manager_window(&ctx);
        self.sync_clips_window(&ctx);
        self.effects_search_window(&ctx);
        self.attributes_window(&ctx);
        self.registers_window(&ctx);
        self.layout_save_window(&ctx);
        self.palette_window(&ctx);
        let panel = theme::colors().panel;
        egui::Panel::top("top").frame(theme::bar()).show(ui, |ui| {
            theme::decorated(ui, Deco::Bar, |ui| {
                self.kept(ui, "top-bar", (), Self::top_bar)
            })
        });
        egui::Panel::bottom("status")
            .frame(theme::bar())
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Status, |ui| {
                    let dragging = self.timeline.drag.is_some();
                    self.kept(ui, "status-bar", dragging, Self::status_bar)
                })
            });
        if self.history.open && self.snap.project.is_some() {
            let owner = self.main_window;
            let mut window = std::mem::take(&mut self.history.window);
            let mut open = true;
            super::dialog::separate_window(
                &ctx,
                &mut window,
                owner,
                &super::history::WINDOW,
                &mut open,
                |ui| self.history_panel(ui),
            );
            self.history.window = window;
            if !open {
                self.history.close();
            }
        } else {
            self.history.window.close();
        }
        let edit = self.edit_page;
        if edit.keyframes
            && edit.key_window
            && self.effects_page.page == Page::Edit
            && self.snap.project.is_some()
        {
            let owner = self.main_window;
            let mut window = std::mem::take(&mut self.key_editor.window);
            let mut open = true;
            super::dialog::separate_window(
                &ctx,
                &mut window,
                owner,
                &super::keyframe_editor::WINDOW,
                &mut open,
                |ui| self.keyframe_window(ui),
            );
            self.key_editor.window = window;
            if !open {
                self.edit_page.key_window = false;
            }
        } else {
            self.key_editor.window.close();
        }
        if self.snap.project.is_none() {
            if self.active_preset.is_none() {
                self.set_page(Page::Cut);
            }
            egui::CentralPanel::default().show(ui, |ui| self.start_screen(ui));
            return;
        }
        if self.layout_pool_sync {
            self.layout_pool_sync = false;
            if let Some(preset) = self.active_preset.clone() {
                self.sync_layout_pool(&preset);
            }
        }
        if self.effects_page.page == Page::Effects {
            self.effects_page_ui(ui);
            if let Some(tiles) = &mut self.tiles {
                tiles.end_frame();
            }
            return;
        }
        if self.effects_page.page == Page::Export {
            self.export_page_ui(ui);
            if let Some(tiles) = &mut self.tiles {
                tiles.end_frame();
            }
            return;
        }
        if self.effects_page.page == Page::Audio {
            self.audio_page_ui(ui);
            if let Some(tiles) = &mut self.tiles {
                tiles.end_frame();
            }
            return;
        }
        if self.effects_page.page == Page::Edit {
            self.edit_page_ui(ui);
            if let Some(tiles) = &mut self.tiles {
                tiles.end_frame();
            }
            return;
        }
        let frame = theme::card(panel);
        let spacing = ctx.global_style().spacing.clone();
        let chrome =
            frame.total_margin().sum().y + spacing.interact_size.y + spacing.item_spacing.y;
        let wanted = self.timeline_wanted().unwrap_or(300.0) + chrome;
        let least = self.timeline_least(&spacing).map_or(140.0, |h| h + chrome);
        let color = self.effects_page.page == Page::Color;
        if color {
            self.keep_color_group();
            self.color_group_windows(&ctx);
            self.version_name_window(&ctx);
        }
        let pool = match self.left {
            LeftTab::Hidden => 0.0,
            _ => self.pool_least + frame.total_margin().sum().y,
        };
        let room = ui.available_rect_before_wrap().height();
        let bottom = (ctx.content_rect().height() * BOTTOM_SHARE).min(room - pool);
        let mut palette = 0.0;
        if color {
            let cap = (bottom - least).max(chrome);
            let inner = cap - frame.total_margin().sum().y;
            let p = self
                .panel_prep(ui, egui::Panel::bottom("primaries"), "primaries", true, cap)
                .max_size(cap)
                .frame(theme::card(panel));
            let rect = p
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.primaries_panel(ui, inner))
                })
                .response
                .rect;
            palette = rect.height();
            self.panel_note(ui, "primaries", true, rect);
            self.expanded_curves_window(&ctx);
        }
        let size = match color {
            true => least,
            false => wanted.min(bottom).max(least),
        };
        let most = match color {
            true => (bottom - palette).max(least),
            false => f32::INFINITY,
        };
        let tl_id = if color { "color-timeline" } else { "timeline" };
        let tl_panel = self
            .panel_prep(ui, egui::Panel::bottom(tl_id), tl_id, true, size)
            .min_size(least)
            .max_size(most)
            .frame(frame);
        let tl_rect = tl_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.timeline_panel(ui))
            })
            .response
            .rect;
        self.panel_note(ui, tl_id, true, tl_rect);
        if color && !self.export.hide_clips {
            egui::Panel::bottom("color-clips")
                .resizable(false)
                .exact_size(super::thumbnail_timeline::CLIPS_HEIGHT)
                .frame(theme::card(panel))
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.thumbnail_timeline(ui))
                });
        }
        if self.show_mixer {
            let mixer_panel = self
                .panel_prep(ui, egui::Panel::right("mixer"), "mixer", false, 320.0)
                .frame(theme::card(panel));
            let rect = mixer_panel
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.mixer_panel(ui))
                })
                .response
                .rect;
            self.panel_note(ui, "mixer", false, rect);
        }
        if color && !self.effects_page.grade_wide {
            let nodes_panel = self
                .panel_prep(
                    ui,
                    egui::Panel::right("color-nodes"),
                    "color-nodes",
                    false,
                    380.0,
                )
                .min_size(220.0)
                .frame(theme::card(panel));
            let rect = nodes_panel
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.grade_nodes_panel(ui))
                })
                .response
                .rect;
            self.panel_note(ui, "color-nodes", false, rect);
        }
        let left = (self.left != LeftTab::Hidden).then(|| {
            let pool_panel = self
                .panel_prep(ui, egui::Panel::left("pool"), "pool", false, 430.0)
                .min_size(260.0)
                .frame(theme::card(panel));
            let rect = pool_panel
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| {
                        self.left_tick(ui);
                        let moves = !matches!(
                            self.left,
                            LeftTab::Pool
                                | LeftTab::Transitions
                                | LeftTab::Titles
                                | LeftTab::Effects
                        );
                        let at = moves.then(|| self.positions());
                        self.kept(ui, "left-content", at, Self::left_content);
                    })
                })
                .response
                .rect;
            self.panel_note(ui, "pool", false, rect);
            rect
        });
        if color {
            let gallery_panel = self
                .panel_prep(
                    ui,
                    egui::Panel::left("color-gallery"),
                    "color-gallery",
                    false,
                    260.0,
                )
                .min_size(140.0)
                .frame(theme::card(panel));
            let rect = gallery_panel
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.gallery_panel(ui))
                })
                .response
                .rect;
            self.panel_note(ui, "color-gallery", false, rect);
        }
        if left.is_none() {
            egui::Panel::top("left-tabs")
                .resizable(false)
                .frame(theme::card(panel))
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| {
                        self.left_tick(ui);
                        self.pool_gone(ui.ctx());
                    })
                });
        }
        let viewer = egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel_dark))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.viewer_panel(ui))
            })
            .response
            .rect;
        self.settle_picture_wheel(&ctx);
        if let Some(tiles) = &mut self.tiles {
            tiles.end_frame();
        }
        self.media_drag_overlay(&ctx);
        self.drop_hint(&ctx, left.unwrap_or(viewer));
    }

    pub(super) fn positions(&self) -> [i64; 2] {
        PlayerId::ALL.map(|id| self.snap.player(id).position)
    }

    fn left_tick(&mut self, ui: &mut egui::Ui) {
        self.kept(ui, "left-tabs", (), Self::left_tabs);
        if self.left != LeftTab::Pool {
            self.pool_gone(ui.ctx());
        }
        if self.left != LeftTab::Titles {
            self.end_title_hover();
        }
        if self.left != LeftTab::Inspector {
            self.leave_inspector();
            self.watch_inspector();
            self.settle_transition_drafts(None, ui.ctx());
        }
        if self.left != LeftTab::Keyframes && !self.key_tray {
            self.key_editor.leave();
        }
        self.sync_tick();
    }

    fn left_content(&mut self, ui: &mut egui::Ui) {
        profiling::function_scope!();
        self.bins.area = None;
        match self.left {
            LeftTab::Pool => self.pool_panel(ui),
            LeftTab::SyncBin => self.sync_bin_panel(ui),
            LeftTab::Transitions => {
                self.pool_focus = false;
                self.transitions_panel(ui);
            }
            LeftTab::Titles => {
                self.pool_focus = false;
                self.titles_panel(ui);
            }
            LeftTab::Effects => {
                self.pool_focus = false;
                self.effects_panel(ui);
            }
            LeftTab::Inspector => {
                self.pool_focus = false;
                self.inspector_panel(ui);
            }
            LeftTab::Keyframes => {
                self.pool_focus = false;
                self.keyframe_panel(ui);
            }
            LeftTab::Hidden => self.pool_gone(ui.ctx()),
        }
    }

    pub(super) fn pool_gone(&mut self, ctx: &egui::Context) {
        let had = self.hover.take().is_some() | self.pool_hovered_media.take().is_some();
        self.bins.targets.clear();
        self.bins.area = None;
        self.pool_focus = false;
        if had {
            ctx.request_repaint();
        }
    }

    fn release_tool_holds(&mut self) {
        if let Some(hold) = self.timeline.tool_hold.take()
            && hold.should_revert(std::time::Instant::now())
        {
            self.timeline.tool = hold.was;
        }
        self.timeline.rate_stretch_hold = None;
    }

    fn trigger_change_speed(&mut self) {
        match self.effects_page.page {
            Page::Cut => {
                self.timeline.picture_grab.row = true;
                self.show_speed_tool();
            }
            _ => self.open_speed_dialog(),
        }
    }

    fn status_modes(&self, ui: &mut egui::Ui) -> egui::Response {
        let colors = theme::colors();
        let chip = |ui: &mut egui::Ui, label: String, active: bool| {
            let text = RichText::new(label).small().color(if active {
                colors.text
            } else {
                colors.text_dim
            });
            egui::Frame::NONE
                .fill(if active {
                    colors.accent.gamma_multiply(0.35)
                } else {
                    colors.panel
                })
                .corner_radius(3.0)
                .inner_margin(egui::Margin::symmetric(5, 1))
                .show(ui, |ui| ui.label(text));
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if self.timeline.rate_stretch_hold.is_some() {
                chip(ui, "Rate Stretch".to_string(), true);
            } else if self.effects_page.page == Page::Edit {
                let held = self.timeline.tool_hold.is_some();
                let name = match self.timeline.tool {
                    EditTool::Selection => "Select",
                    EditTool::Trim => "Trim",
                    EditTool::Blade => "Blade",
                };
                let label = match held {
                    true => format!("{name} (Hold)"),
                    false => name.to_string(),
                };
                chip(ui, label, held);
            }
            let (ripple_on, ripple_accent) = match (
                self.timeline
                    .drag
                    .as_ref()
                    .and_then(|d| match &d.drag.gesture {
                        super::timeline::gesture::Gesture::Trim { clip, ripple, .. }
                        | super::timeline::gesture::Gesture::RateStretch { clip, ripple, .. } => {
                            Some((clip.as_str(), *ripple))
                        }
                        _ => None,
                    }),
                self.project(),
            ) {
                (Some((clip, how)), Some(p)) => {
                    let eff = super::timeline::gesture::effective_ripple(
                        p,
                        how,
                        self.timeline.ripple_flipped,
                    );
                    let on = eff.rippling(p, clip);
                    let base = p.settings.ripple_on;
                    (on, self.timeline.ripple_flipped || on != base)
                }
                _ => {
                    let base = match self.trim_ripple() {
                        super::timeline::edits::Ripple::Off => false,
                        super::timeline::edits::Ripple::Across => true,
                        super::timeline::edits::Ripple::Setting => {
                            self.project().is_some_and(|p| p.settings.ripple_on)
                        }
                    };
                    (
                        base != self.timeline.ripple_flipped,
                        self.timeline.ripple_flipped,
                    )
                }
            };
            if ripple_on {
                chip(ui, "Ripple".to_string(), ripple_accent);
            }
            if self.snapping() {
                chip(ui, "Snap".to_string(), self.timeline.snap_flipped);
            }
            if self.linked_selection() {
                chip(ui, "Linked".to_string(), false);
            }
            let n = self.snap.selection.ranges.len();
            if n > 0 {
                let label = match n {
                    1 => "1 Range".to_string(),
                    n => format!("{n} Ranges"),
                };
                chip(ui, label, true);
            }
        })
        .response
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Pages,
    Modes,
    Notices,
    Format,
    Edited,
    Decoding,
    Pid,
    Version,
}

const NOTICE_FADE: f64 = 1.0;

pub(super) const BOTTOM_SHARE: f32 = 0.6;

fn viewer_background_path() -> PathBuf {
    vidcut_project::dirs::config().join("viewer_background.json")
}

fn load_viewer_background() -> vidcut_commands::ViewerBackground {
    std::fs::read_to_string(viewer_background_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub(super) fn save_viewer_background(bg: vidcut_commands::ViewerBackground) {
    let path = viewer_background_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&bg) {
        let _ = vidcut_project::temp::write(&path, text.as_bytes());
    }
}

fn recent_projects() -> Vec<PathBuf> {
    std::fs::read_to_string(vidcut_project::dirs::state().join("recent.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<PathBuf>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.exists())
        .collect()
}

pub(super) fn vidcut_command(
    project: Option<&std::path::Path>,
    method: &str,
    params: &Value,
) -> String {
    let params = shell_quote(&params.to_string());
    match project {
        Some(p) => format!(
            "vidcut -p {} rpc {method} {params}",
            shell_quote(&p.display().to_string())
        ),
        None => format!("vidcut rpc {method} {params}"),
    }
}

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_./:@%+=,".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub(super) fn fit(avail: egui::Rect, aspect: f32) -> egui::Rect {
    let (w, h) = (avail.width(), avail.height());
    let size = if w / h.max(1.0) > aspect {
        egui::vec2(h * aspect, h)
    } else {
        egui::vec2(w, w / aspect.max(0.01))
    };
    egui::Rect::from_center_size(avail.center(), size)
}

pub(super) fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(theme::colors().text_dim)
}

pub(super) struct ViewState {
    folders: super::folders::Folders,
    options: super::timeline::Options,
    viewer_background: vidcut_commands::ViewerBackground,
    recent: Vec<PathBuf>,
}

pub(super) fn escape_cancels<T>(ctx: &egui::Context, modal: &egui::ModalResponse<T>) -> bool {
    modal.is_top_modal
        && !modal.any_popup_open
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
}

fn follow_selection(
    prev: Option<&super::timeline::FollowKey>,
    key: super::timeline::FollowKey,
    trimming: bool,
) -> (Option<super::timeline::FollowKey>, Option<Vec<String>>) {
    if trimming || prev == Some(&key) {
        return (Some(key), None);
    }
    let clips = key.clip.iter().cloned().collect();
    (Some(key), Some(clips))
}

#[cfg(test)]
mod tests {
    use super::super::timeline::FollowKey;
    use super::{decoding, follow_selection, vidcut_command};

    #[test]
    fn a_command_for_a_project_with_a_space_quotes_both() {
        assert_eq!(
            vidcut_command(
                Some(std::path::Path::new("my talk.vidcut")),
                "proxy.generate",
                &serde_json::json!({ "media": "m1" })
            ),
            r#"vidcut -p 'my talk.vidcut' rpc proxy.generate '{"media":"m1"}'"#
        );
    }

    #[test]
    fn the_status_bar_says_where_the_viewer_decodes() {
        assert_eq!(decoding(""), None);
        assert_eq!(decoding("no").as_deref(), Some("decoding on the CPU"));
        assert_eq!(
            decoding("nvdec").as_deref(),
            Some("decoding on the GPU (NVDEC)")
        );
        assert_eq!(
            decoding("d3d11va").as_deref(),
            Some("decoding on the GPU (Direct3D 11)")
        );
    }

    #[test]
    fn follow_selection_skips_while_trimming_and_holds_until_change() {
        let key = |at, clip: Option<&str>| FollowKey {
            timeline: Some("t1".into()),
            compound_depth: 0,
            at,
            clip: clip.map(str::to_owned),
        };
        let k1 = key(10, Some("c1"));
        let (held, clips) = follow_selection(None, k1.clone(), true);
        assert_eq!(clips, None);
        let (held, clips) = follow_selection(held.as_ref(), key(20, Some("c2")), true);
        assert_eq!(clips, None);
        let (held, clips) = follow_selection(held.as_ref(), key(20, Some("c2")), false);
        assert_eq!(clips, None);
        let (_, clips) = follow_selection(held.as_ref(), key(25, Some("c2")), false);
        assert_eq!(clips, Some(vec!["c2".to_string()]));
    }

    #[test]
    fn follow_selection_updates_on_timeline_switch_or_top_clip_change_at_same_frame() {
        let key = |tl: &str, at, clip: Option<&str>| FollowKey {
            timeline: Some(tl.into()),
            compound_depth: 0,
            at,
            clip: clip.map(str::to_owned),
        };
        let (held, clips) = follow_selection(None, key("t1", 10, Some("c1")), false);
        assert_eq!(clips, Some(vec!["c1".to_string()]));
        let (held, clips) = follow_selection(held.as_ref(), key("t1", 10, Some("c1")), false);
        assert_eq!(clips, None);
        let (held, clips) = follow_selection(held.as_ref(), key("t1", 10, Some("c2")), false);
        assert_eq!(clips, Some(vec!["c2".to_string()]));
        let (_, clips) = follow_selection(held.as_ref(), key("t2", 10, Some("c2")), false);
        assert_eq!(clips, Some(vec!["c2".to_string()]));
    }
}
