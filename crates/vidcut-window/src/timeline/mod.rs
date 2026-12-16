mod actions;
mod attributes;
mod batch_fades;
pub(crate) mod clipboard;
pub(crate) mod edit_index;
mod flags;
mod multicam;
mod normalize;
mod retime;
pub(crate) mod retime_process;
pub(crate) mod trim_strips;
pub(crate) mod vca_tracks;

mod automation;
mod board;
mod cues;
mod details;
mod dialogs;
mod drag;
mod edit_points;
pub(crate) mod edits;
mod fades;
pub(crate) mod geometry;
pub(crate) mod gesture;
mod headers;
mod menus;
pub(crate) mod paint;
mod pane;
mod scrollbar;
mod smart;
pub(crate) mod stacked;
mod takes;
mod tests;
pub(crate) mod tools;
mod view;
mod widgets;

use edit_points::{BORING_SECS, JUMP_FRAMES, SentTrim, ZOOM};
pub(crate) use edit_points::{EditSel, Side};
pub(crate) use edit_points::{audio_at_cut, edit_at_on, edit_points_on, repaint_in};
use edit_points::{audio_edge, audio_edit_at, edit_exists, gap_at, nearest_edit_on, ripples};
use geometry::{NEW_TRACK_STRIP, Rows, Snap};
use vidcut_project::model::SheetId;
use widgets::{header_button, icon};
use widgets::{label_line, track_color_menu};

use super::window::SETTLE;
pub(crate) use board::Board;
use eframe::egui;
use eframe::egui::Rect;
use geometry::Scale;
use gesture::{Drag, Gesture, Preview};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use vidcut_commands::{ClipView, EditTool};
use vidcut_project::lookup;
use vidcut_project::model::{ClipId, ClipRetime, PictureTransition, Project, Speed};
use vidcut_project::shortcuts::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TrackRef {
    pub(crate) audio: bool,
    n: u16,
}

impl TrackRef {
    pub(crate) const MAIN: Self = Self { audio: false, n: 1 };

    fn of(id: &str) -> Option<Self> {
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

    pub(crate) fn of_clip(p: &Project, sheet_id: &SheetId, id: ClipId) -> Option<Self> {
        let (t, _) = p.find_clip(sheet_id, id)?;
        Self::of(&p.tracks(sheet_id).at(t).place())
    }

    pub(crate) fn id(self) -> String {
        format!("{}{}", if self.audio { 'A' } else { 'V' }, self.n)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Options {
    fixed_playhead: bool,
    pub(crate) snapping: bool,
    trim_to_audio: bool,
    pub(crate) linked_selection: bool,
    safe_edit: bool,
    names: bool,
    durations: bool,
    status: bool,
    speed_keyframes: bool,
    pub(crate) clip_view: ClipView,
    pub(crate) waveforms: bool,
    subtitle_tracks: bool,
    stacked_timelines: bool,
    fixed_at: f32,
    pub(crate) non_rectified: bool,
    pub(crate) full_waveforms: bool,
    pub(crate) waveform_borders: bool,
    pub(crate) waveform_style: vidcut_commands::WaveformStyle,
    waveform_zoom: f32,
    ppf: f64,
    boring: bool,
    boring_secs: f64,
    jump_frames: i64,
    dynamic_mode: tools::DynamicMode,
    pub(crate) minimize_subtitles: bool,
    extend_beyond: bool,
    pub(crate) exclusive_solo: bool,
    pub(crate) multiview: bool,
    pub(crate) layers: bool,
    pub(crate) layered: bool,
    pub(crate) preview_marks: bool,
    pub(crate) selection_follows_playhead: bool,
    flag_color: String,
    hidden_flags: Vec<String>,
    pub(crate) scrollbar_mode: vidcut_commands::ScrollbarMode,
    pub(crate) offline_compare: vidcut_commands::OfflineCompare,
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
            waveform_style: vidcut_commands::WaveformStyle::Spectral,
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
            flag_color: lookup::MARKER_COLORS[0].to_string(),
            hidden_flags: Vec::new(),
            scrollbar_mode: vidcut_commands::ScrollbarMode::Standard,
            offline_compare: vidcut_commands::OfflineCompare::Off,
        }
    }
}

#[derive(Debug)]
pub(super) struct DragPreviewCache {
    base: Arc<Project>,
    preview: Preview,
    moved: Option<Arc<Project>>,
}

fn drag_moved_with(
    sheet_id: &SheetId,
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
    let moved = preview.moved(p, sheet_id).map(Arc::new);
    *cache = Some(DragPreviewCache {
        base: p.clone(),
        preview: preview.clone(),
        moved: moved.clone(),
    });
    moved
}

#[derive(Debug)]
pub(crate) struct ActiveDrag {
    pub(crate) drag: Drag,
    upper: bool,
    snap: Snap,
    pub(crate) preview: Preview,
    just_started: bool,
}

impl ActiveDrag {
    fn new(drag: Drag, upper: bool) -> Self {
        let snap = match &drag.gesture {
            Gesture::Move { clips, .. } => Snap::besides(clips),
            Gesture::CueMove { cues, .. } => Snap::besides_cues(cues),
            Gesture::CueTrim { cue, .. } => Snap::besides_cues(std::slice::from_ref(cue)),
            _ => Snap::default(),
        };
        Self {
            drag,
            upper,
            snap,
            preview: Preview::default(),
            just_started: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ToolHold {
    action: Action,
    was: EditTool,
    pressed: Instant,
    acted: bool,
}

impl ToolHold {
    const THRESHOLD: std::time::Duration = std::time::Duration::from_millis(180);

    fn should_revert(self, now: Instant) -> bool {
        self.acted || now.duration_since(self.pressed) >= Self::THRESHOLD
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FollowKey {
    pub(crate) timeline: Option<vidcut_project::model::TimelineId>,
    pub(crate) compound_depth: usize,
    pub(crate) at: i64,
    pub(crate) clip: Option<ClipId>,
}

pub(crate) struct TimelineView {
    options: Options,
    epoch: Instant,
    snap_flipped: bool,
    ripple_flipped: bool,
    scroll: f64,
    last_playhead: Option<i64>,
    rows_lift: f32,
    heights: HashMap<vidcut_project::model::TimelineId, view::TrackHeights>,
    resizing: Option<(String, f32)>,
    placing_playhead: bool,
    drag: Option<ActiveDrag>,
    edit: Option<EditSel>,
    edits: Vec<EditSel>,
    gap: Option<(TrackRef, i64, i64)>,
    chosen: (
        crate::bridge::Picked<ClipId>,
        crate::bridge::Picked<vidcut_project::model::CueId>,
    ),
    trim_open: bool,
    transition: Option<(TrackRef, i64)>,
    transition_menu: Option<bool>,
    ruler_menu: Option<bool>,
    range_menu: Option<bool>,
    fade_dialog: Option<fades::FadeDialog>,
    fade_in_frames: bool,
    transition_frames: Option<(TrackRef, i64, i64)>,
    transition_color: Option<(TrackRef, i64, [u8; 3], egui::Id)>,
    transition_values: Option<(TrackRef, i64, PictureTransition)>,
    clip_menu: Option<(bool, ClipId)>,
    keys: Vec<(ClipId, i64)>,
    keys_copied: Option<ClipId>,
    key_menu: Option<(bool, ClipId, i64)>,
    elastic_key: Option<(ClipId, i64)>,
    elastic_view: Option<(vidcut_project::model::TimelineId, ClipId)>,
    clear_timing: Option<Vec<ClipId>>,
    scrub_sent: Option<i64>,
    swipe: Option<(f64, Instant)>,
    zoomed: Option<Instant>,
    board: board::Board,
    smart: smart::Idle,
    marker_dialog: Option<MarkerDialog>,
    duration_dialog: Option<String>,
    delete_track: Option<String>,
    speed_dialog: Option<SpeedDialog>,
    speed_ripple: bool,
    section_list: Option<SectionSpeed>,
    section_dialog: Option<SectionSpeed>,
    silence: Option<tools::SilenceDialog>,
    normalize: Option<crate::timeline::normalize::NormalizeDialog>,
    normalize_last: Option<crate::timeline::normalize::Choice>,
    batch_fades: Option<crate::timeline::batch_fades::BatchDialog>,
    batch_last: Option<crate::timeline::batch_fades::Settings>,
    track_naming: Option<(String, String)>,
    attributes: Option<crate::timeline::attributes::AttributesDialog>,
    paste_last: Option<crate::timeline::attributes::PasteChoice>,
    boring_dialog: Option<(f64, i64)>,
    dynamic: Option<tools::Dynamic>,
    tool: EditTool,
    tool_hold: Option<ToolHold>,
    rate_stretch_hold: Option<(Instant, bool)>,
    strip_drag: Option<(EditSel, i64)>,
    landing: Option<(i64, Instant, i64)>,
    heard: bool,
    layout: Option<Layout>,
    tracks: usize,
    rev: u64,
    sent_trim: Option<SentTrim>,
    enlarged: Option<String>,
    drag_cache: Option<DragPreviewCache>,
    cue_menu: Option<cues::CueMenu>,
    retime: Option<crate::timeline::retime::Retime>,
    project: Option<std::path::PathBuf>,
    takes: Option<takes::TakePanel>,
    stacked: stacked::StackedTimelines,
    follow_key: Option<FollowKey>,
    smart_switch: Option<crate::timeline::multicam::SmartSwitchDialog>,
    video_only: bool,
    audio_only: bool,
    source_controls: vidcut_commands::SourceControls,
    target: Option<String>,
    trim_anchor: Option<crate::timeline::trim_strips::TrimAnchor>,
    automation: crate::timeline::automation::AutomationView,
    index: crate::timeline::edit_index::IndexView,
    vca_tracks: vca_tracks::VcaTracksUi,
    title_thumbs: crate::library::title_browser::Thumbs,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self {
            title_thumbs: Default::default(),
            vca_tracks: Default::default(),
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
            zoomed: None,
            board: Board::default(),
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
            track_naming: None,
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
            drag_cache: None,
            cue_menu: None,
            retime: None,
            project: None,
            takes: None,
            stacked: stacked::StackedTimelines::default(),
            follow_key: None,
            smart_switch: Default::default(),
            video_only: Default::default(),
            audio_only: Default::default(),
            source_controls: Default::default(),
            target: Default::default(),
            trim_anchor: Default::default(),
            automation: Default::default(),
            index: Default::default(),
        }
    }
}

impl TimelineView {
    pub(crate) fn switch_project(&mut self, project: Option<std::path::PathBuf>) {
        *self = Self {
            options: std::mem::take(&mut self.options),
            snap_flipped: self.snap_flipped,
            ripple_flipped: false,
            fade_in_frames: self.fade_in_frames,
            normalize_last: self.normalize_last.take(),
            batch_last: self.batch_last.take(),
            heard: self.heard,
            zoomed: self.zoomed,
            board: std::mem::take(&mut self.board),
            target: self.target.take(),
            trim_anchor: self.trim_anchor.take(),
            smart_switch: self.smart_switch.take(),
            source_controls: std::mem::take(&mut self.source_controls),
            index: std::mem::take(&mut self.index),
            automation: std::mem::take(&mut self.automation),
            vca_tracks: std::mem::take(&mut self.vca_tracks),
            video_only: self.video_only,
            audio_only: self.audio_only,
            project,
            ..Self::default()
        };
    }

    pub(crate) fn settle_zoom(&mut self, ctx: &egui::Context) {
        let Some(zoomed) = self.zoomed else {
            return;
        };
        let left = SETTLE.saturating_sub(zoomed.elapsed());
        if left.is_zero() {
            self.flush_zoom();
        } else {
            ctx.request_repaint_after(left);
        }
    }

    pub(crate) fn flush_zoom(&mut self) {
        if self.zoomed.take().is_some() {
            self.options.save();
        }
    }

    pub(crate) fn set_edit(&mut self, e: Option<EditSel>) {
        self.gap = None;
        self.trim_open &= e.is_some();
        self.edit = e;
        self.edits.clear();
    }

    fn toggle_edit(&mut self, e: EditSel) {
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

    fn selected_edits(&self) -> Vec<EditSel> {
        self.edits.iter().copied().chain(self.edit).collect()
    }

    pub(crate) fn lead_edit(&self) -> Option<EditSel> {
        self.edit.or_else(|| self.edits.last().copied())
    }

    fn drag_moved(&mut self, sheet_id: &SheetId, p: &Arc<Project>) -> Option<Arc<Project>> {
        let Some(d) = &self.drag else {
            self.drag_cache = None;
            return None;
        };
        drag_moved_with(sheet_id, &mut self.drag_cache, p, &d.preview)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpeedDialog {
    percent: f64,
    pub(crate) reverse: bool,
    pub(crate) freeze: bool,
    ripple: bool,
    retime: ClipRetime,
    stretch: bool,
}

impl SpeedDialog {
    pub(crate) const PERCENT: std::ops::RangeInclusive<f64> =
        *Speed::RANGE.start() * 100.0..=*Speed::RANGE.end() * 100.0;

    pub(crate) fn of(speed: f64, ripple: bool) -> Self {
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

    pub(crate) fn set_percent(&mut self, percent: f64) {
        self.percent = percent.clamp(*Self::PERCENT.start(), *Self::PERCENT.end());
    }

    pub(crate) fn speed(&self) -> f64 {
        if self.freeze {
            0.0
        } else if self.reverse {
            -self.percent / 100.0
        } else {
            self.percent / 100.0
        }
    }

    pub(crate) fn params(&self, clips: &[ClipId], across: bool) -> Value {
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
struct SectionSpeed {
    clip: ClipId,
    at: i64,
    percent: f64,
    anchor: Rect,
}

#[derive(Debug, Clone)]
struct MarkerDialog {
    id: vidcut_project::model::MarkerId,
    name: String,
    note: String,
    keywords: String,
    color: String,
}

#[derive(Debug, Clone)]
struct Layout {
    upper_ruler: Rect,
    upper: Rows,
    upper_scale: Scale,
    lower_ruler: Rect,
    lower: Rows,
    lower_scale: Scale,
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
    vidcut_project::dirs::config().join("timeline.json")
}

impl Options {
    fn shown_flags(&self) -> u16 {
        (lookup::MARKER_COLORS.iter().enumerate())
            .filter(|(_, c)| !self.hidden_flags.iter().any(|h| h == *c))
            .fold(0, |shown, (i, _)| shown | 1 << i)
    }

    pub(crate) fn load() -> Self {
        std::fs::read_to_string(options_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub(super) fn save(&self) {
        if let Some(dir) = options_path().parent()
            && std::fs::create_dir_all(dir).is_ok()
        {
            let _ =
                vidcut_project::temp::write(&options_path(), json!(self).to_string().as_bytes());
        }
    }
}
