use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;
use std::time::Instant;
use vidcut_project::model::SheetId;

use eframe::egui::{self, CursorIcon, Rect, Sense, pos2};
use vidcut_commands::{
    ClipView, Page, ScrollbarMode, TimelineOptions, ViewerBackground, WaveformStyle,
};
use vidcut_project::model::{Project, TimelineId, TrackId, TrackKind, TrackView};
use vidcut_settings::shortcuts::Action;

use super::paint::Wave;
use super::{LEAST_ROW, LOWER_ROWS, LOWER_SUBTITLE, LOWER_SUBTITLE_MINIMIZED, Layout, Rows};
use crate::bridge::PlayerId;
use crate::controls::number::slider;
use crate::frame::workspace::Workspace;

const TALLEST_ROW: f32 = 300.0;
const ROWS: RangeInclusive<f32> = LEAST_ROW..=TALLEST_ROW;
const FIXED_AT: RangeInclusive<f32> = 0.1..=0.9;
const WAVE_ZOOM: RangeInclusive<f32> = 0.25..=8.0;
const WAVE_STEP: f32 = 1.25;
const WHEEL_HEIGHT: f32 = 0.25;
const DIVIDER: f32 = 3.0;
const PLAYHEAD_GRAB: f32 = 6.0;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct TrackHeights {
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

fn shown_key(p: &Project) -> Option<TimelineId> {
    p.place_compound().or_else(|| p.open_id())
}

impl Workspace {
    pub(super) fn shown_heights(&self) -> Option<&TrackHeights> {
        let key = shown_key(self.project()?)?;
        self.timeline.heights.get(&key)
    }

    fn heights_mut(&mut self) -> Option<&mut TrackHeights> {
        let key = shown_key(self.project()?)?;
        Some(self.timeline.heights.entry(key).or_default())
    }

    pub(super) fn kind_row(&self, kind: TrackKind) -> f32 {
        match self.shown_heights() {
            Some(h) => h.of(kind),
            None => TrackHeights::default().of(kind),
        }
    }

    fn edit_rows(&self) -> bool {
        self.desk.page == Page::Edit
    }

    pub(super) fn row_height(&self, t: TrackView<'_>) -> f32 {
        let key = self.project().and_then(shown_key);
        self.timeline.row_height_for(key, t)
    }

    pub(super) fn subtitle_row(&self) -> Option<f32> {
        let o = &self.timeline.options;
        if self.edit_rows() && !o.subtitle_tracks {
            return None;
        }
        Some(match o.minimize_subtitles {
            true => LOWER_SUBTITLE_MINIMIZED,
            false => LOWER_SUBTITLE,
        })
    }

    pub(super) fn wave_look(&self) -> Wave {
        let o = &self.timeline.options;
        match self.edit_rows() {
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

    pub(super) fn fixed_x(&self, content: Rect) -> f32 {
        match self.edit_rows() {
            true => content.left() + content.width() * self.timeline.options.fixed_at,
            false => content.center().x,
        }
    }

    pub(super) fn check_view(
        &mut self,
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
        let p = self.shown_project();
        let gone = |id: &TrackId| {
            p.as_ref()
                .is_none_or(|p| p.tracks(sheet_id).by_id(*id).is_none())
        };
        match track_heights.keys().any(gone) {
            true => Err("Track is no longer on the timeline".into()),
            false => Ok(()),
        }
    }

    pub(super) fn set_view_options(
        &mut self,
        sheet_id: &SheetId,
        set: &TimelineOptions,
        track_heights: &BTreeMap<TrackId, f32>,
    ) {
        let o = &mut self.timeline.options;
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
        if let Some(cmp) = set.offline_compare {
            o.offline_compare = cmp;
            self.viewer.compare_offline(cmp);
        }
        if let Some(h) = set.video_height {
            self.kind_height(sheet_id, TrackKind::Video, h);
        }
        if let Some(h) = set.audio_height {
            self.kind_height(sheet_id, TrackKind::Audio, h);
        }
        if let Some(heights) = self.heights_mut() {
            let set = track_heights.iter().map(|(&id, &h)| (id, h));
            heights.tracks.extend(set);
        }
        if let Some(bg) = set.viewer_background {
            self.viewer.set_background(bg);
        }
        if self.timeline.options != before {
            super::save_options(&self.timeline.options);
        }
    }

    fn kind_height(&mut self, sheet_id: &SheetId, kind: TrackKind, h: f32) {
        let p = self.shown_project();
        let Some(heights) = self.heights_mut() else {
            return;
        };
        match kind {
            TrackKind::Video => heights.video = h,
            TrackKind::Audio => heights.audio = h,
        }
        let other = |id: &TrackId| {
            p.as_ref()
                .and_then(|p| p.tracks(sheet_id).by_id(*id))
                .is_some_and(|t| t.kind != kind)
        };
        heights.tracks.retain(|id, _| other(id));
    }

    pub(super) fn view_options_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let o = &mut self.timeline.options;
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
        let mut bg = self.viewer.background();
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
        self.viewer.set_background(bg);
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
        ui.menu_button("Offline Reference", |ui| self.offline_ref_menu(ui));
        ui.separator();
        for kind in [TrackKind::Video, TrackKind::Audio] {
            let name = match kind {
                TrackKind::Video => "Video Tracks",
                TrackKind::Audio => "Audio Tracks",
            };
            let mut h = self.kind_row(kind);
            if ui.add(slider(&mut h, ROWS).text(name)).changed() {
                self.kind_height(sheet_id, kind, h);
            }
        }
    }

    pub(crate) fn page_step(&mut self, sheet_id: &SheetId, forward: bool) {
        let Some(width) = self.timeline.layout.as_ref().map(|l| l.lower_ruler.width()) else {
            return;
        };
        let page = f64::from(width) / self.timeline.options.ppf;
        let by = if forward { page } else { -page };
        let end = self.shown_project().map_or(0, |p| p.end(sheet_id));
        let at = self.snap.timeline.position;
        let to = ((at as f64 + by).round() as i64).clamp(0, end.max(0));
        if !self.timeline.options.fixed_playhead {
            self.timeline.scroll = (self.timeline.scroll + (to - at) as f64).max(0.0);
        }
        self.seek(PlayerId::Timeline, to, false);
    }

    pub(super) fn track_dividers(
        &mut self,
        ui: &egui::Ui,
        header: Rect,
        rows: &Rows,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        if !self.edit_rows() || self.pages.locked() {
            self.timeline.resizing = None;
            return;
        }
        let Some(all) = self.project_shared() else {
            return;
        };
        let kept = |&k: &TimelineId| all.find_timeline(k).is_some() || all.compound(k).is_some();
        self.timeline.heights.retain(|k, _| kept(k));
        if let Some(heights) = self.heights_mut() {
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
            let minimized = t.kind == TrackKind::Audio && !self.timeline.options.waveforms;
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
                self.timeline.resizing = Some((tid, self.row_height(t)));
            }
            let held = self.timeline.resizing.filter(|(id, _)| *id == tid);
            if let (true, Some((_, from)), Some(press), Some(at)) =
                (resp.dragged(), held, press, resp.interact_pointer_pos())
            {
                let h = (from + press.y - at.y).clamp(LEAST_ROW, TALLEST_ROW);
                if let Some(heights) = self.heights_mut() {
                    heights.tracks.insert(tid, h);
                }
            }
            if resp.drag_stopped() {
                self.timeline.resizing = None;
            }
        }
    }

    pub(super) fn height_wheel(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        layout: &Layout,
    ) -> bool {
        if !self.edit_rows() || self.pages.locked() {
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
        let now = self.kind_row(kind);
        let h = (now + dy * WHEEL_HEIGHT).clamp(LEAST_ROW, TALLEST_ROW);
        if h != now {
            self.kind_height(sheet_id, kind, h);
        }
        true
    }

    pub(super) fn view_drag(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        layout: &Layout,
        now: Instant,
    ) -> bool {
        if !self.edit_rows() {
            return false;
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
            self.pan(ui, resp, p, sheet_id, layout, now);
            return true;
        }
        let ruler = layout.lower_ruler;
        let fixed = self.timeline.options.fixed_playhead;
        let head = self.fixed_x(ruler);
        let on_head = |q: egui::Pos2| {
            ruler.contains(q) && q.y < ruler.center().y && (q.x - head).abs() <= PLAYHEAD_GRAB
        };
        if fixed && pos.is_some_and(on_head) && self.timeline.drag.is_none() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if fixed && resp.drag_started() && press.is_some_and(on_head) {
            self.timeline.placing_playhead = true;
        }
        if !self.timeline.placing_playhead {
            return false;
        }
        if let Some(q) = pos.filter(|_| resp.dragged()) {
            let at = ((q.x - ruler.left()) / ruler.width().max(1.0)).clamp(0.1, 0.9);
            self.timeline.options.fixed_at = at;
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if resp.drag_stopped() || !primary {
            self.timeline.placing_playhead = false;
            super::save_options(&self.timeline.options);
        }
        true
    }

    fn pan(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        layout: &Layout,
        now: Instant,
    ) {
        let d = resp.drag_delta();
        let over = layout.lower.overflow(super::NEW_TRACK_STRIP);
        if d.y != 0.0 && over > 0.0 {
            self.timeline.rows_lift = (self.timeline.rows_lift + d.y).clamp(0.0, over);
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        if d.x == 0.0 {
            return;
        }
        let ppf = layout.lower_scale.ppf;
        if !self.timeline.options.fixed_playhead {
            self.timeline.scroll = (self.timeline.scroll - f64::from(d.x) / ppf).max(0.0);
            return;
        }
        let from = self
            .timeline
            .swipe
            .map_or(self.drawn_playhead() as f64, |(f, _)| f);
        let to = (from - f64::from(d.x) / ppf).clamp(0.0, p.end(sheet_id) as f64);
        if to.round() != from.round() {
            self.seek(PlayerId::Timeline, to.round() as i64, true);
        }
        self.timeline.swipe = Some((to, now));
    }

    pub(super) fn pointer_playhead(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        layout: &Layout,
    ) {
        if !self.edit_rows() || ui.ctx().egui_wants_keyboard_input() || self.asking() {
            return;
        }
        let bindings = self.snap.bindings.clone();
        let (held, pos) = ui.input(|i| {
            (
                crate::frame::shortcuts::held(&bindings, i, Action::Skim),
                i.pointer.hover_pos(),
            )
        });
        let area = layout.lower_ruler.union(layout.lower.area);
        let Some(q) = pos.filter(|q| held && area.contains(*q)) else {
            return;
        };
        if self.timeline.drag.is_some() {
            return;
        }
        let to = layout
            .lower_scale
            .under(q.x)
            .clamp(0, p.end(sheet_id).max(0));
        if to != self.snap.timeline.position {
            self.seek(PlayerId::Timeline, to, false);
        }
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
    pub(super) fn row_height_for(&self, key: Option<TimelineId>, t: TrackView<'_>) -> f32 {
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
