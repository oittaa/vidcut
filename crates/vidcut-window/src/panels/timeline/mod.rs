pub(crate) mod actions;
mod attributes;
mod batch_fades;
pub(crate) mod clipboard;
pub(crate) mod edit_index;
pub(crate) mod flags;
pub(crate) mod multicam;
mod normalize;
mod retime;
pub(crate) mod retime_process;
pub(crate) mod trim_strips;
pub(crate) mod vca_tracks;

pub(crate) mod automation;
pub(crate) mod board;
pub(crate) mod cues;
mod details;
pub(crate) mod dialogs;
mod drag;
pub(crate) mod edit_points;
pub(crate) mod edits;
pub(crate) mod fades;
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
pub(crate) mod view;
pub(crate) mod widgets;

use edit_points::{BORING_SECS, JUMP_FRAMES, SentTrim, ZOOM};
pub(crate) use edit_points::{EditSel, Side};
pub(crate) use edit_points::{audio_at_cut, edit_at_on, edit_points_on, repaint_in};
pub(crate) use edit_points::{
    audio_edge, audio_edit_at, edit_exists, gap_at, nearest_edit_on, ripples,
};
use geometry::{NEW_TRACK_STRIP, Rows, Snap};
use vidcut_project::model::SheetId;
pub(crate) use widgets::{header_button, icon};
pub(crate) use widgets::{label_line, track_color_menu};

use crate::frame::window::SETTLE;
pub(crate) use board::Board;
use eframe::egui;
use eframe::egui::Rect;
use geometry::Scale;
use gesture::{Drag, Gesture, Preview};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use vidcut_commands::EditTool;
pub(crate) use vidcut_commands::window_state::TimelineOptions as Options;
use vidcut_project::lookup;
use vidcut_project::model::{ClipId, PictureTransition, Project, TrackId};
use vidcut_settings::shortcuts::Action;

pub(crate) use actions::EditSource;
pub(crate) use geometry::RowTrack;

pub(crate) use vidcut_project::lookup::tracks::track_of_clip;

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
    pub(crate) fn new(drag: Drag, upper: bool) -> Self {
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
    resizing: Option<(TrackId, f32)>,
    placing_playhead: bool,
    drag: Option<ActiveDrag>,
    edit: Option<EditSel>,
    edits: Vec<EditSel>,
    gap: Option<(TrackId, i64, i64)>,
    chosen: (
        crate::bridge::Picked<ClipId>,
        crate::bridge::Picked<vidcut_project::model::CueId>,
    ),
    trim_open: bool,
    transition: Option<(TrackId, i64)>,
    transition_menu: Option<bool>,
    ruler_menu: Option<bool>,
    range_menu: Option<bool>,
    fade_dialog: Option<fades::FadeDialog>,
    fade_in_frames: bool,
    transition_frames: Option<(TrackId, i64, i64)>,
    transition_color: Option<(TrackId, i64, [u8; 3], egui::Id)>,
    transition_values: Option<(TrackId, i64, PictureTransition)>,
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
    delete_track: Option<RowTrack>,
    speed_dialog: Option<SpeedDialog>,
    speed_ripple: bool,
    section_list: Option<SectionSpeed>,
    section_dialog: Option<SectionSpeed>,
    silence: Option<tools::SilenceDialog>,
    normalize: Option<crate::panels::timeline::normalize::NormalizeDialog>,
    normalize_last: Option<crate::panels::timeline::normalize::Choice>,
    batch_fades: Option<crate::panels::timeline::batch_fades::BatchDialog>,
    batch_last: Option<crate::panels::timeline::batch_fades::Settings>,
    track_naming: Option<(RowTrack, String)>,
    attributes: Option<crate::panels::timeline::attributes::AttributesDialog>,
    paste_last: Option<crate::panels::timeline::attributes::PasteChoice>,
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
    enlarged: Option<TrackId>,
    drag_cache: Option<DragPreviewCache>,
    cue_menu: Option<cues::CueMenu>,
    retime: Option<crate::panels::timeline::retime::Retime>,
    project: Option<std::path::PathBuf>,
    takes: Option<takes::TakePanel>,
    stacked: stacked::StackedTimelines,
    follow_key: Option<FollowKey>,
    smart_switch: Option<crate::panels::timeline::multicam::SmartSwitchDialog>,
    video_only: bool,
    audio_only: bool,
    source_controls: vidcut_commands::SourceControls,
    targets: HashMap<SheetId, TrackId>,
    trim_anchor: Option<crate::panels::timeline::trim_strips::TrimAnchor>,
    automation: crate::panels::timeline::automation::AutomationView,
    index: crate::panels::timeline::edit_index::IndexView,
    vca_tracks: vca_tracks::VcaTracksUi,
    title_thumbs: crate::controls::title_thumbs::Thumbs,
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
            targets: Default::default(),
            trim_anchor: Default::default(),
            automation: Default::default(),
            index: Default::default(),
        }
    }
}

impl TimelineView {
    pub(crate) fn switch_project(&mut self, project: Option<std::path::PathBuf>) {
        self.index.clear_project_state();
        self.automation.clear_project_state();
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
            save_options(&self.options);
        }
    }

    pub(crate) fn set_edit(&mut self, e: Option<EditSel>) {
        self.gap = None;
        self.trim_open &= e.is_some();
        self.edit = e;
        self.edits.clear();
    }

    pub(crate) fn toggle_edit(&mut self, e: EditSel) {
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

    pub(crate) fn selected_edits(&self) -> Vec<EditSel> {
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

pub(crate) use crate::controls::speed::SpeedDialog;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SectionSpeed {
    pub(crate) clip: ClipId,
    pub(crate) at: i64,
    pub(crate) percent: f64,
    pub(crate) anchor: Rect,
}

#[derive(Debug, Clone)]
pub(crate) struct MarkerDialog {
    pub(crate) id: vidcut_project::model::MarkerId,
    pub(crate) name: String,
    pub(crate) note: String,
    pub(crate) keywords: String,
    pub(crate) color: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Layout {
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
pub(crate) const RING: f32 = 3.0;
const BADGE: f32 = 24.0;
pub(crate) const EDGE_GLOW: f32 = 0.68;

fn shown_flags(options: &Options) -> u16 {
    (lookup::MARKER_COLORS.iter().enumerate())
        .filter(|(_, c)| !options.hidden_flags.iter().any(|h| h == *c))
        .fold(0, |shown, (i, _)| shown | 1 << i)
}

pub(crate) fn load_options() -> Options {
    crate::bridge::ask().window_state().timeline
}

pub(crate) fn save_options(options: &Options) {
    crate::bridge::ask().save_timeline_options(options);
}

impl TimelineView {
    pub(crate) fn host_clear_timing_mut(&mut self) -> &mut Option<Vec<ClipId>> {
        &mut self.clear_timing
    }
    pub(crate) fn host_clip_menu_mut(&mut self) -> &mut Option<(bool, ClipId)> {
        &mut self.clip_menu
    }
    pub(crate) fn host_cue_menu(&self) -> &Option<cues::CueMenu> {
        &self.cue_menu
    }
    pub(crate) fn host_cue_menu_mut(&mut self) -> &mut Option<cues::CueMenu> {
        &mut self.cue_menu
    }
    pub(crate) fn host_drag(&self) -> &Option<ActiveDrag> {
        &self.drag
    }
    pub(crate) fn host_drag_mut(&mut self) -> &mut Option<ActiveDrag> {
        &mut self.drag
    }
    pub(crate) fn host_duration_dialog_mut(&mut self) -> &mut Option<String> {
        &mut self.duration_dialog
    }
    pub(crate) fn host_dynamic(&self) -> &Option<tools::Dynamic> {
        &self.dynamic
    }
    pub(crate) fn host_dynamic_mut(&mut self) -> &mut Option<tools::Dynamic> {
        &mut self.dynamic
    }
    pub(crate) fn host_edit(&self) -> &Option<EditSel> {
        &self.edit
    }
    pub(crate) fn host_edit_mut(&mut self) -> &mut Option<EditSel> {
        &mut self.edit
    }
    pub(crate) fn host_edits(&self) -> &Vec<EditSel> {
        &self.edits
    }
    pub(crate) fn host_edits_mut(&mut self) -> &mut Vec<EditSel> {
        &mut self.edits
    }
    pub(crate) fn cycle_edit_sides(&mut self) {
        for e in self.edits.iter_mut().chain(self.edit.as_mut()) {
            e.side = match e.side {
                Side::Both => Side::In,
                Side::In => Side::Out,
                Side::Out => Side::Both,
                Side::Audio => Side::Audio,
            };
        }
    }
    pub(crate) fn host_elastic_key(&self) -> &Option<(ClipId, i64)> {
        &self.elastic_key
    }
    pub(crate) fn host_elastic_view_mut(
        &mut self,
    ) -> &mut Option<(vidcut_project::model::TimelineId, ClipId)> {
        &mut self.elastic_view
    }
    pub(crate) fn host_follow_key_mut(&mut self) -> &mut Option<FollowKey> {
        &mut self.follow_key
    }
    pub(crate) fn host_gap(&self) -> &Option<(TrackId, i64, i64)> {
        &self.gap
    }
    pub(crate) fn host_gap_mut(&mut self) -> &mut Option<(TrackId, i64, i64)> {
        &mut self.gap
    }
    pub(crate) fn host_heard_mut(&mut self) -> &mut bool {
        &mut self.heard
    }
    pub(crate) fn host_landing(&self) -> &Option<(i64, Instant, i64)> {
        &self.landing
    }
    pub(crate) fn host_landing_mut(&mut self) -> &mut Option<(i64, Instant, i64)> {
        &mut self.landing
    }
    pub(crate) fn host_marker_dialog_mut(&mut self) -> &mut Option<MarkerDialog> {
        &mut self.marker_dialog
    }
    pub(crate) fn host_options(&self) -> &Options {
        &self.options
    }
    pub(crate) fn host_options_mut(&mut self) -> &mut Options {
        &mut self.options
    }
    pub(crate) fn host_section_dialog_mut(&mut self) -> &mut Option<SectionSpeed> {
        &mut self.section_dialog
    }
    pub(crate) fn host_section_list(&self) -> &Option<SectionSpeed> {
        &self.section_list
    }
    pub(crate) fn host_section_list_mut(&mut self) -> &mut Option<SectionSpeed> {
        &mut self.section_list
    }
    pub(crate) fn host_silence(&self) -> &Option<tools::SilenceDialog> {
        &self.silence
    }
    pub(crate) fn host_silence_mut(&mut self) -> &mut Option<tools::SilenceDialog> {
        &mut self.silence
    }
    pub(crate) fn host_snap_flipped_mut(&mut self) -> &mut bool {
        &mut self.snap_flipped
    }
    pub(crate) fn host_speed_dialog_mut(&mut self) -> &mut Option<SpeedDialog> {
        &mut self.speed_dialog
    }
    pub(crate) fn host_speed_ripple(&self) -> &bool {
        &self.speed_ripple
    }
    pub(crate) fn host_speed_ripple_mut(&mut self) -> &mut bool {
        &mut self.speed_ripple
    }
    pub(crate) fn host_strip_drag(&self) -> &Option<(EditSel, i64)> {
        &self.strip_drag
    }
    pub(crate) fn host_track_naming(&self) -> &Option<(RowTrack, String)> {
        &self.track_naming
    }
    pub(crate) fn host_track_naming_mut(&mut self) -> &mut Option<(RowTrack, String)> {
        &mut self.track_naming
    }
    pub(crate) fn host_transition(&self) -> &Option<(TrackId, i64)> {
        &self.transition
    }
    pub(crate) fn host_transition_mut(&mut self) -> &mut Option<(TrackId, i64)> {
        &mut self.transition
    }
    pub(crate) fn host_transition_menu_mut(&mut self) -> &mut Option<bool> {
        &mut self.transition_menu
    }
    pub(crate) fn host_trim_open(&self) -> &bool {
        &self.trim_open
    }
    pub(crate) fn host_trim_open_mut(&mut self) -> &mut bool {
        &mut self.trim_open
    }
}
