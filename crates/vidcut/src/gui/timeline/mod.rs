pub mod automation;
pub mod cues;
mod dialogs;
mod drag;
mod edit_points;
pub mod edits;
pub mod fades;
pub mod geometry;
pub mod gesture;
mod headers;
mod menus;
pub mod paint;
mod pane;
mod scrollbar;
pub mod smart;
pub mod stacked;
pub mod takes;
mod tests;
pub mod tools;
mod view;
mod widgets;

pub use edit_points::BORING_SECS;
pub use edit_points::EditSel;
pub use edit_points::JUMP_FRAMES;
pub use edit_points::SentTrim;
pub use edit_points::Side;
pub use edit_points::ZOOM;
pub(crate) use edit_points::audio_at_cut;
pub(crate) use edit_points::audio_edge;
pub(crate) use edit_points::audio_edit_at;
pub(crate) use edit_points::edit_at_on;
pub(crate) use edit_points::edit_exists;
pub(crate) use edit_points::edit_points_on;
pub(crate) use edit_points::gap_at;
pub(crate) use edit_points::nearest_edit_on;
pub(crate) use edit_points::repaint_in;
pub(crate) use edit_points::ripples;
use geometry::{NEW_TRACK_STRIP, Rows};
pub(super) use widgets::label_line;
pub(super) use widgets::track_color_menu;
use widgets::{header_button, icon};

use eframe::egui;
use eframe::egui::Rect;
use geometry::Scale;
use gesture::Drag;
use gesture::Preview;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use vidcut_core::model::ClipRetime;
use vidcut_core::model::PictureTransition;
use vidcut_core::model::Project;
use vidcut_core::model::Speed;
use vidcut_core::ops;
use vidcut_core::request::ClipView;
use vidcut_core::request::EditTool;
use vidcut_core::shortcuts::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackRef {
    pub audio: bool,
    pub n: u16,
}

impl TrackRef {
    pub const MAIN: Self = Self { audio: false, n: 1 };

    pub fn of(id: &str) -> Option<Self> {
        let (kind, n) = id.split_at_checked(1)?;
        Some(Self {
            audio: match kind {
                "V" => false,
                "A" => true,
                _ => return None,
            },
            n: n.parse().ok()?,
        })
    }

    pub fn of_clip(p: &Project, id: &str) -> Option<Self> {
        let (t, _) = p.find_clip(id)?;
        Self::of(&p.tracks[t].id)
    }

    pub fn id(self) -> String {
        format!("{}{}", if self.audio { 'A' } else { 'V' }, self.n)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub fixed_playhead: bool,
    pub snapping: bool,
    pub trim_to_audio: bool,
    pub linked_selection: bool,
    pub safe_edit: bool,
    pub names: bool,
    pub durations: bool,
    pub status: bool,
    pub speed_keyframes: bool,
    pub clip_view: ClipView,
    pub waveforms: bool,
    pub subtitle_tracks: bool,
    pub stacked_timelines: bool,
    pub fixed_at: f32,
    pub non_rectified: bool,
    pub full_waveforms: bool,
    pub waveform_borders: bool,
    pub waveform_style: vidcut_core::request::WaveformStyle,
    pub waveform_zoom: f32,
    pub ppf: f64,
    pub boring: bool,
    pub boring_secs: f64,
    pub jump_frames: i64,
    pub dynamic_mode: tools::DynamicMode,
    pub minimize_subtitles: bool,
    pub extend_beyond: bool,
    pub exclusive_solo: bool,
    pub multiview: bool,
    pub layers: bool,
    pub layered: bool,
    pub preview_marks: bool,
    pub selection_follows_playhead: bool,
    pub flag_color: String,
    pub hidden_flags: Vec<String>,
    pub scrollbar_mode: vidcut_core::request::ScrollbarMode,
    pub offline_compare: vidcut_core::request::OfflineCompare,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            fixed_playhead: true,
            snapping: true,
            trim_to_audio: false,
            linked_selection: true,
            safe_edit: false,
            names: true,
            durations: true,
            status: true,
            speed_keyframes: true,
            clip_view: ClipView::Filmstrip,
            waveforms: true,
            subtitle_tracks: true,
            stacked_timelines: false,
            fixed_at: 0.5,
            non_rectified: true,
            full_waveforms: true,
            waveform_borders: false,
            waveform_style: vidcut_core::request::WaveformStyle::Spectral,
            waveform_zoom: 1.0,
            ppf: 4.0,
            boring: false,
            boring_secs: 30.0,
            jump_frames: 10,
            dynamic_mode: tools::DynamicMode::Slip,
            minimize_subtitles: false,
            extend_beyond: false,
            exclusive_solo: false,
            multiview: true,
            layers: false,
            layered: false,
            preview_marks: true,
            selection_follows_playhead: false,
            flag_color: ops::MARKER_COLORS[0].to_string(),
            hidden_flags: Vec::new(),
            scrollbar_mode: vidcut_core::request::ScrollbarMode::Standard,
            offline_compare: vidcut_core::request::OfflineCompare::Off,
        }
    }
}

#[derive(Debug)]
pub(super) struct DragPreviewCache {
    base: Arc<Project>,
    preview: Preview,
    moved: Option<Arc<Project>>,
}

#[derive(Debug)]
pub(super) struct DrawnCache {
    project: Arc<Project>,
    placed: Option<Arc<paint::Placed>>,
    pool: Option<Arc<HashMap<String, usize>>>,
    sync: Option<Arc<HashMap<String, i64>>>,
}

fn drag_moved_with(
    cache: &mut Option<DragPreviewCache>,
    p: &Arc<Project>,
    preview: &Preview,
) -> Option<Arc<Project>> {
    if !preview.has_moved() {
        *cache = None;
        return None;
    }
    if let Some(c) = cache.as_ref()
        && Arc::ptr_eq(&c.base, p)
        && c.preview.same_move(preview)
    {
        return c.moved.clone();
    }
    let moved = preview.moved(p).map(Arc::new);
    *cache = Some(DragPreviewCache {
        base: p.clone(),
        preview: preview.clone(),
        moved: moved.clone(),
    });
    moved
}

#[derive(Debug)]
pub struct ActiveDrag {
    pub drag: Drag,
    pub upper: bool,
    pub preview: Preview,
    pub just_started: bool,
}

impl ActiveDrag {
    pub fn new(drag: Drag, upper: bool) -> Self {
        Self {
            drag,
            upper,
            preview: Preview::default(),
            just_started: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolHold {
    pub action: Action,
    pub was: EditTool,
    pub pressed: Instant,
    pub acted: bool,
}

impl ToolHold {
    pub const THRESHOLD: std::time::Duration = std::time::Duration::from_millis(180);

    pub fn should_revert(self, now: Instant) -> bool {
        self.acted || now.duration_since(self.pressed) >= Self::THRESHOLD
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowKey {
    pub timeline: Option<String>,
    pub compound_depth: usize,
    pub at: i64,
    pub clip: Option<String>,
}

#[derive(Debug)]
pub struct TimelineView {
    pub options: Options,
    pub epoch: Instant,
    pub snap_flipped: bool,
    pub ripple_flipped: bool,
    pub scroll: f64,
    pub last_playhead: Option<i64>,
    pub rows_lift: f32,
    pub heights: HashMap<String, view::TrackHeights>,
    pub resizing: Option<(String, f32)>,
    pub placing_playhead: bool,
    pub drag: Option<ActiveDrag>,
    pub edit: Option<EditSel>,
    pub edits: Vec<EditSel>,
    pub gap: Option<(TrackRef, i64, i64)>,
    pub chosen: (Vec<String>, Vec<String>),
    pub trim_open: bool,
    pub transition: Option<(TrackRef, i64)>,
    pub transition_menu: Option<bool>,
    pub ruler_menu: Option<bool>,
    pub range_menu: Option<bool>,
    pub fade_dialog: Option<fades::FadeDialog>,
    pub fade_in_frames: bool,
    pub transition_frames: Option<(TrackRef, i64, i64)>,
    pub transition_color: Option<(TrackRef, i64, [u8; 3], egui::Id)>,
    pub transition_values: Option<(TrackRef, i64, PictureTransition)>,
    pub clip_menu: Option<(bool, String)>,
    pub keys: Vec<(String, i64)>,
    pub keys_copied: Option<String>,
    pub key_menu: Option<(bool, String, i64)>,
    pub elastic_key: Option<(String, i64)>,
    pub elastic_view: Option<(String, String)>,
    pub clear_timing: Option<Vec<String>>,
    pub scrub_sent: Option<i64>,
    pub swipe: Option<(f64, Instant)>,
    pub smart: smart::Idle,
    pub marker_dialog: Option<MarkerDialog>,
    pub duration_dialog: Option<String>,
    pub delete_track: Option<String>,
    pub speed_dialog: Option<SpeedDialog>,
    pub speed_ripple: bool,
    pub section_list: Option<SectionSpeed>,
    pub section_dialog: Option<SectionSpeed>,
    pub silence: Option<tools::SilenceDialog>,
    pub normalize: Option<super::normalize::NormalizeDialog>,
    pub normalize_last: Option<super::normalize::Choice>,
    pub batch_fades: Option<super::batch_fades::BatchDialog>,
    pub batch_last: Option<super::batch_fades::Settings>,
    pub equalizer: Option<super::equalizer::Draft>,
    pub track_naming: Option<(String, String)>,
    pub leveler: Option<super::leveler::GainDrag>,
    pub steady: Option<super::stabilize::Drag>,
    pub compressor: Option<super::compressor::CompressorDialog>,
    pub noise: Option<super::noise::NoiseDialog>,
    pub reverb: Option<super::reverb::ReverbDialog>,
    pub plugin: Option<super::plugin_window::PluginDialog>,
    pub attributes: Option<super::attributes::AttributesDialog>,
    pub paste_last: Option<super::attributes::PasteChoice>,
    pub boring_dialog: Option<(f64, i64)>,
    pub dynamic: Option<tools::Dynamic>,
    pub tool: EditTool,
    pub tool_hold: Option<ToolHold>,
    pub rate_stretch_hold: Option<(Instant, bool)>,
    pub strip_drag: Option<(EditSel, i64)>,
    pub landing: Option<(i64, Instant, i64)>,
    pub heard: bool,
    pub layout: Option<Layout>,
    pub tracks: usize,
    pub rev: u64,
    pub sent_trim: Option<SentTrim>,
    pub enlarged: Option<String>,
    pub(super) drawn: Option<DrawnCache>,
    pub(super) drag_cache: Option<DragPreviewCache>,
    pub cue_menu: Option<cues::CueMenu>,
    pub(super) adding: Option<crate::gui::export::Ask>,
    pub cue_dialog: Option<crate::gui::subtitles::CueDialog>,
    pub(crate) cue_landings: Vec<crate::gui::subtitles::Landing>,
    pub(super) cue_listed: Option<String>,
    pub track_dialog: Option<crate::gui::subtitles::TrackDialog>,
    pub(super) adding_title: Option<crate::gui::export::Ask>,
    pub title_dialog: Option<crate::gui::titles::TitleDialog>,
    pub(crate) title_grab: crate::gui::onscreen::Grab,
    pub(crate) picture_grab: crate::gui::placing::Grab,
    pub(super) files: Option<crate::gui::subtitles::Files>,
    pub(super) retime: Option<crate::gui::retime::Retime>,
    pub(crate) subtitles_sent: Option<crate::gui::subtitles::SubtitlesKey>,
    pub project: Option<std::path::PathBuf>,
    pub takes: Option<takes::TakePanel>,
    pub stacked: stacked::StackedTimelines,
    pub follow_key: Option<FollowKey>,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self {
            options: Options::default(),
            epoch: Instant::now(),
            snap_flipped: false,
            ripple_flipped: false,
            scroll: 0.0,
            last_playhead: None,
            rows_lift: 0.0,
            heights: HashMap::new(),
            resizing: None,
            placing_playhead: false,
            drag: None,
            edit: None,
            trim_open: false,
            edits: Vec::new(),
            gap: None,
            chosen: Default::default(),
            transition: None,
            transition_menu: None,
            ruler_menu: None,
            range_menu: None,
            fade_dialog: None,
            fade_in_frames: false,
            transition_frames: None,
            transition_color: None,
            transition_values: None,
            clip_menu: None,
            keys: Vec::new(),
            keys_copied: None,
            key_menu: None,
            elastic_key: None,
            elastic_view: None,
            clear_timing: None,
            scrub_sent: None,
            swipe: None,
            smart: smart::Idle::default(),
            marker_dialog: None,
            duration_dialog: None,
            delete_track: None,
            speed_dialog: None,
            speed_ripple: false,
            section_list: None,
            section_dialog: None,
            enlarged: None,
            silence: None,
            normalize: None,
            equalizer: None,
            track_naming: None,
            leveler: None,
            steady: None,
            compressor: None,
            noise: None,
            reverb: None,
            plugin: None,
            attributes: None,
            paste_last: None,
            normalize_last: None,
            batch_fades: None,
            batch_last: None,
            boring_dialog: None,
            dynamic: None,
            tool: EditTool::Selection,
            tool_hold: None,
            rate_stretch_hold: None,
            strip_drag: None,
            landing: None,
            heard: false,
            layout: None,
            tracks: 0,
            rev: 0,
            sent_trim: None,
            drawn: None,
            drag_cache: None,
            cue_menu: None,
            adding: None,
            cue_dialog: None,
            cue_landings: Vec::new(),
            cue_listed: None,
            track_dialog: None,
            adding_title: None,
            title_dialog: None,
            title_grab: Default::default(),
            picture_grab: Default::default(),
            files: None,
            retime: None,
            subtitles_sent: None,
            project: None,
            takes: None,
            stacked: stacked::StackedTimelines::default(),
            follow_key: None,
        }
    }
}

impl TimelineView {
    pub fn switch_project(&mut self, project: Option<std::path::PathBuf>) {
        *self = Self {
            options: std::mem::take(&mut self.options),
            snap_flipped: self.snap_flipped,
            ripple_flipped: false,
            fade_in_frames: self.fade_in_frames,
            normalize_last: self.normalize_last.take(),
            batch_last: self.batch_last.take(),
            heard: self.heard,
            project,
            ..Self::default()
        };
    }

    pub fn set_edit(&mut self, e: Option<EditSel>) {
        self.gap = None;
        self.trim_open &= e.is_some();
        self.edit = e;
        self.edits.clear();
    }

    pub fn toggle_edit(&mut self, e: EditSel) {
        if let Some(main) = self.edit.filter(|x| x.same(&e)) {
            self.edit = (main.side != e.side).then_some(e);
            return;
        }
        let had = self.edits.iter().position(|x| x.same(&e));
        if let Some(i) = had
            && self.edits.remove(i).side == e.side
        {
            return;
        }
        self.edits.extend(self.edit.take());
        self.edit = Some(e);
    }

    pub fn selected_edits(&self) -> Vec<EditSel> {
        self.edits.iter().copied().chain(self.edit).collect()
    }

    pub fn lead_edit(&self) -> Option<EditSel> {
        self.edit.or_else(|| self.edits.last().copied())
    }

    fn drawn_cache(&mut self, p: &Arc<Project>) -> &mut DrawnCache {
        let same = self
            .drawn
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(&c.project, p));
        if !same {
            self.drawn = Some(DrawnCache {
                project: p.clone(),
                placed: None,
                pool: None,
                sync: None,
            });
        }
        self.drawn.as_mut().expect("set above")
    }

    fn placed_for(&mut self, p: &Arc<Project>) -> Arc<paint::Placed> {
        let cache = self.drawn_cache(p);
        cache
            .placed
            .get_or_insert_with(|| Arc::new(paint::placed(p)))
            .clone()
    }

    fn pool_for(&mut self, p: &Arc<Project>) -> Arc<HashMap<String, usize>> {
        let cache = self.drawn_cache(p);
        cache
            .pool
            .get_or_insert_with(|| Arc::new(paint::pool_index(p)))
            .clone()
    }

    fn sync_for(&mut self, p: &Arc<Project>) -> Arc<HashMap<String, i64>> {
        let cache = self.drawn_cache(p);
        cache
            .sync
            .get_or_insert_with(|| Arc::new(ops::linked::offsets(p)))
            .clone()
    }

    fn drag_moved(&mut self, p: &Arc<Project>) -> Option<Arc<Project>> {
        let Some(d) = &self.drag else {
            self.drag_cache = None;
            return None;
        };
        drag_moved_with(&mut self.drag_cache, p, &d.preview)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeedDialog {
    pub percent: f64,
    pub reverse: bool,
    pub freeze: bool,
    pub ripple: bool,
    pub retime: ClipRetime,
    pub stretch: bool,
}

impl SpeedDialog {
    pub const PERCENT: std::ops::RangeInclusive<f64> =
        *Speed::RANGE.start() * 100.0..=*Speed::RANGE.end() * 100.0;

    pub fn of(speed: f64, ripple: bool) -> Self {
        SpeedDialog {
            percent: if speed == 0.0 {
                100.0
            } else {
                speed.abs() * 100.0
            },
            reverse: speed < 0.0,
            freeze: speed == 0.0,
            ripple,
            retime: ClipRetime::Project,
            stretch: false,
        }
    }

    pub fn set_percent(&mut self, percent: f64) {
        self.percent = percent.clamp(*Self::PERCENT.start(), *Self::PERCENT.end());
    }

    pub fn speed(&self) -> f64 {
        if self.freeze {
            0.0
        } else if self.reverse {
            -self.percent / 100.0
        } else {
            self.percent / 100.0
        }
    }

    pub fn params(&self, clips: &[String], across: bool) -> Value {
        let keyframes = if self.stretch { "stretch" } else { "maintain" };
        let mut params = json!({
            "clips": clips, "speed": self.speed(), "ripple": self.ripple, "keyframes": keyframes,
        });
        if across && self.ripple {
            params["across"] = json!(true);
        }
        params
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SectionSpeed {
    pub clip: String,
    pub at: i64,
    pub percent: f64,
    pub anchor: Rect,
}

#[derive(Debug, Clone)]
pub struct MarkerDialog {
    pub id: String,
    pub name: String,
    pub note: String,
    pub keywords: String,
    pub color: String,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub upper_ruler: Rect,
    pub upper: Rows,
    pub upper_scale: Scale,
    pub lower_ruler: Rect,
    pub lower: Rows,
    pub lower_scale: Scale,
}

const UPPER_RULER: f32 = 24.0;
const UPPER_TRACK: f32 = 18.0;
const UPPER_OTHER: f32 = 18.0;
const LOWER_ROWS: [f32; 3] = [130.0, 80.0, 60.0];
const LOWER_SUBTITLE: f32 = 40.0;
const LOWER_SUBTITLE_MINIMIZED: f32 = 22.0;
const LEAST_ROW: f32 = 22.0;
const PICTURES_LEAST: f32 = 40.0;
const LOWER_RULER: f32 = 30.0;
const AUDIO_PAGE_ROW: f32 = 96.0;
const TRAY_GAP: f32 = 4.0;
const PATH_BAR: f32 = 24.0;
const HEADER: f32 = 200.0;
const BOX_CONTROL: f32 = 18.0;
const SWATCH: f32 = 20.0;
const SWATCH_GAP: f32 = 4.0;
const RING: f32 = 3.0;
const BADGE: f32 = 24.0;
const EDGE_GLOW: f32 = 0.68;

fn options_path() -> std::path::PathBuf {
    crate::paths::config_dir().join("timeline.json")
}

impl Options {
    fn shown_flags(&self) -> u16 {
        (ops::MARKER_COLORS.iter().enumerate())
            .filter(|(_, c)| !self.hidden_flags.iter().any(|h| h == *c))
            .fold(0, |shown, (i, _)| shown | 1 << i)
    }

    pub fn load() -> Self {
        std::fs::read_to_string(options_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub(super) fn save(&self) {
        if let Some(dir) = options_path().parent()
            && std::fs::create_dir_all(dir).is_ok()
        {
            let _ = vidcut_core::temp::write(&options_path(), json!(self).to_string().as_bytes());
        }
    }
}
