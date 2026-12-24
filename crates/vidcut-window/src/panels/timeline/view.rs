use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;
use std::time::Instant;
use vidcut_project::model::SheetId;

use eframe::egui::{self, CursorIcon, Rect, Sense, pos2};
use vidcut_commands::{ClipView, ScrollbarMode, TimelineOptions, ViewerBackground, WaveformStyle};
use vidcut_project::model::{ClipId, Project, TimelineId, TrackId, TrackKind, TrackView};

use super::geometry::{NEW_TRACK_STRIP, RowTrack};
use super::paint::Wave;
use super::{LEAST_ROW, LOWER_ROWS, LOWER_SUBTITLE, LOWER_SUBTITLE_MINIMIZED, Layout, Rows};
use crate::controls::number::slider;
use crate::panels::timeline::TimelineView;

const TALLEST_ROW: f32 = 300.0;
const ROWS: RangeInclusive<f32> = LEAST_ROW..=TALLEST_ROW;
const FIXED_AT: RangeInclusive<f32> = 0.1..=0.9;
const WAVE_ZOOM: RangeInclusive<f32> = 0.25..=8.0;
const WAVE_STEP: f32 = 1.25;
const WHEEL_HEIGHT: f32 = 0.25;
const DIVIDER: f32 = 3.0;
const PLAYHEAD_GRAB: f32 = 6.0;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TrackHeights {
    video: f32,
    audio: f32,
    tracks: HashMap<TrackId, f32>,
}

impl Default for TrackHeights {
    fn default() -> Self {
        Self {
            video: LOWER_ROWS[1],
            audio: LOWER_ROWS[2],
            tracks: HashMap::new(),
        }
    }
}

impl TrackHeights {
    fn of(&self, kind: TrackKind) -> f32 {
        match kind {
            TrackKind::Video => self.video,
            TrackKind::Audio => self.audio,
        }
    }

    pub(super) fn tracks(&self) -> &HashMap<TrackId, f32> {
        &self.tracks
    }
}

pub(crate) fn shown_key(p: &Project) -> Option<TimelineId> {
    p.place_compound().or_else(|| p.open_id())
}

pub(crate) struct ViewOptionOut {
    pub(crate) compare_offline: Option<vidcut_commands::OfflineCompare>,
    pub(crate) viewer_background: Option<ViewerBackground>,
}

impl TimelineView {
    pub(crate) fn shown_heights(&self, key: Option<TimelineId>) -> Option<&TrackHeights> {
        self.heights.get(&key?)
    }

    fn heights_mut(&mut self, key: Option<TimelineId>) -> Option<&mut TrackHeights> {
        Some(self.heights.entry(key?).or_default())
    }

    pub(crate) fn kind_row(&self, key: Option<TimelineId>, kind: TrackKind) -> f32 {
        match self.shown_heights(key) {
            Some(h) => h.of(kind),
            None => TrackHeights::default().of(kind),
        }
    }

    pub(crate) fn subtitle_row(&self, edit_rows: bool) -> Option<f32> {
        let o = &self.options;
        if edit_rows && !o.subtitle_tracks {
            return None;
        }
        Some(match o.minimize_subtitles {
            true => LOWER_SUBTITLE_MINIMIZED,
            false => LOWER_SUBTITLE,
        })
    }

    pub(crate) fn wave_look(&self, edit_rows: bool) -> Wave {
        let o = &self.options;
        match edit_rows {
            true => Wave {
                centered: o.non_rectified,
                full: o.full_waveforms,
                borders: o.waveform_borders,
                zoom: o.waveform_zoom,
                style: o.waveform_style,
            },
            false => Wave {
                style: o.waveform_style,
                ..Wave::default()
            },
        }
    }

    pub(crate) fn fixed_x(&self, edit_rows: bool, content: Rect) -> f32 {
        match edit_rows {
            true => content.left() + content.width() * self.options.fixed_at,
            false => content.center().x,
        }
    }

    pub(crate) fn check_view(
        &self,
        p: Option<&Project>,
        sheet_id: &SheetId,
        set: &TimelineOptions,
        track_heights: &BTreeMap<TrackId, f32>,
    ) -> Result<(), String> {
        let mut heights = [set.video_height, set.audio_height]
            .into_iter()
            .flatten()
            .chain(track_heights.values().copied());
        if heights.any(|h| !ROWS.contains(&h)) {
            return Err("A track height goes from 22 to 300 points".into());
        }
        if set.fixed_at.is_some_and(|f| !FIXED_AT.contains(&f)) {
            return Err("The fixed playhead goes from 0.1 to 0.9 of the width".into());
        }
        if set.waveform_zoom.is_some_and(|z| !WAVE_ZOOM.contains(&z)) {
            return Err("The waveform zoom goes from 0.25 to 8".into());
        }
        let gone = |id: &TrackId| p.is_none_or(|p| p.tracks(sheet_id).by_id(*id).is_none());
        match track_heights.keys().any(gone) {
            true => Err("Track is no longer on the timeline".into()),
            false => Ok(()),
        }
    }

    pub(crate) fn set_view_options(
        &mut self,
        p: Option<&Project>,
        key: Option<TimelineId>,
        sheet_id: &SheetId,
        set: &TimelineOptions,
        track_heights: &BTreeMap<TrackId, f32>,
    ) -> ViewOptionOut {
        let o = &mut self.options;
        let before = o.clone();
        o.subtitle_tracks = set.subtitle_tracks.unwrap_or(o.subtitle_tracks);
        o.stacked_timelines = set.stacked_timelines.unwrap_or(o.stacked_timelines);
        o.fixed_at = set.fixed_at.unwrap_or(o.fixed_at);
        o.non_rectified = set.non_rectified.unwrap_or(o.non_rectified);
        o.full_waveforms = set.full_waveforms.unwrap_or(o.full_waveforms);
        o.waveform_borders = set.waveform_borders.unwrap_or(o.waveform_borders);
        o.waveform_style = set.waveform_style.unwrap_or(o.waveform_style);
        o.waveform_zoom = set.waveform_zoom.unwrap_or(o.waveform_zoom);
        o.scrollbar_mode = set.scrollbar_mode.unwrap_or(o.scrollbar_mode);
        let compare_offline = set.offline_compare;
        if let Some(cmp) = compare_offline {
            o.offline_compare = cmp;
        }
        if let Some(h) = set.video_height {
            self.kind_height(p, key, sheet_id, TrackKind::Video, h);
        }
        if let Some(h) = set.audio_height {
            self.kind_height(p, key, sheet_id, TrackKind::Audio, h);
        }
        if let Some(heights) = self.heights_mut(key) {
            let set = track_heights.iter().map(|(&id, &h)| (id, h));
            heights.tracks.extend(set);
        }
        if self.options != before {
            super::save_options(&self.options);
        }
        ViewOptionOut {
            compare_offline,
            viewer_background: set.viewer_background,
        }
    }

    fn kind_height(
        &mut self,
        p: Option<&Project>,
        key: Option<TimelineId>,
        sheet_id: &SheetId,
        kind: TrackKind,
        h: f32,
    ) {
        let Some(heights) = self.heights_mut(key) else {
            return;
        };
        match kind {
            TrackKind::Video => heights.video = h,
            TrackKind::Audio => heights.audio = h,
        }
        let other = |id: &TrackId| {
            p.and_then(|p| p.tracks(sheet_id).by_id(*id))
                .is_some_and(|t| t.kind != kind)
        };
        heights.tracks.retain(|id, _| other(id));
    }

    pub(crate) fn view_options_menu(
        &mut self,
        p: Option<&Project>,
        key: Option<TimelineId>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        mut bg: ViewerBackground,
        offline_menu: &mut dyn FnMut(&mut egui::Ui),
    ) -> ViewerBackground {
        let o = &mut self.options;
        let before = o.clone();
        ui.checkbox(&mut o.stacked_timelines, "Display Stacked Timelines");
        ui.checkbox(&mut o.subtitle_tracks, "Display Subtitle Tracks");
        ui.checkbox(&mut o.waveforms, "Display Audio Waveforms");
        ui.checkbox(&mut o.names, "Display Clip Names");
        ui.checkbox(&mut o.durations, "Display Clip Durations");
        ui.separator();
        clip_view_items(ui, &mut o.clip_view);
        ui.menu_button("Timeline Scrollbar", |ui| {
            for mode in ScrollbarMode::ALL {
                if ui
                    .radio_value(&mut o.scrollbar_mode, mode, mode.label())
                    .clicked()
                {
                    ui.close();
                }
            }
        });
        ui.separator();
        ui.menu_button("Viewer Background", |ui| {
            for (v, name) in [
                (ViewerBackground::Checkerboard, "Checkerboard"),
                (ViewerBackground::Black, "Black"),
                (ViewerBackground::Grey, "Grey"),
                (ViewerBackground::AlertRed, "Alert Red"),
            ] {
                if ui.radio_value(&mut bg, v, name).clicked() {
                    ui.close();
                }
            }
        });
        ui.separator();
        ui.checkbox(&mut o.fixed_playhead, "Fixed Playhead");
        ui.separator();
        ui.checkbox(&mut o.non_rectified, "Non-Rectified Waveforms");
        ui.checkbox(&mut o.full_waveforms, "Full Waveforms");
        ui.checkbox(&mut o.waveform_borders, "Waveform Borders");
        ui.menu_button("Waveform Style", |ui| {
            for style in WaveformStyle::ALL {
                if ui
                    .radio_value(&mut o.waveform_style, style, style.label())
                    .clicked()
                {
                    ui.close();
                }
            }
        });
        if *o != before {
            super::save_options(o);
        }
        ui.separator();
        ui.menu_button("Offline Reference", |ui| offline_menu(ui));
        ui.separator();
        for kind in [TrackKind::Video, TrackKind::Audio] {
            let name = match kind {
                TrackKind::Video => "Video Tracks",
                TrackKind::Audio => "Audio Tracks",
            };
            let mut h = self.kind_row(key, kind);
            if ui.add(slider(&mut h, ROWS).text(name)).changed() {
                self.kind_height(p, key, sheet_id, kind, h);
            }
        }
        bg
    }

    pub(crate) fn page_step(&mut self, end: i64, at: i64, forward: bool) -> Option<i64> {
        let width = self.layout.as_ref().map(|l| l.lower_ruler.width())?;
        let page = f64::from(width) / self.options.ppf;
        let by = if forward { page } else { -page };
        let to = ((at as f64 + by).round() as i64).clamp(0, end.max(0));
        if !self.options.fixed_playhead {
            self.scroll = (self.scroll + (to - at) as f64).max(0.0);
        }
        Some(to)
    }

    pub(crate) fn show_clip(&mut self, p: &Project, sheet_id: &SheetId, id: ClipId) {
        let Some(layout) = &self.layout else {
            return;
        };
        let Some((ti, ci)) = p.find_clip(sheet_id, id) else {
            return;
        };
        let track = p.tracks(sheet_id).at(ti);
        let clip = track.clips.at(ci);
        let visible = f64::from(layout.lower_ruler.width()) / self.options.ppf;
        let (start, last) = (clip.start as f64, (clip.end() as f64 - visible).max(0.0));
        if !self.options.fixed_playhead {
            self.scroll = self.scroll.clamp(start.min(last), start.max(last));
        }
        let rows = &layout.lower;
        if let Some(row) = (rows.rows.iter()).find(|r| r.track == RowTrack::Track(track.id)) {
            let (row, area) = (row.rect.rect, rows.area);
            let down = (area.top() - row.top()).max(0.0);
            let up = (row.bottom() - area.bottom()).max(0.0);
            let lift = if down > 0.0 { down } else { -up };
            self.rows_lift = (self.rows_lift + lift).clamp(0.0, rows.overflow(NEW_TRACK_STRIP));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn track_dividers(
        &mut self,
        ui: &egui::Ui,
        header: Rect,
        rows: &Rows,
        p: &Project,
        all: &Project,
        key: Option<TimelineId>,
        sheet_id: &SheetId,
        edit_rows: bool,
        locked: bool,
    ) {
        if !edit_rows || locked {
            self.resizing = None;
            return;
        }
        let kept = |&k: &TimelineId| all.find_timeline(k).is_some() || all.compound(k).is_some();
        self.heights.retain(|k, _| kept(k));
        if let Some(heights) = self.heights_mut(key) {
            heights
                .tracks
                .retain(|&id, _| p.tracks(sheet_id).by_id(id).is_some());
        }
        let press = ui.input(|i| i.pointer.press_origin());
        for row in &rows.rows {
            let Some(tid) = row.track.track() else {
                continue;
            };
            let Some(t) = p.tracks(sheet_id).by_id(tid) else {
                continue;
            };
            let top = row.rect.rect.top();
            let minimized = t.kind == TrackKind::Audio && !self.options.waveforms;
            if minimized || top < rows.area.top() || top > rows.area.bottom() {
                continue;
            }
            let strip = Rect::from_min_max(
                pos2(header.left(), top - DIVIDER),
                pos2(header.right(), top + DIVIDER),
            );
            let id = ui.scope_id().with(("track-divider", tid));
            let resp = ui.interact(strip, id, Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
            }
            if resp.drag_started() {
                self.resizing = Some((tid, self.row_height_for(key, t)));
            }
            let held = self.resizing.filter(|(id, _)| *id == tid);
            if let (true, Some((_, from)), Some(press), Some(at)) =
                (resp.dragged(), held, press, resp.interact_pointer_pos())
            {
                let h = (from + press.y - at.y).clamp(LEAST_ROW, TALLEST_ROW);
                if let Some(heights) = self.heights_mut(key) {
                    heights.tracks.insert(tid, h);
                }
            }
            if resp.drag_stopped() {
                self.resizing = None;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn height_wheel(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        key: Option<TimelineId>,
        sheet_id: &SheetId,
        layout: &Layout,
        edit_rows: bool,
        locked: bool,
    ) -> bool {
        if !edit_rows || locked {
            return false;
        }
        let (shift, dy, pos) = ui.input(|i| {
            let m = i.modifiers;
            let d = i.smooth_scroll_delta;
            (
                m.shift && !m.command && !m.alt,
                d.x + d.y,
                i.pointer.hover_pos(),
            )
        });
        if !shift {
            return false;
        }
        let kind = pos
            .and_then(|q| layout.lower.at(q.y))
            .and_then(|r| r.track.track())
            .and_then(|id| p.tracks(sheet_id).by_id(id))
            .map(|t| t.kind);
        let Some(kind) = kind.filter(|_| dy != 0.0) else {
            return true;
        };
        let now = self.kind_row(key, kind);
        let h = (now + dy * WHEEL_HEIGHT).clamp(LEAST_ROW, TALLEST_ROW);
        if h != now {
            self.kind_height(Some(p), key, sheet_id, kind, h);
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn view_drag(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        layout: &Layout,
        now: Instant,
        edit_rows: bool,
        drawn_playhead: i64,
    ) -> (bool, Option<i64>) {
        if !edit_rows {
            return (false, None);
        }
        let (middle, primary, press, pos) = ui.input(|i| {
            let q = &i.pointer;
            (
                q.middle_down(),
                q.primary_down(),
                q.press_origin(),
                q.hover_pos(),
            )
        });
        if middle && (resp.dragged() || resp.drag_started()) {
            let seek = self.pan(ui, resp, p, sheet_id, layout, now, drawn_playhead);
            return (true, seek);
        }
        let ruler = layout.lower_ruler;
        let fixed = self.options.fixed_playhead;
        let head = self.fixed_x(edit_rows, ruler);
        let on_head = |q: egui::Pos2| {
            ruler.contains(q) && q.y < ruler.center().y && (q.x - head).abs() <= PLAYHEAD_GRAB
        };
        if fixed && pos.is_some_and(on_head) && self.drag.is_none() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if fixed && resp.drag_started() && press.is_some_and(on_head) {
            self.placing_playhead = true;
        }
        if !self.placing_playhead {
            return (false, None);
        }
        if let Some(q) = pos.filter(|_| resp.dragged()) {
            let at = ((q.x - ruler.left()) / ruler.width().max(1.0)).clamp(0.1, 0.9);
            self.options.fixed_at = at;
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if resp.drag_stopped() || !primary {
            self.placing_playhead = false;
            super::save_options(&self.options);
        }
        (true, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn pan(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        layout: &Layout,
        now: Instant,
        drawn_playhead: i64,
    ) -> Option<i64> {
        let d = resp.drag_delta();
        let over = layout.lower.overflow(super::NEW_TRACK_STRIP);
        if d.y != 0.0 && over > 0.0 {
            self.rows_lift = (self.rows_lift + d.y).clamp(0.0, over);
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        if d.x == 0.0 {
            return None;
        }
        let ppf = layout.lower_scale.ppf;
        if !self.options.fixed_playhead {
            self.scroll = (self.scroll - f64::from(d.x) / ppf).max(0.0);
            return None;
        }
        let from = self.swipe.map_or(drawn_playhead as f64, |(f, _)| f);
        let to = (from - f64::from(d.x) / ppf).clamp(0.0, p.end(sheet_id) as f64);
        let seek = (to.round() != from.round()).then(|| to.round() as i64);
        self.swipe = Some((to, now));
        seek
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pointer_playhead(
        &self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        layout: &Layout,
        edit_rows: bool,
        asking: bool,
        skim_held: bool,
        position: i64,
    ) -> Option<i64> {
        if !edit_rows || ui.ctx().egui_wants_keyboard_input() || asking {
            return None;
        }
        let pos = ui.input(|i| i.pointer.hover_pos());
        let area = layout.lower_ruler.union(layout.lower.area);
        let q = pos.filter(|q| skim_held && area.contains(*q))?;
        if self.drag.is_some() {
            return None;
        }
        let to = layout
            .lower_scale
            .under(q.x)
            .clamp(0, p.end(sheet_id).max(0));
        (to != position).then_some(to)
    }
}

pub(super) fn clip_view_items(ui: &mut egui::Ui, view: &mut ClipView) {
    for (v, name) in [
        (ClipView::Filmstrip, "Filmstrip"),
        (ClipView::Thumbnail, "Thumbnail"),
        (ClipView::ColorStrip, "Color Strip"),
        (ClipView::None, "None"),
    ] {
        ui.radio_value(view, v, name);
    }
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn row_height_for(&self, key: Option<TimelineId>, t: TrackView<'_>) -> f32 {
        if t.kind == TrackKind::Audio && !self.options.waveforms {
            return LEAST_ROW;
        }
        let heights = key.and_then(|k| self.heights.get(&k));
        heights
            .and_then(|h| h.tracks.get(&t.id).copied())
            .unwrap_or_else(|| {
                heights
                    .map(|h| h.of(t.kind))
                    .unwrap_or_else(|| TrackHeights::default().of(t.kind))
            })
    }

    pub(crate) fn zoom_waveform_menu(&mut self, ui: &mut egui::Ui) {
        let o = &mut self.options;
        let zoom = o.waveform_zoom;
        let items = [
            ("Increase", (zoom * WAVE_STEP).min(*WAVE_ZOOM.end())),
            ("Decrease", (zoom / WAVE_STEP).max(*WAVE_ZOOM.start())),
            ("Reset", 1.0),
        ];
        for (name, to) in items {
            if ui.button(name).clicked() {
                o.waveform_zoom = to;
                super::save_options(o);
                ui.close();
            }
        }
    }
}
