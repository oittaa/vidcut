use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, CursorIcon, Rect, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};
use vidcut_core::lru::Lru;
use vidcut_core::model::{Marker, Project, Track, TrackFormat, TrackKind};
use vidcut_core::ops::index::{IndexColumn, IndexFilter, IndexRow};

use super::export::Picked;
use super::folders::Kind;
use super::theme;
use super::timeline::paint::marker_color;
use super::workspace::{Workspace, dim};
use crate::live::PlayerId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexTab {
    Edits,
    Tracks,
    Markers,
}

const ROW_HEIGHT: f32 = 20.0;
const BORDER_GRAB: f32 = 4.0;
const NARROWEST: f32 = 24.0;
const CELL_PAD: f32 = 4.0;

#[derive(Debug, Clone)]
pub struct Columns {
    pub order: Vec<usize>,
    pub hidden: Vec<bool>,
    pub widths: Vec<f32>,
    moving: Option<usize>,
}

impl Columns {
    pub fn new(widths: &[f32]) -> Self {
        Self {
            order: (0..widths.len()).collect(),
            hidden: vec![false; widths.len()],
            widths: widths.to_vec(),
            moving: None,
        }
    }

    fn shown(&self) -> Vec<usize> {
        self.order
            .iter()
            .copied()
            .filter(|&c| !self.hidden[c])
            .collect()
    }
}

#[derive(Debug, Default)]
pub struct Out {
    pub clicked: Option<usize>,
    pub doubled: Option<usize>,
    pub header: Option<usize>,
}

pub struct Table<'a> {
    pub id: &'a str,
    pub titles: &'a [&'a str],
    pub rows: usize,
    pub picked: &'a dyn Fn(usize) -> bool,
    pub scroll_to: Option<usize>,
}

type RowMenu<'a> = &'a mut dyn FnMut(&mut egui::Ui, usize);

pub fn table(
    ui: &mut egui::Ui,
    t: Table,
    cols: &mut Columns,
    cell: &mut dyn FnMut(&mut egui::Ui, usize, usize),
    mut row_menu: Option<RowMenu<'_>>,
) -> Out {
    let mut out = Out::default();
    egui::ScrollArea::horizontal()
        .id_salt((t.id, "across"))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            header(ui, &t, cols, &mut out);
            let shown = cols.shown();
            let width: f32 = shown.iter().map(|&c| cols.widths[c]).sum();
            let mut area = egui::ScrollArea::vertical()
                .id_salt((t.id, "rows"))
                .auto_shrink([true, false]);
            if let Some(r) = t.scroll_to {
                let top = r as f32 * ROW_HEIGHT;
                let room = ui.available_height();
                area = area.vertical_scroll_offset((top - room / 2.0).max(0.0));
            }
            area.show_rows(ui, ROW_HEIGHT, t.rows, |ui, range| {
                for r in range {
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
                    let colors = theme::colors();
                    if (t.picked)(r) {
                        ui.painter().rect_filled(rect, 0.0, colors.selection);
                    } else if r % 2 == 1 {
                        ui.painter().rect_filled(rect, 0.0, colors.panel_dark);
                    }
                    let mut x = rect.left();
                    for &c in &shown {
                        let w = cols.widths[c];
                        let place = Rect::from_min_size(pos2(x, rect.top()), vec2(w, ROW_HEIGHT));
                        let inner = place.shrink2(vec2(CELL_PAD, 0.0));
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(inner)
                                .id_salt((t.id, r, c))
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        child.set_clip_rect(inner.intersect(ui.clip_rect()));
                        cell(&mut child, r, c);
                        x += w;
                    }
                    if resp.clicked() {
                        out.clicked = Some(r);
                    }
                    if resp.double_clicked() {
                        out.doubled = Some(r);
                    }
                    if let Some(menu) = row_menu.as_mut() {
                        resp.context_menu(|ui| menu(ui, r));
                    }
                }
            });
        });
    out
}

fn header(ui: &mut egui::Ui, t: &Table, cols: &mut Columns, out: &mut Out) {
    let shown = cols.shown();
    let width: f32 = shown.iter().map(|&c| cols.widths[c]).sum();
    let (rect, _) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::hover());
    let colors = theme::colors();
    ui.painter().rect_filled(rect, 0.0, colors.track);
    let places: Vec<(usize, Rect)> = (shown.iter())
        .scan(rect.left(), |x, &c| {
            let place = Rect::from_min_size(pos2(*x, rect.top()), vec2(cols.widths[c], ROW_HEIGHT));
            *x += cols.widths[c];
            Some((c, place))
        })
        .collect();
    let mut drop = None;
    for &(c, place) in &places {
        let resp = ui.interact(
            place,
            ui.scope_id().with((t.id, "head", c)),
            Sense::click_and_drag(),
        );
        ui.painter().with_clip_rect(place).text(
            pos2(place.left() + CELL_PAD, place.center().y),
            Align2::LEFT_CENTER,
            t.titles[c],
            egui::TextStyle::Small.resolve(ui.style()),
            colors.text_dim,
        );
        ui.painter().line_segment(
            [place.right_top(), place.right_bottom()],
            Stroke::new(1.0, colors.panel_dark),
        );
        if resp.clicked() {
            out.header = Some(c);
        }
        if resp.drag_started() {
            cols.moving = Some(c);
        }
        if resp.drag_stopped()
            && let Some(at) = ui.input(|i| i.pointer.interact_pos())
        {
            drop = Some(at.x);
        }
        resp.context_menu(|ui| column_menu(ui, t.titles, cols));
    }
    for &(c, place) in &places {
        let grab = Rect::from_min_max(
            pos2(place.right() - BORDER_GRAB, place.top()),
            pos2(place.right() + BORDER_GRAB, place.bottom()),
        );
        let edge = ui.interact(grab, ui.scope_id().with((t.id, "edge", c)), Sense::drag());
        if edge.hovered() || edge.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if edge.dragged() {
            cols.widths[c] = (cols.widths[c] + edge.drag_delta().x).max(NARROWEST);
        }
    }
    if cols.moving.is_some()
        && let Some(px) = ui.input(|i| i.pointer.interact_pos())
        && ui.input(|i| i.pointer.primary_down())
    {
        let at = slot_at(cols, &shown, rect.left(), px.x);
        let mark = rect.left() + shown[..at].iter().map(|&s| cols.widths[s]).sum::<f32>();
        ui.painter().line_segment(
            [pos2(mark, rect.top()), pos2(mark, rect.bottom())],
            Stroke::new(2.0, colors.accent),
        );
    }
    if let Some(px) = drop
        && let Some(c) = cols.moving.take()
    {
        let at = slot_at(cols, &shown, rect.left(), px);
        let target = shown.get(at).copied();
        cols.order.retain(|&o| o != c);
        let i = target
            .and_then(|t| cols.order.iter().position(|&o| o == t))
            .unwrap_or(cols.order.len());
        cols.order.insert(i, c);
    }
}

fn slot_at(cols: &Columns, shown: &[usize], left: f32, x: f32) -> usize {
    let mut edge = left;
    for (i, &c) in shown.iter().enumerate() {
        let w = cols.widths[c];
        if x < edge + w / 2.0 {
            return i;
        }
        edge += w;
    }
    shown.len()
}

fn column_menu(ui: &mut egui::Ui, titles: &[&str], cols: &mut Columns) {
    for (c, title) in titles.iter().enumerate() {
        let mut on = !cols.hidden[c];
        let last = on && cols.hidden.iter().filter(|h| !**h).count() == 1;
        if ui
            .add_enabled(!last, egui::Checkbox::new(&mut on, *title))
            .changed()
        {
            cols.hidden[c] = !on;
        }
    }
}

pub fn swatch(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
}

fn click_cell(ui: &mut egui::Ui, text: &str) -> bool {
    cell_text(ui, text);
    ui.allocate_rect(ui.max_rect(), Sense::click()).clicked()
}

pub fn cell_text(ui: &mut egui::Ui, text: &str) {
    let rect = ui.max_rect();
    ui.painter().text(
        pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        text,
        egui::TextStyle::Body.resolve(ui.style()),
        theme::colors().text,
    );
}

const INDEX_ROWS_KEPT: usize = 4;

type RowsKey = (usize, u64, usize, IndexFilter, Vec<String>);

const EDIT_WIDTHS: [f32; 18] = [
    36.0, 34.0, 24.0, 36.0, 92.0, 92.0, 100.0, 92.0, 92.0, 160.0, 92.0, 92.0, 100.0, 64.0, 70.0,
    84.0, 64.0, 180.0,
];

const TRACK_TITLES: [&str; 7] = ["#", "Name", "Lock", "Enable", "Solo", "Mute", "Format"];
const TRACK_WIDTHS: [f32; 7] = [36.0, 140.0, 40.0, 52.0, 40.0, 40.0, 96.0];

const MARKER_TITLES: [&str; 5] = ["Color", "Name", "Record In", "Duration", "Notes"];
const MARKER_WIDTHS: [f32; 5] = [44.0, 140.0, 92.0, 92.0, 220.0];

const FILTERS: [(&str, IndexFilter); 8] = [
    ("Show Through Edits", IndexFilter::ThroughEdits),
    ("Show Offline Clips", IndexFilter::Offline),
    ("Show Clips With Speed Effects", IndexFilter::Speed),
    ("Show Clips With Composite Effects", IndexFilter::Composite),
    ("Show Clips With Transform Effects", IndexFilter::Transform),
    ("Show Clips With Filters", IndexFilter::Filters),
    ("Show Stills and Freeze Frames", IndexFilter::Stills),
    ("Show Compound Clips", IndexFilter::Compounds),
];

pub struct IndexView {
    filter: IndexFilter,
    active: bool,
    edit_cols: Columns,
    track_cols: Columns,
    marker_cols: Columns,
    kept: Lru<RowsKey, Arc<Vec<IndexRow>>, INDEX_ROWS_KEPT>,
    kinds: [bool; 3],
    picked_tracks: Vec<String>,
    renaming: Option<(String, String)>,
    marker_color: Option<String>,
    search: String,
    sort: Option<(usize, bool)>,
    editing: Option<(String, usize, String)>,
    saving: Option<Picked>,
    followed: Option<String>,
}

impl Default for IndexView {
    fn default() -> Self {
        Self {
            filter: IndexFilter::All,
            active: false,
            edit_cols: Columns::new(&EDIT_WIDTHS),
            track_cols: Columns::new(&TRACK_WIDTHS),
            marker_cols: Columns::new(&MARKER_WIDTHS),
            kept: Lru::default(),
            kinds: [true; 3],
            picked_tracks: Vec::new(),
            renaming: None,
            marker_color: None,
            search: String::new(),
            sort: None,
            editing: None,
            saving: None,
            followed: None,
        }
    }
}

struct TrackRow {
    id: String,
    kind: usize,
    name: String,
    locked: bool,
    enabled: Option<bool>,
    solo: Option<bool>,
    muted: Option<bool>,
    format: Option<TrackFormat>,
}

fn track_rows(p: &Project, kinds: [bool; 3]) -> Vec<TrackRow> {
    let mut out = Vec::new();
    for want in [TrackKind::Video, TrackKind::Audio] {
        let kind = usize::from(want == TrackKind::Audio);
        if !kinds[kind] {
            continue;
        }
        let mut tracks: Vec<&Track> = p.tracks.iter().filter(|t| t.kind == want).collect();
        tracks.sort_by_key(|t| t.number());
        for t in tracks {
            let audio = t.kind == TrackKind::Audio;
            out.push(TrackRow {
                id: t.id.clone(),
                kind,
                name: t.name.clone().unwrap_or_default(),
                locked: t.locked,
                enabled: (!audio).then_some(t.video_enabled),
                solo: audio.then_some(t.solo),
                muted: audio.then_some(t.muted),
                format: audio.then_some(t.format),
            });
        }
    }
    if kinds[2] {
        for s in p.subtitles.iter() {
            out.push(TrackRow {
                id: s.id.clone(),
                kind: 2,
                name: s.name.clone().unwrap_or_default(),
                locked: s.locked,
                enabled: Some(s.shown),
                solo: None,
                muted: None,
                format: None,
            });
        }
    }
    out
}

fn switch(ui: &mut egui::Ui, on: Option<bool>) -> Option<bool> {
    let mut on = on?;
    ui.checkbox(&mut on, "").changed().then_some(on)
}

fn text_cell(ui: &mut egui::Ui, text: &mut String) -> (bool, bool) {
    let edit = ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY));
    if !edit.has_focus() && !edit.lost_focus() {
        edit.request_focus();
    }
    let gone = ui.input(|i| i.key_pressed(egui::Key::Escape));
    (edit.lost_focus() && !gone, gone)
}

fn removal_order(ids: &mut [String]) {
    ids.sort_by_key(|id| {
        let n: usize = id[1..].parse().unwrap_or(0);
        (id.chars().next(), std::cmp::Reverse(n))
    });
}

impl Workspace {
    pub(super) fn index_panel(&mut self, ui: &mut egui::Ui) {
        self.pool_focus = false;
        self.index_export_done();
        let Some(p) = self.project_shared() else {
            ui.label(dim("Open a project to see its index"));
            return;
        };
        let mut export = false;
        ui.horizontal(|ui| {
            for (tab, label) in [
                (IndexTab::Edits, "Edit Index"),
                (IndexTab::Tracks, "Tracks"),
                (IndexTab::Markers, "Markers"),
            ] {
                if ui
                    .selectable_label(self.edit_page.index == tab, label)
                    .clicked()
                {
                    self.edit_page.index = tab;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("Options", |ui| match self.edit_page.index {
                    IndexTab::Edits => export = self.edit_index_menu(ui),
                    IndexTab::Tracks => self.track_index_menu(ui),
                    IndexTab::Markers => self.marker_index_menu(ui),
                });
            });
        });
        ui.separator();
        if export {
            self.export_edit_index(ui.ctx());
        }
        match self.edit_page.index {
            IndexTab::Edits => self.edit_index(ui, &p),
            IndexTab::Tracks => self.track_index(ui, &p),
            IndexTab::Markers => self.marker_index(ui, &p),
        }
    }

    fn edit_index_menu(&mut self, ui: &mut egui::Ui) -> bool {
        let v = &mut self.index_view;
        let mut pick = |ui: &mut egui::Ui, label: &str, f: IndexFilter, active: bool| {
            let on = v.filter == f && v.active == active;
            if ui.selectable_label(on, label).clicked() {
                v.filter = f;
                v.active = active;
                ui.close();
            }
        };
        pick(ui, "Show All", IndexFilter::All, false);
        pick(ui, "Show Active Track Items", IndexFilter::All, true);
        pick(ui, "Show Video Track Items", IndexFilter::Video, false);
        pick(ui, "Show Audio Track Items", IndexFilter::Audio, false);
        ui.menu_button("Show Markers", |ui| {
            pick(ui, "All", IndexFilter::Markers { color: None }, false);
            for name in vidcut_core::ops::MARKER_COLORS {
                let color = Some(name.to_string());
                pick(
                    ui,
                    &theme::color_title(name),
                    IndexFilter::Markers { color },
                    false,
                );
            }
        });
        ui.menu_button("Show Clip Colors", |ui| {
            pick(ui, "All", IndexFilter::ClipColors { color: None }, false);
            for (name, _) in vidcut_core::ops::CLIP_COLORS {
                let color = Some(name.to_string());
                pick(
                    ui,
                    &theme::color_title(name),
                    IndexFilter::ClipColors { color },
                    false,
                );
            }
        });
        for (label, f) in FILTERS {
            pick(ui, label, f, false);
        }
        ui.separator();
        let export = ui.button("Export Edit Index...").clicked();
        if export {
            ui.close();
        }
        export
    }

    fn track_index_menu(&mut self, ui: &mut egui::Ui) {
        let kinds = &mut self.index_view.kinds;
        ui.checkbox(&mut kinds[0], "Video Tracks");
        ui.checkbox(&mut kinds[1], "Audio Tracks");
        ui.checkbox(&mut kinds[2], "Subtitle Tracks");
    }

    fn marker_index_menu(&mut self, ui: &mut egui::Ui) {
        let v = &mut self.index_view;
        if ui
            .selectable_label(v.marker_color.is_none(), "Show All")
            .clicked()
        {
            v.marker_color = None;
            ui.close();
        }
        ui.menu_button("Show Only", |ui| {
            for name in vidcut_core::ops::MARKER_COLORS {
                let on = v.marker_color.as_deref() == Some(*name);
                if ui.selectable_label(on, theme::color_title(name)).clicked() {
                    v.marker_color = Some(name.to_string());
                    ui.close();
                }
            }
        });
    }

    fn active_tracks(&self, p: &Project) -> Vec<String> {
        if !self.index_view.active {
            return Vec::new();
        }
        let target = self.target.as_deref();
        let rows = self.source_controls.rows_of(true, 1, false, target);
        let mut tracks = vec![target.unwrap_or(vidcut_core::ops::MAIN).to_string()];
        for (_, to) in rows {
            if p.track(&to).is_some() && !tracks.contains(&to) {
                tracks.push(to);
            }
        }
        tracks
    }

    fn index_rows(&mut self, p: &Arc<Project>, tracks: &[String]) -> Arc<Vec<IndexRow>> {
        let filter = self.index_view.filter.clone();
        let missing = self.snap.missing.clone();
        let key = (
            Arc::as_ptr(p) as usize,
            p.rev,
            Arc::as_ptr(&missing) as usize,
            filter,
            tracks.to_vec(),
        );
        if let Some(rows) = self.index_view.kept.get(&key) {
            return rows.clone();
        }
        let present = |m: &vidcut_core::model::Media| !missing.contains(&m.id);
        let rows = Arc::new(vidcut_core::ops::index::rows(p, &key.3, tracks, &present));
        self.index_view.kept.insert(key, rows.clone());
        rows
    }

    fn edit_index(&mut self, ui: &mut egui::Ui, p: &Arc<Project>) {
        let tracks = self.active_tracks(p);
        let rows = self.index_rows(p, &tracks);
        let at = self.snap.timeline.position;
        let under = (self.index_view.filter != IndexFilter::Audio)
            .then(|| p.shown_clip(at))
            .flatten();
        let track = under
            .and_then(|c| p.find_clip(&c.id))
            .map(|(ti, _)| p.tracks[ti].id.clone());
        let shown: Vec<&IndexRow> = (rows.iter())
            .filter(|r| track.as_ref().is_none_or(|t| r.track == *t))
            .collect();
        let current =
            under.and_then(|c| (shown.iter()).position(|r| r.clip.as_ref() == Some(&c.id)));
        let now = under.map(|c| c.id.clone());
        let scroll_to = current.filter(|_| self.index_view.followed != now);
        self.index_view.followed = now;
        let titles: Vec<&str> = IndexColumn::ALL.iter().map(|c| c.title()).collect();
        let picked = |r: usize| Some(r) == current;
        let out = table(
            ui,
            Table {
                id: "edit-index",
                titles: &titles,
                rows: shown.len(),
                picked: &picked,
                scroll_to,
            },
            &mut self.index_view.edit_cols,
            &mut |ui, r, c| cell_text(ui, &shown[r].cell(IndexColumn::ALL[c])),
            None,
        );
        if let Some(r) = out.clicked {
            self.seek(PlayerId::Timeline, shown[r].start, false);
        }
    }

    fn export_edit_index(&mut self, ctx: &egui::Context) {
        let stem = (self.snap.project.as_ref())
            .and_then(|s| s.path.file_stem())
            .map_or("timeline".into(), |s| s.to_string_lossy().into_owned());
        let file = format!("{stem} Edit Index.csv");
        let dialogs = self.dialogs.clone();
        let folder = (self.folders.get(Kind::Exports))
            .or_else(|| self.project_folder())
            .unwrap_or_else(|| PathBuf::from("."));
        self.index_view.saving = Some(Picked::ask(ctx, move || {
            dialogs.save_file("Export Edit Index", &folder, &file, &["csv", "txt"])
        }));
    }

    fn index_export_done(&mut self) {
        let Some(picked) = &self.index_view.saving else {
            return;
        };
        let Some(path) = picked.take() else {
            return;
        };
        self.index_view.saving = None;
        let (Some(path), Some(p)) = (path, self.project_shared()) else {
            return;
        };
        let cols = &self.index_view.edit_cols;
        let columns: Vec<IndexColumn> = cols.shown().iter().map(|&c| IndexColumn::ALL[c]).collect();
        let mut params = json!({
            "filter": self.index_view.filter,
            "out": path,
            "columns": columns,
            "overwrite": true,
        });
        let tracks = self.active_tracks(&p);
        if !tracks.is_empty() {
            params["tracks"] = json!(tracks);
        }
        self.send("timeline.index", params);
    }

    fn track_index(&mut self, ui: &mut egui::Ui, p: &Arc<Project>) {
        let rows = track_rows(p, self.index_view.kinds);
        let mut sets: Vec<Value> = Vec::new();
        let mut menu_sets: Vec<Value> = Vec::new();
        let mut renamed = None;
        let mut removed = None;
        let IndexView {
            track_cols,
            picked_tracks,
            renaming,
            ..
        } = &mut self.index_view;
        let picked = |r: usize| picked_tracks.contains(&rows[r].id);
        let out = table(
            ui,
            Table {
                id: "track-index",
                titles: &TRACK_TITLES,
                rows: rows.len(),
                picked: &picked,
                scroll_to: None,
            },
            track_cols,
            &mut |ui, r, c| {
                let row = &rows[r];
                let set = |key: &str, on: bool| json!({ "track": row.id, key: on });
                match c {
                    0 => cell_text(ui, &row.id),
                    1 => match renaming.as_mut().filter(|(id, _)| *id == row.id) {
                        Some((_, text)) => {
                            let (done, gone) = text_cell(ui, text);
                            if done {
                                renamed = Some((row.id.clone(), text.clone()));
                            }
                            if done || gone {
                                *renaming = None;
                            }
                        }
                        None => {
                            if click_cell(ui, &row.name) {
                                *renaming = Some((row.id.clone(), row.name.clone()));
                            }
                        }
                    },
                    2 => {
                        if let Some(on) = switch(ui, Some(row.locked)) {
                            sets.push(set("locked", on));
                        }
                    }
                    3 => {
                        let key = if row.kind == 2 {
                            "shown"
                        } else {
                            "video_enabled"
                        };
                        if let Some(on) = switch(ui, row.enabled) {
                            sets.push(set(key, on));
                        }
                    }
                    4 => {
                        if let Some(on) = switch(ui, row.solo) {
                            sets.push(set("solo", on));
                        }
                    }
                    5 => {
                        if let Some(on) = switch(ui, row.muted) {
                            sets.push(set("muted", on));
                        }
                    }
                    _ => cell_text(ui, &row.format.map(TrackFormat::label).unwrap_or_default()),
                }
            },
            Some(&mut |ui, r| {
                let row = &rows[r];
                if ui.button("Delete Tracks").clicked() {
                    let mut ids = picked_tracks.clone();
                    if !ids.contains(&row.id) {
                        ids = vec![row.id.clone()];
                    }
                    removed = Some(ids);
                    ui.close();
                }
                if row.format.is_some() {
                    ui.menu_button("Change Track Type To", |ui| {
                        for f in TrackFormat::NAMED {
                            if ui
                                .selectable_label(row.format == Some(f), f.label())
                                .clicked()
                            {
                                menu_sets.push(json!({ "track": row.id, "format": f }));
                                ui.close();
                            }
                        }
                    });
                }
            }),
        );
        if let Some(r) = out.clicked {
            let id = rows[r].id.clone();
            let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);
            match (add, picked_tracks.iter().position(|t| *t == id)) {
                (true, Some(i)) => {
                    picked_tracks.remove(i);
                }
                (true, None) => picked_tracks.push(id),
                (false, _) => *picked_tracks = vec![id],
            }
        }
        if let Some((id, name)) = renamed {
            sets.push(json!({ "track": id, "name": name }));
        }
        sets.extend(menu_sets);
        self.send_each("track.set", sets);
        if let Some(mut ids) = removed {
            removal_order(&mut ids);
            self.index_view.picked_tracks.clear();
            let gone: Vec<Value> = (ids.iter())
                .map(|t| json!({ "track": t, "force": true }))
                .collect();
            self.send_each("track.remove", gone);
        }
    }

    fn marker_index(&mut self, ui: &mut egui::Ui, p: &Arc<Project>) {
        ui.horizontal(|ui| {
            ui.label(dim("Search"));
            ui.add(egui::TextEdit::singleline(&mut self.index_view.search).desired_width(160.0));
        });
        let v = &mut self.index_view;
        let search = v.search.to_lowercase();
        let mut rows: Vec<&Marker> = (p.markers.iter())
            .filter(|k| v.marker_color.as_ref().is_none_or(|c| k.color == *c))
            .filter(|k| k.name.to_lowercase().contains(&search))
            .collect();
        if let Some((c, down)) = v.sort {
            rows.sort_by(|a, b| {
                let order = match c {
                    0 => a.color.cmp(&b.color),
                    1 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                    3 => a.duration.cmp(&b.duration),
                    4 => a.note.cmp(&b.note),
                    _ => a.at.cmp(&b.at),
                };
                if down { order.reverse() } else { order }
            });
        }
        let mut sets: Vec<Value> = Vec::new();
        let IndexView {
            marker_cols,
            editing,
            sort,
            ..
        } = v;
        let none = |_: usize| false;
        let out = table(
            ui,
            Table {
                id: "marker-index",
                titles: &MARKER_TITLES,
                rows: rows.len(),
                picked: &none,
                scroll_to: None,
            },
            marker_cols,
            &mut |ui, r, c| {
                let k = rows[r];
                match c {
                    0 => swatch(ui, marker_color(&k.color)),
                    2 => cell_text(ui, &p.timecode(k.at)),
                    3 => cell_text(ui, &p.length_timecode(k.duration)),
                    _ => {
                        let key = if c == 1 { "name" } else { "note" };
                        let now = if c == 1 { &k.name } else { &k.note };
                        match editing
                            .as_mut()
                            .filter(|(id, col, _)| *id == k.id && *col == c)
                        {
                            Some((_, _, text)) => {
                                let (done, gone) = text_cell(ui, text);
                                if done && text != now {
                                    sets.push(json!({ "marker": k.id, key: text }));
                                }
                                if done || gone {
                                    *editing = None;
                                }
                            }
                            None => {
                                if click_cell(ui, now) {
                                    *editing = Some((k.id.clone(), c, now.clone()));
                                }
                            }
                        }
                    }
                }
            },
            None,
        );
        if let Some(c) = out.header {
            *sort = match *sort {
                Some((s, down)) if s == c => Some((c, !down)),
                _ => Some((c, false)),
            };
        }
        let seek = out.doubled.map(|r| rows[r].at);
        self.send_each("markers.set", sets);
        if let Some(at) = seek {
            self.seek(PlayerId::Timeline, at, false);
        }
    }
}
