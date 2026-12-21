use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vidcut_project::model::SheetId;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Layout as EguiLayout, Pos2, Rect,
    RichText, Sense, Stroke, StrokeKind, pos2, vec2,
};
use egui_phosphor::regular as icon;
use serde_json::json;
use vidcut_commands::{
    ClipRef, EditCommand, EditCopy, EditPaste, GuiPanel, MediaCommand, OneOrMany, Page, PoolSet,
    ProjectCommand, Request, SelectionSet, StackedTimelineAction, TimelineCommand, TimelineRef,
    ViewerLoad, WindowCommand,
};
use vidcut_project::model::{
    ClipId, Project, SheetKey, TimelineId, TrackClip, TrackId, TrackSlot, TrackView,
};
use vidcut_project::time::TimeSpec;

use super::board::Shown;
use super::geometry::{
    Heights, Hit, NEW_TRACK_STRIP, RowTrack, Rows, SNAP_PX, Scale, Snap, hit_rows,
};
use super::gesture::HELD_FRAME;
use super::paint::{self, Assets, Look};
use super::{HEADER, LEAST_ROW, LOWER_RULER, ZOOM, cues, repaint_in};
use crate::bridge;
use crate::bridge::{
    Picked, PlayerId, StackedPaneState, StackedTimelinesChange, StackedTimelinesState,
};
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
use vidcut_project::lookup;

pub(crate) use crate::controls::theme::ACTIVE_ORANGE;
pub(super) const SOURCE_BLUE: Color32 = theme::SOLO_SAFE;
pub(super) const TAB_BAR_H: f32 = 24.0;
const SPLITTER_H: f32 = 5.0;
const MIN_PANE_H: f32 = 90.0;
const WHEEL_ZOOM_POINTS: f32 = 200.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct StackedPane {
    pub(super) tabs: Vec<Option<TimelineId>>,
    pub(super) active_tab: usize,
    pub(super) scroll: f64,
    pub(super) ppf: f64,
    pub(super) rows_lift: f32,
}

impl StackedPane {
    pub(super) fn new(timeline: Option<TimelineId>, ppf: f64) -> Self {
        Self {
            tabs: vec![timeline],
            ppf,
            ..Self::default()
        }
    }

    pub(super) fn selected(&self) -> Option<TimelineId> {
        self.tabs.get(self.active_tab).copied().flatten()
    }
}

#[derive(Debug, Clone)]
pub(super) struct PaneGeo {
    pub(super) pane: Option<usize>,
    pub(super) timeline: Option<TimelineId>,
    pub(super) read_only: bool,
    pub(super) body: Rect,
    pub(super) content: Rect,
    pub(super) rows: Rows,
    pub(super) scale: Scale,
}

#[derive(Debug, Clone)]
pub(super) struct CrossDrag {
    pub(super) source_timeline: TimelineId,
    pub(super) from_source: bool,
    pub(super) clips: Vec<ClipId>,
    pub(super) lead_track: TrackSlot,
    pub(super) grab_offset: i64,
    pub(super) len: i64,
}

#[derive(Debug, Clone)]
pub(super) struct TabDropSlot {
    pub(super) pane: usize,
    pub(super) index: usize,
    pub(super) x: f32,
    pub(super) bar: Rect,
}

#[derive(Debug, Clone)]
pub(super) struct ActiveCrossPreview {
    pub(super) pane: usize,
    pub(super) track: Option<TrackId>,
    pub(super) at: i64,
    pub(super) len: i64,
}

pub(super) struct PendingOpen {
    pub(super) from: Option<TimelineId>,
    pub(super) want: TimelineId,
    pub(super) answer: Option<crate::bridge::Answer>,
}

impl std::fmt::Debug for PendingOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingOpen")
            .field("from", &self.from)
            .field("want", &self.want)
            .field("has_answer", &self.answer.is_some())
            .finish()
    }
}

#[derive(Debug, Default)]
pub(crate) struct StackedTimelines {
    pub(super) panes: Vec<StackedPane>,
    pub(super) active_pane: usize,
    pub(crate) weights: Vec<f32>,
    pub(super) source_open: bool,
    pub(super) source_scroll: f64,
    pub(super) source_ppf: f64,
    pub(super) source_rows_lift: f32,
    pub(super) source_selection: Picked<ClipId>,
    pub(super) source_focused: bool,
    pub(super) tab_drag: Option<(usize, usize)>,
    pub(super) cross_drag: Option<CrossDrag>,
    pub(super) active_cross_preview: Option<ActiveCrossPreview>,
    pub(super) last_open: Option<TimelineId>,
    pub(super) last_open_seq: u64,
    pub(super) pending_open: Option<PendingOpen>,
    pub(super) project: Option<PathBuf>,
    pub(super) geos: Vec<PaneGeo>,
    pub(super) tab_slots: Vec<TabDropSlot>,
    pub(crate) highlighted_timeline: Option<TimelineId>,
    pub(super) resizing_split: Option<(usize, f32, f32, f32)>,
}

impl StackedTimelines {
    pub(super) fn find_timeline(&self, id: TimelineId) -> Option<(usize, usize)> {
        for (pi, pane) in self.panes.iter().enumerate() {
            for (ti, tab) in pane.tabs.iter().enumerate() {
                if *tab == Some(id) {
                    return Some((pi, ti));
                }
            }
        }
        None
    }

    pub(crate) fn active_timeline(&self) -> Option<TimelineId> {
        self.panes
            .get(self.active_pane)
            .and_then(StackedPane::selected)
    }

    pub(crate) fn has_source_selection(&self) -> bool {
        !self.source_selection.is_empty()
    }

    pub(super) fn sync(
        &mut self,
        p: &Project,
        path: Option<&Path>,
        ppf: f64,
        stacked_mode: bool,
        open_seq: u64,
    ) {
        if self.project.as_deref() != path {
            self.panes.clear();
            self.active_pane = 0;
            self.weights.clear();
            self.source_open = false;
            self.source_scroll = 0.0;
            self.source_ppf = ppf;
            self.source_rows_lift = 0.0;
            self.source_selection.clear();
            self.source_focused = false;
            self.tab_drag = None;
            self.cross_drag = None;
            self.active_cross_preview = None;
            self.last_open = None;
            self.last_open_seq = open_seq;
            self.pending_open = None;
            self.highlighted_timeline = None;
            self.project = path.map(Path::to_path_buf);
        }
        if self.source_ppf <= 0.0 {
            self.source_ppf = ppf;
        }
        let valid: HashSet<TimelineId> = p.timelines.iter().map(|t| t.id).collect();
        let mut seen: HashSet<TimelineId> = HashSet::new();
        for pane in &mut self.panes {
            let mut kept = Vec::with_capacity(pane.tabs.len());
            let mut active = pane.active_tab;
            for (i, tab) in pane.tabs.drain(..).enumerate() {
                let keep = match tab {
                    None => true,
                    Some(id) if valid.contains(&id) && seen.insert(id) => {
                        kept.push(Some(id));
                        false
                    }
                    Some(_) => {
                        if i < active {
                            active = active.saturating_sub(1);
                        }
                        false
                    }
                };
                if keep {
                    kept.push(None);
                }
            }
            pane.tabs = kept;
            pane.active_tab = if pane.tabs.is_empty() {
                0
            } else {
                active.min(pane.tabs.len() - 1)
            };
        }
        let mut pi = 0;
        while pi < self.panes.len() {
            if self.panes[pi].tabs.is_empty() {
                if self.panes.len() > 1 {
                    self.panes.remove(pi);
                    if pi < self.active_pane {
                        self.active_pane -= 1;
                    }
                    continue;
                }
                self.panes[pi].tabs.push(None);
                self.panes[pi].active_tab = 0;
            }
            pi += 1;
        }
        if self.panes.is_empty() {
            let first = p.open_id();
            self.panes.push(StackedPane::new(first, ppf));
            self.active_pane = 0;
            self.last_open = first;
            self.last_open_seq = open_seq;
            return;
        }
        self.active_pane = self.active_pane.min(self.panes.len() - 1);
        let open = p.open_id();
        let mut reconcile = false;
        if let Some(pending) = self.pending_open.as_mut() {
            let reply = pending
                .answer
                .as_ref()
                .and_then(crate::bridge::Answer::take);
            match reply {
                Some(Err(_)) => {
                    self.pending_open = None;
                    reconcile = true;
                }
                Some(Ok(_)) => {
                    pending.answer = None;
                }
                None => {}
            }
        }
        if let Some(pending) = &self.pending_open {
            if !valid.contains(&pending.want) {
                self.pending_open = None;
                reconcile = true;
            } else if open == Some(pending.want) {
                self.last_open = open;
                self.last_open_seq = open_seq;
                self.pending_open = None;
                return;
            } else if open == pending.from && open_seq == self.last_open_seq {
                return;
            } else {
                self.pending_open = None;
                reconcile = true;
            }
        }
        if reconcile || open != self.last_open || open_seq != self.last_open_seq {
            self.last_open = open;
            self.last_open_seq = open_seq;
            if let Some(id) = open {
                if let Some((found_p, found_t)) = self.find_timeline(id) {
                    self.active_pane = found_p;
                    self.panes[found_p].active_tab = found_t;
                } else {
                    let pane = &mut self.panes[self.active_pane];
                    let active_is_empty =
                        pane.tabs.get(pane.active_tab).is_some_and(Option::is_none);
                    if active_is_empty || !stacked_mode {
                        if let Some(slot) = pane.tabs.get_mut(pane.active_tab) {
                            *slot = Some(id);
                        }
                    } else {
                        pane.tabs.push(Some(id));
                        pane.active_tab = pane.tabs.len() - 1;
                    }
                }
            }
        }
    }

    pub(super) fn add_tab(&mut self, pane: usize) -> Option<usize> {
        let p = self.panes.get_mut(pane)?;
        p.tabs.push(None);
        p.active_tab = p.tabs.len() - 1;
        Some(p.active_tab)
    }

    fn strip_other_occurrences(
        &mut self,
        id: TimelineId,
        mut keep: (usize, usize),
    ) -> (usize, usize) {
        let mut pi = 0;
        while pi < self.panes.len() {
            let mut ti = 0;
            while ti < self.panes[pi].tabs.len() {
                if (pi, ti) != keep && self.panes[pi].tabs[ti] == Some(id) {
                    self.panes[pi].tabs.remove(ti);
                    if pi == keep.0 && ti < keep.1 {
                        keep.1 -= 1;
                    }
                    if ti < self.panes[pi].active_tab {
                        self.panes[pi].active_tab -= 1;
                    }
                    if self.panes[pi].tabs.is_empty() {
                        if self.panes.len() > 1 {
                            self.panes.remove(pi);
                            if pi < keep.0 {
                                keep.0 -= 1;
                            }
                            if pi < self.active_pane {
                                self.active_pane -= 1;
                            } else if self.active_pane >= self.panes.len() {
                                self.active_pane = self.panes.len() - 1;
                            }
                            break;
                        }
                        self.panes[pi].tabs.push(None);
                        self.panes[pi].active_tab = 0;
                    } else {
                        let last = self.panes[pi].tabs.len() - 1;
                        self.panes[pi].active_tab = self.panes[pi].active_tab.min(last);
                    }
                    continue;
                }
                ti += 1;
            }
            if pi < self.panes.len() && !self.panes[pi].tabs.is_empty() {
                pi += 1;
            }
        }
        keep
    }

    pub(super) fn set_tab(
        &mut self,
        pane: usize,
        tab: usize,
        timeline: TimelineId,
    ) -> Option<TimelineId> {
        if pane >= self.panes.len() || tab >= self.panes[pane].tabs.len() {
            return None;
        }
        let (pi, ti) = self.strip_other_occurrences(timeline, (pane, tab));
        self.panes[pi].tabs[ti] = Some(timeline);
        self.panes[pi].active_tab = ti;
        self.active_pane = pi;
        self.source_focused = false;
        Some(timeline)
    }

    pub(super) fn open_or_focus(
        &mut self,
        timeline: TimelineId,
        pane: Option<usize>,
        tab: Option<usize>,
    ) -> Option<TimelineId> {
        if let Some(ti) = tab {
            let pi = pane.unwrap_or(self.active_pane);
            return self.set_tab(pi, ti, timeline);
        }
        if let Some((pi, ti)) = self.find_timeline(timeline) {
            self.active_pane = pi;
            self.panes[pi].active_tab = ti;
            self.source_focused = false;
            return Some(timeline);
        }
        let pi = pane.unwrap_or(self.active_pane).min(self.panes.len() - 1);
        let p = &mut self.panes[pi];
        if p.tabs.get(p.active_tab).is_some_and(Option::is_none) {
            p.tabs[p.active_tab] = Some(timeline);
        } else {
            p.tabs.push(Some(timeline));
            p.active_tab = p.tabs.len() - 1;
        }
        self.active_pane = pi;
        self.source_focused = false;
        Some(timeline)
    }

    pub(super) fn activate(&mut self, pane: usize, tab: Option<usize>) -> Option<TimelineId> {
        if self.panes.is_empty() {
            return None;
        }
        self.active_pane = pane.min(self.panes.len() - 1);
        if let Some(t) = tab {
            let last = self.panes[self.active_pane].tabs.len().saturating_sub(1);
            self.panes[self.active_pane].active_tab = t.min(last);
        }
        self.source_focused = false;
        self.active_timeline()
    }

    pub(super) fn close_tab(&mut self, pane: usize, tab: usize) -> Option<TimelineId> {
        if pane >= self.panes.len() || tab >= self.panes[pane].tabs.len() {
            return None;
        }
        self.panes[pane].tabs.remove(tab);
        if self.panes[pane].tabs.is_empty() {
            if self.panes.len() > 1 {
                self.panes.remove(pane);
                if pane < self.active_pane {
                    self.active_pane -= 1;
                } else if self.active_pane >= self.panes.len() {
                    self.active_pane = self.panes.len() - 1;
                }
                self.weights.clear();
            } else {
                self.panes[pane].tabs.push(None);
                self.panes[pane].active_tab = 0;
            }
        } else {
            if tab < self.panes[pane].active_tab {
                self.panes[pane].active_tab -= 1;
            }
            let last = self.panes[pane].tabs.len() - 1;
            self.panes[pane].active_tab = self.panes[pane].active_tab.min(last);
        }
        self.active_timeline()
    }

    pub(super) fn close_other_tabs(&mut self, pane: usize, keep_tab: usize) -> Option<TimelineId> {
        if pane >= self.panes.len() || keep_tab >= self.panes[pane].tabs.len() {
            return None;
        }
        let kept = self.panes[pane].tabs[keep_tab];
        self.panes[pane].tabs = vec![kept];
        self.panes[pane].active_tab = 0;
        self.active_timeline()
    }

    pub(super) fn move_tab(
        &mut self,
        from_pane: usize,
        from_tab: usize,
        mut to_pane: usize,
        mut to_tab: usize,
    ) -> Option<TimelineId> {
        if from_pane >= self.panes.len()
            || to_pane >= self.panes.len()
            || from_tab >= self.panes[from_pane].tabs.len()
        {
            return None;
        }
        if from_pane == to_pane {
            let len = self.panes[from_pane].tabs.len();
            let item = self.panes[from_pane].tabs.remove(from_tab);
            if from_tab < to_tab {
                to_tab = to_tab.saturating_sub(1);
            }
            let at = to_tab.min(len - 1);
            self.panes[from_pane].tabs.insert(at, item);
            self.panes[from_pane].active_tab = at;
            self.active_pane = from_pane;
            self.source_focused = false;
            return self.active_timeline();
        }
        let item = self.panes[from_pane].tabs.remove(from_tab);
        if self.panes[from_pane].tabs.is_empty() {
            if self.panes.len() > 1 {
                self.panes.remove(from_pane);
                if from_pane < to_pane {
                    to_pane -= 1;
                }
                if from_pane < self.active_pane {
                    self.active_pane -= 1;
                }
                self.weights.clear();
            } else {
                self.panes[from_pane].tabs.push(None);
                self.panes[from_pane].active_tab = 0;
            }
        } else {
            if from_tab < self.panes[from_pane].active_tab {
                self.panes[from_pane].active_tab -= 1;
            }
            let last = self.panes[from_pane].tabs.len() - 1;
            self.panes[from_pane].active_tab = self.panes[from_pane].active_tab.min(last);
        }
        let at = to_tab.min(self.panes[to_pane].tabs.len());
        self.panes[to_pane].tabs.insert(at, item);
        self.panes[to_pane].active_tab = at;
        self.active_pane = to_pane;
        self.source_focused = false;
        self.active_timeline()
    }

    pub(super) fn add_pane(&mut self, timeline: Option<TimelineId>, ppf: f64) {
        if let Some(id) = timeline {
            let sentinel = (usize::MAX, usize::MAX);
            let _ = self.strip_other_occurrences(id, sentinel);
        }
        self.panes.push(StackedPane::new(timeline, ppf));
        self.weights.clear();
    }

    pub(super) fn close_pane(&mut self, pane: usize) -> Result<Option<TimelineId>, String> {
        if self.panes.len() <= 1 {
            return Err("At least one timeline pane stays open".into());
        }
        if pane >= self.panes.len() {
            return Err(format!("No timeline pane {pane}"));
        }
        self.panes.remove(pane);
        if pane < self.active_pane {
            self.active_pane -= 1;
        } else if self.active_pane >= self.panes.len() {
            self.active_pane = self.panes.len() - 1;
        }
        self.weights.clear();
        Ok(self.active_timeline())
    }

    pub(super) fn state(&self, source_timeline: Option<TimelineId>) -> StackedTimelinesState {
        StackedTimelinesState {
            active_pane: self.active_pane,
            panes: self
                .panes
                .iter()
                .map(|p| StackedPaneState {
                    tabs: p.tabs.clone(),
                    active_tab: p.active_tab,
                })
                .collect(),
            source_open: self.source_open,
            source_timeline,
        }
    }
}

pub(super) fn alphabetical_timelines(p: &Project) -> Vec<(TimelineId, String)> {
    let mut out: Vec<(TimelineId, String)> =
        p.timelines.iter().map(|t| (t.id, t.name.clone())).collect();
    out.sort_by(|a, b| {
        a.1.to_lowercase()
            .cmp(&b.1.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    out
}

pub(super) fn project_for_timeline(p: &Project, id: TimelineId) -> Option<Project> {
    if p.open_id() == Some(id) && p.compound_path.is_empty() {
        return Some(p.clone());
    }
    let mut view = p.clone();
    let open = Request::Timeline(TimelineCommand::TimelineOpen {
        timeline: id.into(),
    });
    bridge::ask().preview(&mut view, &[open]).ok()?;
    Some(view)
}

pub(super) fn shift_track_clips(clips: &mut [TrackClip], from_lead: TrackSlot, to_lead: TrackSlot) {
    if from_lead.kind != to_lead.kind {
        return;
    }
    let delta = to_lead.number as i32 - from_lead.number as i32;
    if delta == 0 {
        return;
    }
    let kind = to_lead.kind;
    for tc in clips.iter_mut() {
        if tc.track.kind == kind
            && let Some(slot) =
                TrackSlot::new(kind, (tc.track.number as i32 + delta).max(1) as usize)
        {
            tc.track = slot;
        }
    }
}

pub(super) fn rescale_frames(
    frames: i64,
    from: vidcut_project::time::Rational,
    to: vidcut_project::time::Rational,
) -> i64 {
    if from == to {
        frames
    } else {
        vidcut_project::time::rescale(frames, from, to)
    }
}

fn split_heights(total: f32, count: usize, weights: &mut Vec<f32>) -> Vec<f32> {
    if count == 0 {
        return Vec::new();
    }
    if weights.len() != count || weights.iter().any(|w| !w.is_finite() || *w <= 0.0) {
        *weights = vec![1.0 / count as f32; count];
    } else {
        let sum: f32 = weights.iter().sum();
        if sum > 0.0 {
            for w in weights.iter_mut() {
                *w /= sum;
            }
        }
    }
    let usable = (total - SPLITTER_H * count.saturating_sub(1) as f32).max(count as f32);
    weights.iter().map(|w| usable * *w).collect()
}

fn tab_name(p: &Project, id: Option<TimelineId>) -> String {
    match id {
        Some(id) => p
            .find_timeline(id)
            .map_or_else(|| id.to_string(), |t| t.name.clone()),
        None => "Select Timeline".to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn target_drop_position(
    geo: &PaneGeo,
    p: &Project,
    sheet_id: &SheetId,
    pos: Pos2,
    grab_offset: i64,
    lead_track: TrackSlot,
    snapping: bool,
    playhead: Option<i64>,
) -> Option<(TrackSlot, Option<TrackId>, i64)> {
    if !geo.body.contains(pos) {
        return None;
    }
    let raw = (geo.scale.frame(pos.x).round() as i64 - grab_offset).max(0);
    let at = if snapping {
        let mut snap = Snap::default();
        snap.playhead = playhead;
        let near = snap.snap(p, sheet_id, raw, &geo.scale, SNAP_PX);
        near.unwrap_or(raw).max(0)
    } else {
        raw
    };
    let tracks = p.tracks(sheet_id);
    let hit = geo
        .rows
        .at(pos.y)
        .and_then(|r| r.track.track())
        .and_then(|id| tracks.by_id(id))
        .map(|t| (TrackSlot::of(t), t.id))
        .filter(|(slot, _)| slot.kind == lead_track.kind);
    let (slot, id) = match hit {
        Some((slot, id)) => (slot, Some(id)),
        None => (lead_track, tracks.id_of_slot(lead_track)),
    };
    Some((slot, id, at))
}

impl Workspace {
    pub(crate) fn stacked_active(&self) -> bool {
        self.desk.page == Page::Edit
            && (self.timeline.options.stacked_timelines
                || (self.timeline.stacked.source_open
                    && self.snap.loaded_source_timeline().is_some()))
    }

    pub(crate) fn source_timeline_focused(&self) -> bool {
        self.desk.page == Page::Edit
            && self.timeline.stacked.source_open
            && self.timeline.stacked.source_focused
            && self.snap.loaded_source_timeline().is_some()
    }

    pub(crate) fn active_tab_empty(&self) -> bool {
        self.stacked_active() && self.timeline.stacked.active_timeline().is_none()
    }

    pub(crate) fn open_timeline_from_ui(&mut self, id: TimelineId) {
        if self.stacked_active() {
            let prev = self.timeline.stacked.active_pane;
            self.timeline.save_active_view();
            let want = self.timeline.stacked.open_or_focus(id, None, None);
            if self.timeline.stacked.active_pane != prev {
                self.timeline.load_active_view();
            }
            self.sync_open_timeline(want);
        } else {
            self.send_request(Request::Timeline(TimelineCommand::TimelineOpen {
                timeline: TimelineRef::Id(id),
            }));
        }
    }

    pub(crate) fn stacked_state(&self) -> StackedTimelinesState {
        let src = self.snap.loaded_source_timeline().map(|t| t.id);
        self.timeline.stacked.state(src)
    }

    pub(super) fn sync_stacked(&mut self, p: &Project) {
        let ppf = self.timeline.options.ppf;
        let stacked_mode = self.timeline.options.stacked_timelines;
        let had_panes = !self.timeline.stacked.panes.is_empty()
            && self.timeline.stacked.project.as_deref()
                == self.snap.project.as_ref().map(|s| s.path.as_path());
        if had_panes {
            self.timeline.save_active_view();
        }
        let path = self.snap.project.as_ref().map(|s| s.path.as_path());
        let open_seq = self.snap.timeline_open_seq;
        self.timeline
            .stacked
            .sync(p, path, ppf, stacked_mode, open_seq);
        if self.timeline.stacked.source_open && self.snap.loaded_source_timeline().is_none() {
            self.timeline.stacked.source_open = false;
            self.timeline.stacked.source_selection.clear();
            self.timeline.stacked.source_focused = false;
        }
        if had_panes {
            self.timeline.load_active_view();
        } else {
            self.timeline.save_active_view();
        }
    }

    fn sync_open_timeline(&mut self, want: Option<TimelineId>) {
        let Some(id) = want else { return };
        let open_now = self.project().and_then(Project::open_id);
        let same = self
            .project()
            .is_some_and(|p| p.open_id() == Some(id) && p.compound_path.is_empty());
        if same {
            self.timeline.stacked.last_open = Some(id);
            self.timeline.stacked.pending_open = None;
        } else {
            let answer =
                self.send_request_answered(Request::Timeline(TimelineCommand::TimelineOpen {
                    timeline: TimelineRef::Id(id),
                }));
            self.timeline.stacked.pending_open = Some(PendingOpen {
                from: open_now,
                want: id,
                answer: Some(answer),
            });
        }
    }

    pub(super) fn activate_stacked_pane(&mut self, pane: usize, tab: Option<usize>) {
        let prev = self.timeline.stacked.active_pane;
        self.timeline.save_active_view();
        let want = self.timeline.stacked.activate(pane, tab);
        if self.timeline.stacked.active_pane != prev {
            self.timeline.load_active_view();
        }
        self.sync_open_timeline(want);
    }

    pub(crate) fn toggle_source_timeline_view(&mut self) {
        if self.snap.loaded_source_timeline().is_none() {
            self.say("Load a timeline to the Source Viewer first");
            return;
        }
        self.timeline.stacked.source_open = !self.timeline.stacked.source_open;
        if !self.timeline.stacked.source_open {
            self.timeline.stacked.source_focused = false;
            self.timeline.stacked.source_selection.clear();
        }
        self.timeline.stacked.weights.clear();
    }

    pub(crate) fn open_timeline_with_source_viewer(&mut self, id: TimelineId) {
        self.send_request(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
            timeline: Some(TimelineRef::Id(id)),
            ..Default::default()
        })));
        self.timeline.stacked.source_open = true;
        self.timeline.stacked.source_selection.clear();
        self.timeline.stacked.weights.clear();
    }

    pub(super) fn find_timeline_in_pool(
        &mut self,
        sheet_id: &SheetId,
        id: TimelineId,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let bin = self
            .project()
            .and_then(|p| p.find_timeline(id))
            .map(|t| t.bin.clone())
            .ok_or_else(|| format!("No timeline {id}"))?;
        self.show_panel(sheet_id, GuiPanel::Media, ctx);
        self.pool.clear_search();
        self.timeline.stacked.highlighted_timeline = Some(id);
        self.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
            bin: Some(bin),
            ..Default::default()
        })));
        Ok(())
    }

    pub(crate) fn copy_source_timeline_selection(&mut self, ctx: &egui::Context) -> bool {
        if !self.source_timeline_focused() || self.timeline.stacked.source_selection.is_empty() {
            return false;
        }
        let Some(tl_id) = self.snap.loaded_source_timeline().map(|t| t.id) else {
            return false;
        };
        let clips = self.timeline.stacked.source_selection.clone();
        let copy_clips = clips.iter().copied().map(ClipRef::Id).collect();
        if let Some(p) = self.project()
            && let Some(src) = project_for_timeline(p, tl_id)
            && let Ok(data) = lookup::copy_clips(&src, &src.open_sheet(), &clips)
        {
            ctx.copy_text(json!(data).to_string());
        }
        self.send_request(Request::Edit(EditCommand::EditCopy(EditCopy {
            clips: Some(OneOrMany::Many(copy_clips)),
            timeline: Some(TimelineRef::Id(tl_id)),
            ..Default::default()
        })));
        true
    }

    pub(crate) fn apply_stacked_action(
        &mut self,
        sheet_id: &SheetId,
        change: StackedTimelinesChange,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let p = self
            .project()
            .cloned()
            .ok_or_else(|| "Open a project first".to_string())?;
        self.sync_stacked(&p);
        let prev_active = self.timeline.stacked.active_pane;
        self.timeline.save_active_view();
        let resolve_tl = |q: &vidcut_commands::TimelineRef| -> Result<TimelineId, String> {
            lookup::timelines::find(&p, q).map_err(|e| e.message)
        };
        let pane = change.pane.unwrap_or(self.timeline.stacked.active_pane);
        match change.action {
            StackedTimelineAction::AddTab => {
                if pane >= self.timeline.stacked.panes.len() {
                    return Err(format!("No timeline pane {pane}"));
                }
                self.timeline.stacked.add_tab(pane);
            }
            StackedTimelineAction::OpenTab => {
                let q = change
                    .timeline
                    .as_ref()
                    .ok_or_else(|| "open_tab needs `timeline`".to_string())?;
                let id = resolve_tl(q)?;
                if pane >= self.timeline.stacked.panes.len() {
                    return Err(format!("No timeline pane {pane}"));
                }
                if let Some(ti) = change.tab
                    && ti >= self.timeline.stacked.panes[pane].tabs.len()
                {
                    return Err(format!("No tab {ti} in pane {pane}"));
                }
                let want = self
                    .timeline
                    .stacked
                    .open_or_focus(id, change.pane, change.tab);
                self.sync_open_timeline(want);
            }
            StackedTimelineAction::Activate => {
                if pane >= self.timeline.stacked.panes.len() {
                    return Err(format!("No timeline pane {pane}"));
                }
                if let Some(ti) = change.tab
                    && ti >= self.timeline.stacked.panes[pane].tabs.len()
                {
                    return Err(format!("No tab {ti} in pane {pane}"));
                }
                self.activate_stacked_pane(pane, change.tab);
            }
            StackedTimelineAction::CloseTab => {
                if pane >= self.timeline.stacked.panes.len() {
                    return Err(format!("No timeline pane {pane}"));
                }
                let tab = change
                    .tab
                    .unwrap_or(self.timeline.stacked.panes[pane].active_tab);
                if tab >= self.timeline.stacked.panes[pane].tabs.len() {
                    return Err(format!("No tab {tab} in pane {pane}"));
                }
                let want = self.timeline.stacked.close_tab(pane, tab);
                self.sync_open_timeline(want);
            }
            StackedTimelineAction::CloseOthers => {
                if pane >= self.timeline.stacked.panes.len() {
                    return Err(format!("No timeline pane {pane}"));
                }
                let tab = change
                    .tab
                    .unwrap_or(self.timeline.stacked.panes[pane].active_tab);
                if tab >= self.timeline.stacked.panes[pane].tabs.len() {
                    return Err(format!("No tab {tab} in pane {pane}"));
                }
                let want = self.timeline.stacked.close_other_tabs(pane, tab);
                self.sync_open_timeline(want);
            }
            StackedTimelineAction::MoveTab => {
                if pane >= self.timeline.stacked.panes.len() {
                    return Err(format!("No timeline pane {pane}"));
                }
                let tab = change
                    .tab
                    .unwrap_or(self.timeline.stacked.panes[pane].active_tab);
                if tab >= self.timeline.stacked.panes[pane].tabs.len() {
                    return Err(format!("No tab {tab} in pane {pane}"));
                }
                let to_pane = change.to_pane.unwrap_or(pane);
                if to_pane >= self.timeline.stacked.panes.len() {
                    return Err(format!("No timeline pane {to_pane}"));
                }
                let to_tab = change
                    .to_tab
                    .unwrap_or(self.timeline.stacked.panes[to_pane].tabs.len());
                let want = self.timeline.stacked.move_tab(pane, tab, to_pane, to_tab);
                self.sync_open_timeline(want);
            }
            StackedTimelineAction::AddPane => {
                let id = change.timeline.as_ref().map(resolve_tl).transpose()?;
                let ppf = self.timeline.options.ppf;
                self.timeline.stacked.add_pane(id, ppf);
                if !self.timeline.options.stacked_timelines {
                    self.timeline.options.stacked_timelines = true;
                    super::save_options(&self.timeline.options);
                }
            }
            StackedTimelineAction::ClosePane => {
                let want = self.timeline.stacked.close_pane(pane)?;
                self.sync_open_timeline(want);
            }
            StackedTimelineAction::FindInPool => {
                let id = match change.timeline.as_ref() {
                    Some(q) => resolve_tl(q)?,
                    None => self
                        .timeline
                        .stacked
                        .active_timeline()
                        .ok_or_else(|| "No timeline in active tab".to_string())?,
                };
                self.find_timeline_in_pool(sheet_id, id, ctx)?;
            }
            StackedTimelineAction::SourceTimeline => {
                let want = change.source.unwrap_or(!self.timeline.stacked.source_open);
                if want {
                    if let Some(q) = change.timeline.as_ref() {
                        let id = resolve_tl(q)?;
                        self.open_timeline_with_source_viewer(id);
                    } else if self.snap.loaded_source_timeline().is_some() {
                        self.timeline.stacked.source_open = true;
                        self.timeline.stacked.weights.clear();
                    } else {
                        return Err("Load a timeline to the Source Viewer first".into());
                    }
                } else {
                    self.timeline.stacked.source_open = false;
                    self.timeline.stacked.source_focused = false;
                    self.timeline.stacked.source_selection.clear();
                    self.timeline.stacked.weights.clear();
                }
            }
        }
        if self.timeline.stacked.active_pane != prev_active {
            self.timeline.load_active_view();
        }
        Ok(())
    }

    pub(super) fn cross_pane_drop_from_active(
        &mut self,
        p: &Project,
        sheet_id: &SheetId,
        clips: &[ClipId],
        from_track: TrackId,
        (grab, len): (f64, i64),
        (pos, released): (Pos2, bool),
    ) -> bool {
        if !self.stacked_active() {
            return false;
        }
        let active = self.timeline.stacked.active_pane;
        let Some(lead_track) = p.tracks(sheet_id).by_id(from_track).map(TrackSlot::of) else {
            return false;
        };
        let target = self
            .timeline
            .stacked
            .geos
            .iter()
            .find(|g| !g.read_only && g.pane != Some(active) && g.body.contains(pos))
            .cloned();
        let Some(geo) = target else {
            self.timeline.stacked.active_cross_preview = None;
            return false;
        };
        let (Some(dst_pane), Some(dst_id)) = (geo.pane, geo.timeline) else {
            self.timeline.stacked.active_cross_preview = None;
            return false;
        };
        let Some(dst_proj) = project_for_timeline(p, dst_id) else {
            self.timeline.stacked.active_cross_preview = None;
            return false;
        };
        let dst_playhead = self.snap.playheads.get(&SheetKey::from(dst_id)).copied();
        let dst_grab = rescale_frames(grab.round() as i64, p.fps(), dst_proj.fps());
        let dst_len = rescale_frames(len, p.fps(), dst_proj.fps()).max(1);
        let Some((dst_track, dst_track_id, dst_at)) = target_drop_position(
            &geo,
            &dst_proj,
            &dst_proj.open_sheet(),
            pos,
            dst_grab,
            lead_track,
            self.timeline.snapping(),
            dst_playhead,
        ) else {
            self.timeline.stacked.active_cross_preview = None;
            return false;
        };
        if released {
            self.timeline.stacked.active_cross_preview = None;
            if let Ok(mut copied) = lookup::copy_clips(p, sheet_id, clips) {
                let compounds = lookup::compound::copied_compounds(p, &copied);
                shift_track_clips(&mut copied, lead_track, dst_track);
                self.commit_cross_pane_drop(
                    p,
                    dst_pane,
                    dst_id,
                    copied,
                    compounds,
                    p.fps(),
                    dst_at,
                );
            }
        } else {
            self.timeline.stacked.active_cross_preview = Some(ActiveCrossPreview {
                pane: dst_pane,
                track: dst_track_id,
                at: dst_at,
                len: dst_len,
            });
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_cross_pane_drop(
        &mut self,
        p: &Project,
        dst_pane: usize,
        dst_id: TimelineId,
        copied: Vec<TrackClip>,
        compounds: Vec<vidcut_project::model::Compound>,
        src_fps: vidcut_project::time::Rational,
        dst_at: i64,
    ) {
        let prev = self.timeline.stacked.active_pane;
        self.timeline.save_active_view();
        let _ = self.timeline.stacked.activate(dst_pane, None);
        if self.timeline.stacked.active_pane != prev {
            self.timeline.load_active_view();
        }
        let named: Vec<_> = compounds
            .iter()
            .map(vidcut_project::model::Compound::to_named)
            .collect();
        let paste = EditPaste {
            clips: Some(copied),
            compounds: named,
            fps: Some(src_fps),
            at: Some(TimeSpec::Frames(dst_at)),
            insert: false,
            exact_tracks: true,
            ..Default::default()
        };
        let same = p.open_id() == Some(dst_id) && p.compound_path.is_empty();
        if same {
            self.timeline.stacked.last_open = Some(dst_id);
            self.timeline.stacked.pending_open = None;
            self.send_request(Request::Edit(EditCommand::EditPaste(paste)));
        } else {
            let open_now = p.open_id();
            let answer = self.send_request_answered(Request::Project(ProjectCommand::Apply {
                commands: vec![
                    Request::Timeline(TimelineCommand::TimelineOpen {
                        timeline: TimelineRef::Id(dst_id),
                    }),
                    Request::Edit(EditCommand::EditPaste(paste)),
                ],
                label: None,
            }));
            self.timeline.stacked.pending_open = Some(PendingOpen {
                from: open_now,
                want: dst_id,
                answer: Some(answer),
            });
        }
    }

    pub(super) fn stacked_timeline_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        full: Rect,
    ) {
        self.sync_stacked(p);
        let source_tl = self
            .timeline
            .stacked
            .source_open
            .then(|| self.snap.loaded_source_timeline().map(|t| t.id))
            .flatten();
        let editable_count = self.timeline.stacked.panes.len();
        let total_panes = editable_count + usize::from(source_tl.is_some());
        if total_panes == 0 {
            return;
        }
        let heights = split_heights(
            full.height(),
            total_panes,
            &mut self.timeline.stacked.weights,
        );
        let mut rects = Vec::with_capacity(total_panes);
        let mut y = full.top();
        for (i, h) in heights.iter().enumerate() {
            let bottom = if i + 1 == total_panes {
                full.bottom()
            } else {
                (y + h).min(full.bottom())
            };
            rects.push(Rect::from_min_max(
                pos2(full.left(), y),
                pos2(full.right(), bottom),
            ));
            y = bottom + SPLITTER_H;
        }
        self.pane_splitters(ui, &rects, full.height());

        let mut next_geos = Vec::with_capacity(total_panes);
        self.timeline.stacked.tab_slots.clear();
        let mut slot = 0;

        if let Some(src_id) = source_tl {
            let rect = rects[slot];
            slot += 1;
            let bar = Rect::from_min_size(rect.min, vec2(rect.width(), TAB_BAR_H));
            let body = Rect::from_min_max(pos2(rect.left(), bar.bottom()), rect.max);
            self.timeline.source_tab_bar(ui, p, src_id, bar);
            if let Some(geo) = self.source_timeline_pane(ui, p, src_id, body) {
                next_geos.push(geo);
            }
        }

        let active_pane = self.timeline.stacked.active_pane;
        for pi in 0..editable_count {
            let rect = rects[slot + pi];
            let bar = Rect::from_min_size(rect.min, vec2(rect.width(), TAB_BAR_H));
            let body = Rect::from_min_max(pos2(rect.left(), bar.bottom()), rect.max);
            self.editable_tab_bar(ui, p, sheet_id, pi, bar);
            let selected = self
                .timeline
                .stacked
                .panes
                .get(pi)
                .and_then(StackedPane::selected);
            if pi == active_pane {
                if let Some(id) = selected {
                    if ui.input(|i| i.pointer.any_pressed())
                        && ui
                            .input(|i| i.pointer.interact_pos())
                            .is_some_and(|pos| body.contains(pos))
                    {
                        self.timeline.stacked.source_focused = false;
                    }
                    let active_p = if p.open_id() == Some(id) {
                        p.clone()
                    } else {
                        project_for_timeline(p, id)
                            .map(Arc::new)
                            .unwrap_or_else(|| p.clone())
                    };
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(body)
                            .id_salt(("stacked-active", pi)),
                    );
                    self.timeline_pane_body(&active_p.open_sheet(), &mut child, &active_p, body);
                    if let Some(layout) = self.timeline.layout.clone() {
                        let content =
                            Rect::from_min_max(pos2(body.left() + HEADER, body.top()), body.max);
                        next_geos.push(PaneGeo {
                            pane: Some(pi),
                            timeline: Some(id),
                            read_only: false,
                            body,
                            content,
                            rows: layout.lower,
                            scale: layout.lower_scale,
                        });
                    }
                } else {
                    self.empty_stacked_pane(ui, p, pi, body);
                    self.run_empty_pane_drag(ui);
                }
            } else if let Some(id) = selected {
                if let Some(geo) = self.inactive_timeline_pane(ui, p, pi, id, body) {
                    next_geos.push(geo);
                }
            } else {
                self.empty_stacked_pane(ui, p, pi, body);
            }
        }

        self.timeline.stacked.geos = next_geos;
        if self.timeline.drag.is_none() {
            self.timeline.stacked.active_cross_preview = None;
        }
        self.timeline.paint_active_cross_preview(ui);
        self.run_tab_drag(ui, p);
        self.run_cross_drag(ui, p);
    }

    fn pane_splitters(&mut self, ui: &mut egui::Ui, rects: &[Rect], total_h: f32) {
        let c = theme::colors();
        let locked = self.pages.locked();
        if locked {
            self.timeline.stacked.resizing_split = None;
        }
        for i in 0..rects.len().saturating_sub(1) {
            let strip = Rect::from_min_max(
                pos2(rects[i].left(), rects[i].bottom()),
                pos2(rects[i].right(), rects[i + 1].top()),
            );
            let sense = if locked {
                Sense::hover()
            } else {
                Sense::drag()
            };
            let resp = ui.interact(strip, ui.scope_id().with(("stacked-split", i)), sense);
            let lit = !locked && (resp.hovered() || resp.dragged());
            ui.painter()
                .rect_filled(strip, 0.0, if lit { c.accent } else { c.panel_dark });
            if lit {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            if !locked
                && resp.drag_started()
                && let Some(press) = ui.input(|inp| inp.pointer.press_origin())
                && i + 1 < self.timeline.stacked.weights.len()
            {
                self.timeline.stacked.resizing_split = Some((
                    i,
                    press.y,
                    self.timeline.stacked.weights[i],
                    self.timeline.stacked.weights[i + 1],
                ));
            }
            if !locked
                && resp.dragged()
                && let Some((idx, y0, w0, w1)) = self.timeline.stacked.resizing_split
                && idx == i
                && let Some(pos) = resp.interact_pointer_pos()
                && total_h > 0.0
            {
                let pair = w0 + w1;
                let min_w = (MIN_PANE_H / total_h).min(pair * 0.4);
                let delta = (pos.y - y0) / total_h;
                let next0 = (w0 + delta).clamp(min_w, (pair - min_w).max(min_w));
                if idx + 1 < self.timeline.stacked.weights.len() {
                    self.timeline.stacked.weights[idx] = next0;
                    self.timeline.stacked.weights[idx + 1] = (pair - next0).max(0.05);
                }
            }
            if resp.drag_stopped() {
                self.timeline.stacked.resizing_split = None;
            }
        }
    }

    fn editable_tab_bar(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        pi: usize,
        bar: Rect,
    ) {
        let c = theme::colors();
        let active_pane = pi == self.timeline.stacked.active_pane;
        ui.painter().rect_filled(bar, 0.0, c.panel_dark);
        let underline = if active_pane {
            Stroke::new(2.0, ACTIVE_ORANGE)
        } else {
            Stroke::new(1.0, c.line)
        };
        ui.painter()
            .hline(bar.x_range(), bar.bottom() - 1.0, underline);

        let pane_count = self.timeline.stacked.panes.len();
        let Some(pane) = self.timeline.stacked.panes.get(pi).cloned() else {
            return;
        };
        let all_timelines = alphabetical_timelines(p);
        let ctx = ui.ctx().clone();

        let mut action: Option<BarClick> = None;
        let mut slots = Vec::new();
        let inner = bar.shrink2(vec2(4.0, 0.0));
        let right_w = if pane_count > 1 { 56.0 } else { 28.0 };
        let tabs_rect = Rect::from_min_max(
            inner.min,
            pos2((inner.right() - right_w).max(inner.left()), inner.bottom()),
        );
        let right_rect = Rect::from_min_max(pos2(tabs_rect.right(), inner.top()), inner.max);

        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(tabs_rect)
                .id_salt(("stacked-tabs", pi)),
            |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for (ti, tl_id) in pane.tabs.iter().enumerate() {
                        let is_selected = ti == pane.active_tab;
                        let title = tab_name(p, *tl_id);
                        let fill = if is_selected { c.panel } else { c.panel_dark };
                        let text_color = if is_selected && active_pane {
                            ACTIVE_ORANGE
                        } else if is_selected {
                            c.text
                        } else {
                            c.text_dim
                        };
                        let tab_frame = egui::Frame::NONE
                            .fill(fill)
                            .corner_radius(CornerRadius {
                                nw: 3,
                                ne: 3,
                                sw: 0,
                                se: 0,
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if is_selected && active_pane {
                                    ACTIVE_ORANGE
                                } else {
                                    c.line
                                },
                            ))
                            .inner_margin(egui::Margin::symmetric(5, 2));
                        let group = tab_frame.show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(icon::X).size(10.0).color(c.text_dim),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("Close Timeline")
                                    .clicked()
                                {
                                    action = Some(BarClick::CloseTab(ti));
                                }
                                let lbl = ui.add(
                                    egui::Label::new(
                                        RichText::new(&title).color(text_color).strong(),
                                    )
                                    .sense(Sense::click_and_drag()),
                                );
                                if lbl.clicked() {
                                    action = Some(BarClick::Activate(ti));
                                }
                                if lbl.middle_clicked() {
                                    action = Some(BarClick::CloseTab(ti));
                                }
                                if lbl.drag_started() {
                                    self.timeline.stacked.tab_drag = Some((pi, ti));
                                }
                                lbl.context_menu(|ui| {
                                    if ui.button("Close Timeline").clicked() {
                                        action = Some(BarClick::CloseTab(ti));
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(
                                            pane.tabs.len() > 1,
                                            egui::Button::new("Close All Other Timelines"),
                                        )
                                        .clicked()
                                    {
                                        action = Some(BarClick::CloseOthers(ti));
                                        ui.close();
                                    }
                                    if let Some(id) = *tl_id {
                                        ui.separator();
                                        if ui.button("Rename Timeline…").clicked() {
                                            action = Some(BarClick::Rename(id, title.clone()));
                                            ui.close();
                                        }
                                        if ui.button("Find Timeline in Media Pool").clicked() {
                                            action = Some(BarClick::FindInPool(id));
                                            ui.close();
                                        }
                                        if ui.button("Duplicate Timeline").clicked() {
                                            action = Some(BarClick::Duplicate(id));
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui.button("Load Timeline to Source Viewer").clicked() {
                                            action = Some(BarClick::LoadSource(id));
                                            ui.close();
                                        }
                                        if ui
                                            .button("Open in Timeline with Source Viewer")
                                            .clicked()
                                        {
                                            action = Some(BarClick::OpenSource(id));
                                            ui.close();
                                        }
                                    }
                                });
                                ui.menu_button(
                                    RichText::new(icon::CARET_DOWN).size(10.0).color(text_color),
                                    |ui| {
                                        for &(id, ref name) in &all_timelines {
                                            let here = *tl_id == Some(id);
                                            if ui.selectable_label(here, name).clicked() {
                                                action = Some(BarClick::Pick(ti, id));
                                                ui.close();
                                            }
                                        }
                                    },
                                );
                            });
                        });
                        let r = group.response.rect;
                        slots.push(TabDropSlot {
                            pane: pi,
                            index: ti,
                            x: r.left(),
                            bar,
                        });
                        if ti + 1 == pane.tabs.len() {
                            slots.push(TabDropSlot {
                                pane: pi,
                                index: ti + 1,
                                x: r.right(),
                                bar,
                            });
                        }
                    }
                    if ui
                        .add(egui::Button::new(RichText::new(icon::PLUS).size(11.0)).frame(false))
                        .on_hover_text("Add Timeline Tab")
                        .clicked()
                    {
                        action = Some(BarClick::AddTab);
                    }
                });
            },
        );
        self.timeline.stacked.tab_slots.extend(slots);

        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(right_rect)
                .id_salt(("stacked-pane-controls", pi)),
            |ui| {
                ui.with_layout(EguiLayout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if pane_count > 1
                        && ui
                            .add(egui::Button::new(RichText::new(icon::X).size(11.0)).frame(false))
                            .on_hover_text("Close Timeline")
                            .clicked()
                    {
                        action = Some(BarClick::ClosePane);
                    }
                    if ui
                        .add(egui::Button::new(RichText::new(icon::PLUS).size(12.0)).frame(false))
                        .on_hover_text("Add Timeline")
                        .clicked()
                    {
                        action = Some(BarClick::AddPane);
                    }
                });
            },
        );

        let prev_active = self.timeline.stacked.active_pane;
        match action {
            Some(BarClick::Activate(ti)) => self.activate_stacked_pane(pi, Some(ti)),
            Some(BarClick::CloseTab(ti)) => {
                self.timeline.save_active_view();
                let want = self.timeline.stacked.close_tab(pi, ti);
                if self.timeline.stacked.active_pane != prev_active {
                    self.timeline.load_active_view();
                }
                self.sync_open_timeline(want);
            }
            Some(BarClick::CloseOthers(ti)) => {
                let want = self.timeline.stacked.close_other_tabs(pi, ti);
                self.sync_open_timeline(want);
            }
            Some(BarClick::Pick(ti, id)) => {
                self.timeline.save_active_view();
                let want = self.timeline.stacked.set_tab(pi, ti, id);
                if self.timeline.stacked.active_pane != prev_active {
                    self.timeline.load_active_view();
                }
                self.sync_open_timeline(want);
            }
            Some(BarClick::AddTab) => {
                self.timeline.stacked.add_tab(pi);
                self.activate_stacked_pane(pi, None);
            }
            Some(BarClick::AddPane) => {
                let ppf = self.timeline.options.ppf;
                self.timeline.stacked.add_pane(None, ppf);
            }
            Some(BarClick::ClosePane) => {
                self.timeline.save_active_view();
                if let Ok(want) = self.timeline.stacked.close_pane(pi) {
                    if self.timeline.stacked.active_pane != prev_active {
                        self.timeline.load_active_view();
                    }
                    self.sync_open_timeline(want);
                }
            }
            Some(BarClick::Rename(id, name)) => {
                self.pool.rename_timeline(id, name);
            }
            Some(BarClick::FindInPool(id)) => {
                let _ = self.find_timeline_in_pool(sheet_id, id, &ctx);
            }
            Some(BarClick::Duplicate(id)) => {
                self.timeline.save_active_view();
                let _ = self.timeline.stacked.activate(pi, None);
                if self.timeline.stacked.active_pane != prev_active {
                    self.timeline.load_active_view();
                }
                self.send_request(Request::Timeline(TimelineCommand::TimelineDuplicate {
                    timeline: Some(TimelineRef::Id(id)),
                }));
            }
            Some(BarClick::LoadSource(id)) => {
                self.send_request(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                    timeline: Some(TimelineRef::Id(id)),
                    ..Default::default()
                })));
            }
            Some(BarClick::OpenSource(id)) => {
                self.open_timeline_with_source_viewer(id);
            }
            None => {}
        }
    }

    fn empty_stacked_pane(&mut self, ui: &mut egui::Ui, p: &Project, pi: usize, body: Rect) {
        let c = theme::colors();
        ui.painter().rect_filled(body, 0.0, c.panel);
        let resp = ui.interact(
            body,
            ui.scope_id().with(("stacked-empty", pi)),
            Sense::click(),
        );
        if resp.clicked() {
            self.activate_stacked_pane(pi, None);
        }
        let all = alphabetical_timelines(p);
        let tab = self
            .timeline
            .stacked
            .panes
            .get(pi)
            .map_or(0, |pane| pane.active_tab);
        let mut pick = None;
        let center = Rect::from_center_size(body.center(), vec2(150.0, 26.0));
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(center)
                .id_salt(("stacked-empty-menu", pi)),
            |ui| {
                ui.centered_and_justified(|ui| {
                    ui.menu_button("Select Timeline", |ui| {
                        for &(id, ref name) in &all {
                            if ui.button(name).clicked() {
                                pick = Some(id);
                                ui.close();
                            }
                        }
                    });
                });
            },
        );
        if let Some(id) = pick {
            let prev = self.timeline.stacked.active_pane;
            self.timeline.save_active_view();
            let want = self.timeline.stacked.set_tab(pi, tab, id);
            if self.timeline.stacked.active_pane != prev {
                self.timeline.load_active_view();
            }
            self.sync_open_timeline(want);
        }
    }

    fn source_timeline_pane(
        &mut self,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        id: TimelineId,
        body: Rect,
    ) -> Option<PaneGeo> {
        let view = project_for_timeline(p, id)?;
        let playhead = self.snap.source.position;
        let scroll = self.timeline.stacked.source_scroll;
        let ppf = self
            .timeline
            .stacked
            .source_ppf
            .clamp(*ZOOM.start(), *ZOOM.end());
        let lift = self.timeline.stacked.source_rows_lift;
        let selected = self.timeline.stacked.source_selection.clone();
        let (geo, out) = self.draw_secondary_pane(
            ui,
            &view,
            &view.open_sheet(),
            body,
            (scroll, ppf, lift),
            playhead,
            SOURCE_BLUE,
            &selected,
            "stacked-source-body",
            true,
            None,
            id,
        );
        self.timeline.stacked.source_scroll = out.scroll;
        self.timeline.stacked.source_ppf = out.ppf;
        self.timeline.stacked.source_rows_lift = out.lift;
        if let Some(seek_to) = out.ruler_seek {
            self.timeline.stacked.source_focused = true;
            self.seek(PlayerId::Source, seek_to, false);
        }
        if let Some((clip, add)) = out.clicked_clip {
            self.timeline.stacked.source_focused = true;
            let held = match add {
                true => self.timeline.stacked.source_selection.clone(),
                false => Picked::default(),
            };
            let group = if self.linked_selection() {
                lookup::linked::with_ties(&view, &view.open_sheet(), &[clip])
            } else {
                vec![clip]
            };
            self.timeline.stacked.source_selection = held.iter().copied().chain(group).collect();
        } else if out.clicked_empty {
            self.timeline.stacked.source_focused = true;
            self.timeline.stacked.source_selection.clear();
        }
        if let Some(drag) = out.started_drag {
            self.timeline.stacked.source_focused = true;
            self.timeline.stacked.cross_drag = Some(drag);
        }
        Some(geo)
    }

    fn inactive_timeline_pane(
        &mut self,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        pi: usize,
        id: TimelineId,
        body: Rect,
    ) -> Option<PaneGeo> {
        let view = project_for_timeline(p, id)?;
        let playhead = (self.snap.playheads.get(&SheetKey::from(id)).copied()).unwrap_or(0);
        let pane = self.timeline.stacked.panes.get(pi)?.clone();
        let empty = Picked::default();
        let (geo, out) = self.draw_secondary_pane(
            ui,
            &view,
            &view.open_sheet(),
            body,
            (
                pane.scroll,
                pane.ppf.clamp(*ZOOM.start(), *ZOOM.end()),
                pane.rows_lift,
            ),
            playhead,
            theme::colors().text_dim,
            &empty,
            ("stacked-inactive-body", pi),
            false,
            Some(pi),
            id,
        );
        if let Some(slot) = self.timeline.stacked.panes.get_mut(pi) {
            slot.scroll = out.scroll;
            slot.ppf = out.ppf;
            slot.rows_lift = out.lift;
        }
        if let Some(drag) = out.started_drag {
            self.timeline.stacked.cross_drag = Some(drag);
        } else if let Some(seek_to) = out.ruler_seek {
            self.activate_stacked_pane(pi, None);
            self.seek(PlayerId::Timeline, seek_to, false);
        } else if let Some((clip, _)) = out.clicked_clip {
            self.activate_stacked_pane(pi, None);
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::One(ClipRef::Id(clip))),
                    ..Default::default()
                },
            )));
        } else if out.clicked_empty {
            self.activate_stacked_pane(pi, None);
        }
        Some(geo)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_secondary_pane(
        &mut self,
        ui: &mut egui::Ui,
        view: &Project,
        sheet_id: &SheetId,
        body: Rect,
        (mut scroll, mut ppf, mut lift): (f64, f64, f32),
        playhead: i64,
        playhead_color: Color32,
        selected_ids: &Picked<ClipId>,
        salt: impl std::hash::Hash + std::fmt::Debug,
        read_only: bool,
        pane_idx: Option<usize>,
        timeline_id: TimelineId,
    ) -> (PaneGeo, SecondaryOut) {
        let content = Rect::from_min_max(pos2(body.left() + HEADER, body.top()), body.max);
        let ruler = Rect::from_min_size(content.min, vec2(content.width(), LOWER_RULER));
        let rows_area = Rect::from_min_max(pos2(content.left(), ruler.bottom() + 2.0), content.max);
        let scale = Scale::anchored(content.left(), scroll, ppf);
        let edit_height = |t: TrackView<'_>| self.timeline.row_height_for(Some(timeline_id), t);
        let rows = Rows::layout(
            view,
            sheet_id,
            rows_area,
            Heights {
                of: &edit_height,
                subtitle: self.subtitle_row(),
                fit: false,
            },
            LEAST_ROW,
            NEW_TRACK_STRIP,
            None,
            lift,
            false,
        );
        lift = lift.min(rows.overflow(NEW_TRACK_STRIP));
        let rows_clip = Rect::from_min_max(pos2(body.left(), rows.area.top()), body.max);

        let painter = ui.painter_at(body);
        let c = theme::colors();
        painter.rect_filled(body, 0.0, c.panel);
        painter.rect_filled(
            Rect::from_min_max(body.min, pos2(content.left() - 1.0, body.bottom())),
            0.0,
            c.panel_dark,
        );
        let rows_painter = painter.with_clip_rect(rows_clip.intersect(painter.clip_rect()));
        for row in &rows.rows {
            let band = Rect::from_min_max(
                pos2(body.left() + 1.0, row.rect.rect.top()),
                pos2(content.left() - 2.0, row.rect.rect.bottom()),
            );
            rows_painter.rect_filled(band, 2.0, c.panel);
            let label = row.track.place(view, sheet_id).unwrap_or_default();
            rows_painter.text(
                pos2(band.left() + 8.0, band.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(11.0),
                c.text_dim,
            );
        }
        let tiles = self.desk.tiles.take();
        let (waveforms, missing) = (self.snap.waveforms.clone(), self.snap.missing.clone());
        let transcribed = self.snap.transcribed.clone();
        let mut title_thumbs = std::mem::take(&mut self.timeline.title_thumbs);
        title_thumbs.begin_frame(ui.ctx(), &self.live);
        let empty_keys = Vec::new();
        let sheet = SheetKey::from(timeline_id);
        let assets = Assets {
            tiles: tiles.as_deref(),
            missing: &missing,
            transcribed: &transcribed,
            pool: &view.media,
            titles: &title_thumbs,
            sheet: Some(&sheet),
            keys: &empty_keys,
            audio_trim: None,
            sync: false,
            pointer: None,
            fading: None,
            elastic_view: None,
            hovered_media: None,
        };
        let look = self.look();
        let mut board = std::mem::take(&mut self.timeline.board);
        let shown = Shown {
            project: view,
            missing: &missing,
            transcribed: &transcribed,
            waveforms: &waveforms,
            picked: selected_ids,
            trims: None,
            paired: false,
        };
        let key = 1 + pane_idx.map_or(0, |pane| pane + 1);
        let mut stage = board.stage(sheet_id, ui.ctx(), key, &shown, false, look.wave.style);
        paint::ruler(
            &painter,
            ruler,
            &scale,
            view,
            sheet_id,
            None,
            None,
            false,
            stage.as_mut(),
        );
        let empty_cues = Picked::default();
        for row in &rows.rows {
            let Some(stage) = &mut stage else {
                continue;
            };
            if let Some(sub_id) = row.track.subtitle() {
                if let Some(s) = view.subtitle_by_id(sheet_id, sub_id) {
                    cues::paint_track(
                        &rows_painter,
                        &row.rect,
                        &scale,
                        s,
                        &view.speakers,
                        &empty_cues,
                        false,
                        &[],
                        stage,
                    );
                }
                continue;
            }
            let Some(t) = row
                .track
                .track()
                .and_then(|id| view.tracks(sheet_id).by_id(id))
            else {
                continue;
            };
            paint::track(
                &rows_painter,
                &row.rect,
                &scale,
                view,
                sheet_id,
                t,
                &assets,
                Look {
                    target: false,
                    ..look
                },
                &rows.bands,
                stage,
            );
        }
        self.desk.tiles = tiles;
        self.timeline.title_thumbs = title_thumbs;
        drop(stage);
        self.timeline.board = board;
        let bottom = rows.span().1.min(rows.area.bottom());
        if self.snap.show_playhead_shadow
            && let Some((a, b)) = paint::playhead_shadow_span(
                playhead as f64,
                self.snap.pre_playhead_shadow_frames,
                self.snap.post_playhead_shadow_frames,
            )
        {
            paint::playhead_shadow(&painter, scale.x(a), scale.x(b), ruler, bottom);
        }
        paint::playhead(
            &painter,
            scale.x(playhead as f64),
            ruler,
            bottom,
            playhead_color,
        );

        let resp = ui.interact(body, ui.scope_id().with(salt), Sense::click_and_drag());
        let mut out = SecondaryOut {
            scroll,
            ppf,
            lift,
            ..SecondaryOut::default()
        };

        if resp.hovered() {
            let (dy, dx, zoom_delta, ctrl, shift, hover) = ui.input(|i| {
                (
                    i.smooth_scroll_delta.y,
                    i.smooth_scroll_delta.x,
                    i.zoom_delta(),
                    i.modifiers.command || i.modifiers.ctrl,
                    i.modifiers.shift,
                    i.pointer.hover_pos(),
                )
            });
            if zoom_delta != 1.0 || (ctrl && dy != 0.0) {
                let factor = if zoom_delta != 1.0 {
                    f64::from(zoom_delta)
                } else {
                    2.0_f64.powf(f64::from(dy) / f64::from(WHEEL_ZOOM_POINTS))
                };
                let anchor_x = hover.map_or(content.center().x, |q| q.x);
                let anchor_f = scale.frame(anchor_x);
                ppf = (ppf * factor).clamp(*ZOOM.start(), *ZOOM.end());
                scroll = (anchor_f - f64::from(anchor_x - content.left()) / ppf).max(0.0);
            } else if shift || dx != 0.0 {
                let pan = if dx != 0.0 { dx } else { dy };
                scroll = (scroll - f64::from(pan) / ppf).max(0.0);
            } else if dy != 0.0 {
                lift = (lift - dy).clamp(0.0, rows.overflow(NEW_TRACK_STRIP));
            }
            out.scroll = scroll;
            out.ppf = ppf;
            out.lift = lift;
        }

        if let Some(pos) = resp.interact_pointer_pos() {
            let on_ruler = ruler.contains(pos);
            if on_ruler && (resp.clicked() || resp.dragged()) {
                out.ruler_seek = Some(scale.frame(pos.x).round().max(0.0) as i64);
            } else if resp.drag_started()
                && let Some(press) = ui.input(|i| i.pointer.press_origin())
                && !ruler.contains(press)
            {
                let (track, hit) = hit_rows(view, sheet_id, &rows, &scale, press);
                if let Hit::Clip(cid) = hit
                    && let Some(lead_track) = track
                        .and_then(RowTrack::track)
                        .and_then(|id| view.tracks(sheet_id).by_id(id))
                        .map(TrackSlot::of)
                    && let Some(c) = view.clip(sheet_id, cid)
                {
                    let mut clips = if read_only && selected_ids.contains(&cid) {
                        self.timeline.stacked.source_selection.to_vec()
                    } else if self.linked_selection() {
                        lookup::linked::with_ties(view, sheet_id, &[cid])
                    } else {
                        vec![cid]
                    };
                    if clips.is_empty() {
                        clips.push(cid);
                    }
                    let start = clips
                        .iter()
                        .filter_map(|&x| view.clip(sheet_id, x))
                        .map(|x| x.start)
                        .min()
                        .unwrap_or(c.start);
                    let end = clips
                        .iter()
                        .filter_map(|&x| view.clip(sheet_id, x))
                        .map(|c| c.end())
                        .max()
                        .unwrap_or(c.end());
                    out.started_drag = Some(CrossDrag {
                        source_timeline: timeline_id,
                        from_source: read_only,
                        clips,
                        lead_track,
                        grab_offset: (scale.frame(press.x).round() as i64 - start).max(0),
                        len: (end - start).max(1),
                    });
                }
            } else if resp.clicked() {
                let (_, hit) = hit_rows(view, sheet_id, &rows, &scale, pos);
                let add = ui.input(|i| i.modifiers.shift || i.modifiers.command);
                match hit {
                    Hit::Clip(cid) => out.clicked_clip = Some((cid, add)),
                    _ => out.clicked_empty = true,
                }
            }
        }

        let geo = PaneGeo {
            pane: pane_idx,
            timeline: Some(timeline_id),
            read_only,
            body,
            content,
            rows,
            scale: Scale::anchored(content.left(), out.scroll, out.ppf),
        };
        (geo, out)
    }

    fn run_tab_drag(&mut self, ui: &egui::Ui, p: &Project) {
        let Some((from_p, from_t)) = self.timeline.stacked.tab_drag else {
            return;
        };
        let (pos, released, escape) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.any_released(),
                i.key_pressed(Key::Escape),
            )
        });
        if escape {
            self.timeline.stacked.tab_drag = None;
            return;
        }
        let Some(pos) = pos else {
            if released {
                self.timeline.stacked.tab_drag = None;
            }
            return;
        };
        let best = self
            .timeline
            .stacked
            .tab_slots
            .iter()
            .filter(|s| s.bar.expand2(vec2(12.0, 10.0)).contains(pos))
            .min_by(|a, b| (a.x - pos.x).abs().total_cmp(&(b.x - pos.x).abs()))
            .cloned();
        if released {
            self.timeline.stacked.tab_drag = None;
            if let Some(slot) = best {
                let prev = self.timeline.stacked.active_pane;
                self.timeline.save_active_view();
                let want = self
                    .timeline
                    .stacked
                    .move_tab(from_p, from_t, slot.pane, slot.index);
                if self.timeline.stacked.active_pane != prev {
                    self.timeline.load_active_view();
                }
                self.sync_open_timeline(want);
            }
            return;
        }
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("stacked-tab-drag"),
        ));
        if let Some(slot) = &best {
            painter.vline(slot.x, slot.bar.y_range(), Stroke::new(2.5, ACTIVE_ORANGE));
        }
        let label = self
            .timeline
            .stacked
            .panes
            .get(from_p)
            .and_then(|pane| pane.tabs.get(from_t))
            .map(|&t| tab_name(p, t))
            .unwrap_or_default();
        let pill = Rect::from_min_size(pos + vec2(10.0, -10.0), vec2(120.0, 22.0));
        painter.rect_filled(pill, 4.0, theme::colors().panel_dark);
        painter.rect_stroke(
            pill,
            4.0,
            Stroke::new(1.0, ACTIVE_ORANGE),
            StrokeKind::Inside,
        );
        painter.text(
            pill.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(11.0),
            ACTIVE_ORANGE,
        );
        repaint_in(ui.ctx(), HELD_FRAME);
    }

    fn run_cross_drag(&mut self, ui: &egui::Ui, p: &Project) {
        let Some(drag) = self.timeline.stacked.cross_drag.clone() else {
            return;
        };
        let (pos, released, escape) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.any_released(),
                i.key_pressed(Key::Escape),
            )
        });
        if escape {
            self.timeline.stacked.cross_drag = None;
            return;
        }
        let Some(pos) = pos else {
            if released {
                self.timeline.stacked.cross_drag = None;
            }
            return;
        };
        let target = self
            .timeline
            .stacked
            .geos
            .iter()
            .find(|g| {
                !g.read_only
                    && g.body.contains(pos)
                    && (drag.from_source || g.timeline != Some(drag.source_timeline))
            })
            .cloned();
        if let Some(geo) = target
            && let (Some(dst_pane), Some(dst_id)) = (geo.pane, geo.timeline)
            && let Some(dst_proj) = project_for_timeline(p, dst_id)
        {
            let dst_playhead = if dst_pane == self.timeline.stacked.active_pane {
                Some(self.snap.timeline.position)
            } else {
                self.snap.playheads.get(&SheetKey::from(dst_id)).copied()
            };
            let src_fps = p
                .find_timeline(drag.source_timeline)
                .map_or(p.settings.fps, |t| t.sheet.fps);
            let dst_grab = rescale_frames(drag.grab_offset, src_fps, dst_proj.fps());
            let dst_len = rescale_frames(drag.len, src_fps, dst_proj.fps()).max(1);
            if let Some((dst_track, dst_track_id, dst_at)) = target_drop_position(
                &geo,
                &dst_proj,
                &dst_proj.open_sheet(),
                pos,
                dst_grab,
                drag.lead_track,
                self.timeline.snapping(),
                dst_playhead,
            ) {
                if released {
                    self.timeline.stacked.cross_drag = None;
                    if let Some(src_proj) = project_for_timeline(p, drag.source_timeline)
                        && let Ok(mut copied) =
                            lookup::copy_clips(&src_proj, &src_proj.open_sheet(), &drag.clips)
                    {
                        let compounds = lookup::compound::copied_compounds(&src_proj, &copied);
                        shift_track_clips(&mut copied, drag.lead_track, dst_track);
                        self.commit_cross_pane_drop(
                            p,
                            dst_pane,
                            dst_id,
                            copied,
                            compounds,
                            src_proj.fps(),
                            dst_at,
                        );
                    }
                    return;
                }
                paint_cross_drop_box(ui, &geo, dst_track_id, dst_at, dst_len);
                repaint_in(ui.ctx(), HELD_FRAME);
                return;
            }
        }
        if released {
            self.timeline.stacked.cross_drag = None;
            return;
        }
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("stacked-cross-pill"),
        ));
        let pill = Rect::from_min_size(pos + vec2(12.0, -10.0), vec2(96.0, 20.0));
        let border = if drag.from_source {
            SOURCE_BLUE
        } else {
            ACTIVE_ORANGE
        };
        painter.rect_filled(pill, 4.0, theme::colors().panel_dark);
        painter.rect_stroke(pill, 4.0, Stroke::new(1.0, border), StrokeKind::Inside);
        painter.text(
            pill.center(),
            Align2::CENTER_CENTER,
            format!("{} clip(s)", drag.clips.len()),
            FontId::proportional(11.0),
            theme::colors().text,
        );
        repaint_in(ui.ctx(), HELD_FRAME);
    }
}

fn paint_cross_drop_box(ui: &egui::Ui, geo: &PaneGeo, track: Option<TrackId>, at: i64, len: i64) {
    let y_range = track
        .and_then(|id| geo.rows.get_track(id))
        .map(|r| r.rect.rect.y_range())
        .unwrap_or_else(|| geo.rows.area.y_range());
    let x0 = geo.scale.xf(at).max(geo.content.left());
    let x1 = geo
        .scale
        .xf(at + len.max(1))
        .max(x0 + 6.0)
        .min(geo.content.right());
    let box_rect = Rect::from_x_y_ranges(x0..=x1, y_range);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("stacked-cross-drop"),
    ));
    painter.rect_filled(
        box_rect,
        3.0,
        Color32::from_rgba_unmultiplied(235, 130, 35, 65),
    );
    painter.rect_stroke(
        box_rect,
        3.0,
        Stroke::new(2.0, ACTIVE_ORANGE),
        StrokeKind::Inside,
    );
}

enum BarClick {
    Activate(usize),
    CloseTab(usize),
    CloseOthers(usize),
    Pick(usize, TimelineId),
    AddTab,
    AddPane,
    ClosePane,
    Rename(TimelineId, String),
    FindInPool(TimelineId),
    Duplicate(TimelineId),
    LoadSource(TimelineId),
    OpenSource(TimelineId),
}

#[derive(Default)]
struct SecondaryOut {
    scroll: f64,
    ppf: f64,
    lift: f32,
    ruler_seek: Option<i64>,
    clicked_clip: Option<(ClipId, bool)>,
    clicked_empty: bool,
    started_drag: Option<CrossDrag>,
}

impl crate::panels::timeline::TimelineView {
    fn save_active_view(&mut self) {
        if let Some(old) = self.stacked.panes.get_mut(self.stacked.active_pane) {
            old.scroll = self.scroll;
            old.ppf = self.options.ppf;
            old.rows_lift = self.rows_lift;
        }
    }

    fn load_active_view(&mut self) {
        if let Some(next) = self.stacked.panes.get(self.stacked.active_pane) {
            self.scroll = next.scroll;
            self.options.ppf = next.ppf;
            self.rows_lift = next.rows_lift;
        }
    }

    fn source_tab_bar(&mut self, ui: &mut egui::Ui, p: &Project, id: TimelineId, bar: Rect) {
        let c = theme::colors();
        ui.painter().rect_filled(bar, 0.0, c.panel_dark);
        ui.painter().hline(
            bar.x_range(),
            bar.bottom() - 1.0,
            Stroke::new(2.0, SOURCE_BLUE),
        );
        let name = tab_name(p, Some(id));
        let mut close_clicked = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(bar.shrink2(vec2(6.0, 0.0)))
                .id_salt("stacked-source-bar"),
            |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(icon::LOCK_SIMPLE).color(SOURCE_BLUE));
                    ui.label(RichText::new(name).strong().color(SOURCE_BLUE));
                    ui.label(dim("Source"));
                    ui.with_layout(EguiLayout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new(icon::X).frame(false))
                            .on_hover_text("Close Source Timeline")
                            .clicked()
                        {
                            close_clicked = true;
                        }
                    });
                });
            },
        );
        if close_clicked {
            self.stacked.source_open = false;
            self.stacked.source_focused = false;
            self.stacked.source_selection.clear();
            self.stacked.weights.clear();
        }
    }

    fn paint_active_cross_preview(&self, ui: &egui::Ui) {
        let Some(prev) = &self.stacked.active_cross_preview else {
            return;
        };
        let Some(geo) = self.stacked.geos.iter().find(|g| g.pane == Some(prev.pane)) else {
            return;
        };
        paint_cross_drop_box(ui, geo, prev.track, prev.at, prev.len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{NextIds, Settings};

    fn two_timeline_project() -> (Project, TimelineId, TimelineId) {
        let mut p = Project::new(Settings::default());
        let tl1 = p.new_timeline("Timeline 1".into(), String::new());
        let t1 = tl1.id;
        p.add_timeline(tl1);
        let tl2 = p.new_timeline("Alpha".into(), String::new());
        let t2 = tl2.id;
        p.add_timeline(tl2);
        bridge::given(
            &mut p,
            json!([{ "method": "timeline.open", "params": { "timeline": t1 } }]),
        );
        (p, t1, t2)
    }

    #[test]
    fn alphabetical_timelines_sorts_case_insensitively() {
        let mut p = Project::new(Settings::default());
        for name in ["Timeline 1", "zebra", "Alpha"] {
            let tl = p.new_timeline(name.into(), String::new());
            p.add_timeline(tl);
        }
        let names: Vec<String> = alphabetical_timelines(&p)
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        assert_eq!(names, vec!["Alpha", "Timeline 1", "zebra"]);
    }

    #[test]
    fn sync_opens_new_tab_and_focuses_existing_without_duplicates() {
        let (mut p, t1, t2) = two_timeline_project();
        let mut st = StackedTimelines::default();
        st.sync(&p, None, 4.0, true, 0);
        assert_eq!(st.panes.len(), 1);
        assert_eq!(st.panes[0].tabs, vec![Some(t1)]);

        bridge::given(
            &mut p,
            json!([{ "method": "timeline.open", "params": { "timeline": t2 } }]),
        );
        st.sync(&p, None, 4.0, true, 1);
        assert_eq!(st.panes[0].tabs, vec![Some(t1), Some(t2)]);
        assert_eq!(st.panes[0].active_tab, 1);

        bridge::given(
            &mut p,
            json!([{ "method": "timeline.open", "params": { "timeline": t1 } }]),
        );
        st.sync(&p, None, 4.0, true, 2);
        assert_eq!(st.panes[0].tabs, vec![Some(t1), Some(t2)]);
        assert_eq!(st.panes[0].active_tab, 0);
    }

    #[test]
    fn set_tab_enforces_uniqueness_across_panes() {
        let mut ids = NextIds::first();
        let (t1, t2) = (ids.alloc_timeline(), ids.alloc_timeline());
        let mut st = StackedTimelines::default();
        st.panes.push(StackedPane::new(Some(t1), 4.0));
        st.panes[0].tabs.push(Some(t2));
        st.add_pane(None, 4.0);

        let opened = st.set_tab(1, 0, t2);
        assert_eq!(opened, Some(t2));
        assert_eq!(st.panes[0].tabs, vec![Some(t1)]);
        assert_eq!(st.panes[1].tabs, vec![Some(t2)]);
        assert_eq!(st.active_pane, 1);
    }

    #[test]
    fn move_tab_reorders_within_and_across_panes() {
        let mut ids = NextIds::first();
        let (t1, t2, t3, t4) = (
            ids.alloc_timeline(),
            ids.alloc_timeline(),
            ids.alloc_timeline(),
            ids.alloc_timeline(),
        );
        let mut st = StackedTimelines::default();
        st.panes.push(StackedPane {
            tabs: vec![Some(t1), Some(t2), Some(t3)],
            active_tab: 0,
            scroll: 0.0,
            ppf: 4.0,
            rows_lift: 0.0,
        });
        st.move_tab(0, 0, 0, 3);
        assert_eq!(st.panes[0].tabs, vec![Some(t2), Some(t3), Some(t1)]);
        assert_eq!(st.panes[0].active_tab, 2);

        st.add_pane(Some(t4), 4.0);
        st.move_tab(0, 1, 1, 0);
        assert_eq!(st.panes[0].tabs, vec![Some(t2), Some(t1)]);
        assert_eq!(st.panes[1].tabs, vec![Some(t3), Some(t4)]);
        assert_eq!(st.active_pane, 1);
        assert_eq!(st.panes[1].active_tab, 0);
    }

    #[test]
    fn close_tab_and_close_other_tabs_update_state() {
        let mut ids = NextIds::first();
        let (t1, t2, t3) = (
            ids.alloc_timeline(),
            ids.alloc_timeline(),
            ids.alloc_timeline(),
        );
        let mut st = StackedTimelines::default();
        st.panes.push(StackedPane {
            tabs: vec![Some(t1), Some(t2), Some(t3)],
            active_tab: 1,
            scroll: 0.0,
            ppf: 4.0,
            rows_lift: 0.0,
        });
        st.close_other_tabs(0, 1);
        assert_eq!(st.panes[0].tabs, vec![Some(t2)]);
        assert_eq!(st.panes[0].active_tab, 0);

        st.close_tab(0, 0);
        assert_eq!(st.panes[0].tabs, vec![None]);
    }

    #[test]
    fn close_pane_refuses_last_pane() {
        let mut ids = NextIds::first();
        let (t1, t2) = (ids.alloc_timeline(), ids.alloc_timeline());
        let mut st = StackedTimelines::default();
        st.panes.push(StackedPane::new(Some(t1), 4.0));
        assert!(st.close_pane(0).is_err());

        st.add_pane(Some(t2), 4.0);
        let next = st.close_pane(1).expect("closes second pane");
        assert_eq!(st.panes.len(), 1);
        assert_eq!(next, Some(t1));
    }

    #[test]
    fn shift_track_clips_remaps_same_kind_only() {
        use vidcut_project::model::TrackKind;
        let clip: vidcut_project::model::Timed = serde_json::from_value(json!({
            "id": "c1",
            "media": "m1",
            "start": 0,
            "duration": 10,
            "source_in": 0,
            "video": true,
            "enabled": true
        }))
        .expect("clip json");
        let mut clips = vec![
            TrackClip {
                track: TrackSlot::MAIN,
                clip: clip.clone(),
                automation: Default::default(),
            },
            TrackClip {
                track: TrackSlot::new(TrackKind::Audio, 1).unwrap(),
                clip,
                automation: Default::default(),
            },
        ];
        shift_track_clips(
            &mut clips,
            TrackSlot::MAIN,
            TrackSlot::new(TrackKind::Video, 3).unwrap(),
        );
        assert_eq!(clips[0].track, TrackSlot::new(TrackKind::Video, 3).unwrap());
        assert_eq!(clips[1].track, TrackSlot::new(TrackKind::Audio, 1).unwrap());
    }

    #[test]
    fn pending_open_prevents_sync_from_snapping_back_before_snapshot_arrives() {
        let (mut p, t1, t2) = two_timeline_project();
        let mut st = StackedTimelines::default();
        st.sync(&p, None, 4.0, true, 0);
        st.add_pane(Some(t2), 4.0);
        assert_eq!(st.activate(1, None), Some(t2));
        st.pending_open = Some(PendingOpen {
            from: Some(t1),
            want: t2,
            answer: None,
        });

        st.sync(&p, None, 4.0, true, 0);
        assert_eq!(st.active_pane, 1);
        assert_eq!(st.pending_open.as_ref().map(|x| x.want), Some(t2));

        bridge::given(
            &mut p,
            json!([{ "method": "timeline.open", "params": { "timeline": t2 } }]),
        );
        st.sync(&p, None, 4.0, true, 1);
        assert_eq!(st.active_pane, 1);
        assert!(st.pending_open.is_none());
        assert_eq!(st.last_open, Some(t2));
        assert_eq!(st.last_open_seq, 1);
    }

    #[test]
    fn pending_open_clears_when_external_timeline_supersedes_it() {
        let (mut p, t1, t2) = two_timeline_project();
        let tl3 = p.new_timeline("Third".into(), String::new());
        let t3 = tl3.id;
        p.add_timeline(tl3);
        bridge::given(
            &mut p,
            json!([{ "method": "timeline.open", "params": { "timeline": t1 } }]),
        );

        let mut st = StackedTimelines::default();
        st.sync(&p, None, 4.0, true, 0);
        st.add_pane(Some(t2), 4.0);
        assert_eq!(st.activate(1, None), Some(t2));
        st.pending_open = Some(PendingOpen {
            from: Some(t1),
            want: t2,
            answer: None,
        });

        bridge::given(
            &mut p,
            json!([{ "method": "timeline.open", "params": { "timeline": t3 } }]),
        );
        st.sync(&p, None, 4.0, true, 1);
        assert!(st.pending_open.is_none());
        assert_eq!(st.last_open, Some(t3));
        assert_eq!(st.active_timeline(), Some(t3));
    }

    #[test]
    fn failed_pending_open_clears_and_restores_open_pane() {
        let (p, t1, t2) = two_timeline_project();
        let mut st = StackedTimelines::default();
        st.sync(&p, None, 4.0, true, 0);
        st.add_pane(Some(t2), 4.0);
        assert_eq!(st.activate(1, None), Some(t2));
        st.pending_open = Some(PendingOpen {
            from: Some(t1),
            want: t2,
            answer: Some(crate::bridge::Answer::settled(Err(
                vidcut_base::Error::invalid("track V1 is locked"),
            ))),
        });

        st.sync(&p, None, 4.0, true, 0);
        assert!(st.pending_open.is_none());
        assert_eq!(st.active_pane, 0);
        assert_eq!(st.active_timeline(), Some(t1));
    }

    #[test]
    fn explicit_timeline_open_seq_reopens_closed_active_tab() {
        let (p, t1, _t2) = two_timeline_project();
        let mut st = StackedTimelines::default();
        st.sync(&p, None, 4.0, true, 0);
        st.close_tab(0, 0);
        assert_eq!(st.active_timeline(), None);

        st.sync(&p, None, 4.0, true, 0);
        assert_eq!(st.active_timeline(), None);

        st.sync(&p, None, 4.0, true, 1);
        assert_eq!(st.active_timeline(), Some(t1));
        assert_eq!(st.last_open_seq, 1);
    }

    #[test]
    fn open_or_focus_honors_tab_when_pane_is_none() {
        let mut ids = NextIds::first();
        let (t1, t2) = (ids.alloc_timeline(), ids.alloc_timeline());
        let mut st = StackedTimelines::default();
        st.panes.push(StackedPane {
            tabs: vec![Some(t1), None],
            active_tab: 0,
            scroll: 0.0,
            ppf: 4.0,
            rows_lift: 0.0,
        });
        assert_eq!(st.open_or_focus(t2, None, Some(1)), Some(t2));
        assert_eq!(st.panes[0].tabs, vec![Some(t1), Some(t2)]);
        assert_eq!(st.panes[0].active_tab, 1);
    }

    #[test]
    fn rescale_frames_converts_between_mixed_timeline_rates() {
        let fps24 = vidcut_project::time::Rational::new(24, 1).expect("24");
        let fps60 = vidcut_project::time::Rational::new(60, 1).expect("60");
        assert_eq!(rescale_frames(24, fps24, fps60), 60);
        assert_eq!(rescale_frames(24, fps24, fps24), 24);
    }
}
