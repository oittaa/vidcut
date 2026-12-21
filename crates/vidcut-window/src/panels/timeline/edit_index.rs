use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Align2, Color32, CursorIcon, Rect, Sense, Stroke, pos2, vec2};
use vidcut_base::lru::Lru;
use vidcut_commands::{
    AnyTrackRef, IndexFilter, MarkersExport, MarkersSet, Request, TimelineCommand, TimelineIndex,
    TrackRef, TrackSet,
};
use vidcut_project::model::{
    Clip, ClipId, MarkerId, Project, SubtitleTrack, Timed, TrackFormat, TrackId, TrackKind,
    TrackSlot, TrackView, TransitionId,
};
use vidcut_settings::preferences::{IndexColumn, IndexColumnLayout};

use crate::bridge;
use crate::bridge::PlayerId;
use crate::controls::ask::Picked;
use crate::controls::dialog::{self, NamePrompt};
use crate::controls::folders::Kind;
use crate::controls::reach::Reach;
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::controls::tiles;
use crate::frame::workspace::Workspace;
use crate::panels::timeline::RowTrack;
use crate::panels::timeline::paint::marker_color;
use vidcut_project::lookup;
use vidcut_project::lookup::index::{IndexRow, MarkerRow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndexTab {
    Edits,
    Tracks,
    Markers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum MarkerMode {
    #[default]
    List,
    Thumbnails,
}

fn row_track_ref(track: RowTrack) -> AnyTrackRef {
    match track {
        RowTrack::Track(id) => AnyTrackRef::from(id),
        RowTrack::Subtitle(id) => AnyTrackRef::from(id),
    }
}

const ROW_HEIGHT: f32 = 22.0;
const BORDER_GRAB: f32 = 4.0;
const NARROWEST: f32 = 20.0;
const WIDEST: f32 = 2000.0;
const CELL_PAD: f32 = 4.0;

type MarkerKey = (Option<ClipId>, MarkerId);

fn marker_key(k: &MarkerRow) -> MarkerKey {
    (k.clip, k.id)
}

fn track_drop_target(src_slot: usize, target_slot: usize, above_center: bool) -> Option<usize> {
    let gap = if above_center {
        target_slot
    } else {
        target_slot + 1
    };
    if gap == src_slot || gap == src_slot + 1 {
        None
    } else if gap < src_slot {
        Some(gap)
    } else {
        Some(gap - 1)
    }
}

fn marker_thumb(
    tiles: Option<&dyn bridge::Strips>,
    ctx: &egui::Context,
    p: &Project,
    row: &MarkerRow,
    px: f32,
) -> Option<bridge::Picture> {
    let tiles = tiles?;
    let mid = row.media?;
    let frame = row.source_frame?;
    let m = p.media(mid)?;
    crate::panels::pool::tile_picture(tiles, ctx, p, m, frame, px, 24)
}

#[derive(Debug, Clone)]
pub(super) struct Columns {
    pub(super) order: Vec<usize>,
    pub(super) hidden: Vec<bool>,
    pub(super) widths: Vec<f32>,
    moving: Option<usize>,
}

impl Columns {
    pub(super) fn new(widths: &[f32]) -> Self {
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

    fn apply_edit_layout(&mut self, layout: &IndexColumnLayout) {
        self.widths = EDIT_WIDTHS.to_vec();
        self.hidden = vec![true; IndexColumn::ALL.len()];
        let mut order: Vec<usize> = Vec::with_capacity(IndexColumn::ALL.len());
        for (i, col) in layout.columns.iter().enumerate() {
            if let Some(idx) = IndexColumn::ALL.iter().position(|c| c == col) {
                self.hidden[idx] = false;
                if let Some(&w) = layout.widths.get(i) {
                    self.widths[idx] = w.clamp(NARROWEST, WIDEST);
                }
                order.push(idx);
            }
        }
        for idx in 0..IndexColumn::ALL.len() {
            if !order.contains(&idx) {
                order.push(idx);
            }
        }
        self.order = order;
    }
}

#[derive(Debug, Default)]
pub(super) struct Out {
    pub(super) clicked: Option<usize>,
    pub(super) doubled: Option<usize>,
    pub(super) header: Option<usize>,
    pub(super) rows_rect: Option<Rect>,
}

pub(super) struct Table<'a> {
    pub(super) id: &'a str,
    pub(super) titles: &'a [&'a str],
    pub(super) rows: usize,
    pub(super) picked: &'a dyn Fn(usize) -> bool,
    pub(super) scroll_to: Option<usize>,
}

type RowMenu<'a> = &'a mut dyn FnMut(&mut egui::Ui, usize);
type HeadMenu<'a> = &'a mut dyn FnMut(&mut egui::Ui);

pub(super) fn table(
    ui: &mut egui::Ui,
    t: Table,
    cols: &mut Columns,
    cell: &mut dyn FnMut(&mut egui::Ui, usize, usize),
    row_menu: Option<RowMenu<'_>>,
) -> Out {
    table_with_head(ui, t, cols, cell, row_menu, None)
}

fn table_with_head(
    ui: &mut egui::Ui,
    t: Table,
    cols: &mut Columns,
    cell: &mut dyn FnMut(&mut egui::Ui, usize, usize),
    mut row_menu: Option<RowMenu<'_>>,
    extra_head: Option<HeadMenu<'_>>,
) -> Out {
    let mut out = Out::default();
    egui::ScrollArea::horizontal()
        .id_salt((t.id, "across"))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            header(ui, &t, cols, &mut out, extra_head);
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
                    out.rows_rect = Some(match out.rows_rect {
                        Some(prev) => prev.union(rect),
                        None => rect,
                    });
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
                        let pad = if w <= 22.0 { 0.0 } else { CELL_PAD };
                        let inner = place.shrink2(vec2(pad, 0.0));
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

fn header(
    ui: &mut egui::Ui,
    t: &Table,
    cols: &mut Columns,
    out: &mut Out,
    mut extra: Option<&mut dyn FnMut(&mut egui::Ui)>,
) {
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
        resp.context_menu(|ui| {
            column_menu(ui, t.titles, cols);
            if let Some(menu) = extra.as_deref_mut() {
                ui.separator();
                menu(ui);
            }
        });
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
            cols.widths[c] = (cols.widths[c] + edge.drag_delta().x).clamp(NARROWEST, WIDEST);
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

pub(super) fn swatch(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
}

fn click_cell(ui: &mut egui::Ui, text: &str) -> bool {
    cell_text(ui, text);
    ui.allocate_rect(ui.max_rect(), Sense::click()).clicked()
}

pub(super) fn cell_text(ui: &mut egui::Ui, text: &str) {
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
const MARKER_ROWS_KEPT: usize = 2;

type RowsKey = (usize, u64, usize, IndexFilter, Vec<TrackId>);
type MarkersKey = (usize, u64, Option<String>, String, Option<(usize, bool)>);

#[derive(Debug)]
struct EditRows {
    rows: Vec<IndexRow>,
    clips: Reach,
    all: Reach,
}

impl EditRows {
    fn of(rows: Vec<IndexRow>) -> Self {
        let clip_end = |r: &IndexRow| r.clip.is_some().then_some(r.end);
        Self {
            clips: Reach::of(rows.iter().map(clip_end)),
            all: Reach::of(rows.iter().map(|r| Some(r.end))),
            rows,
        }
    }

    fn of_clip(&self, c: Timed<&Clip>) -> Option<usize> {
        let from = self.rows.partition_point(|r| r.start < c.start);
        let mut same = self.rows[from..].iter().take_while(|r| r.start == c.start);
        let at = same.position(|r| r.clip == Some(c.id))?;
        Some(from + at)
    }

    fn under(&self, at: i64) -> Option<usize> {
        let held = |reach: &Reach| {
            let i = reach.first_past(at);
            self.rows.get(i).filter(|r| r.start <= at).map(|_| i)
        };
        held(&self.clips).or_else(|| held(&self.all))
    }
}

const EDIT_WIDTHS: [f32; 19] = [
    38.0, 34.0, 24.0, 36.0, 92.0, 92.0, 100.0, 92.0, 92.0, 160.0, 92.0, 92.0, 100.0, 64.0, 70.0,
    84.0, 64.0, 180.0, 140.0,
];

const TRACK_TITLES: [&str; 11] = [
    "Color", "#", "Name", "Lock", "Enable", "Solo", "Mute", "Format", "Monitor", "ADC", "VCA",
];
const TRACK_WIDTHS: [f32; 11] = [
    20.0, 36.0, 130.0, 40.0, 50.0, 40.0, 40.0, 84.0, 56.0, 74.0, 56.0,
];

const MARKER_TITLES: [&str; 9] = [
    "#", "Frame", "Name", "Start TC", "End TC", "Duration", "Color", "Notes", "Keyword",
];
const MARKER_WIDTHS: [f32; 9] = [32.0, 44.0, 130.0, 88.0, 88.0, 80.0, 76.0, 180.0, 130.0];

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

#[derive(Debug, Clone)]
enum LayoutAction {
    Use(Option<String>),
    Create,
    Delete(String),
}

pub(super) struct IndexView {
    filter: IndexFilter,
    active: bool,
    edit_cols: Columns,
    track_cols: Columns,
    marker_cols: Columns,
    kept: Lru<RowsKey, Arc<EditRows>, INDEX_ROWS_KEPT>,
    markers: Lru<MarkersKey, Arc<Vec<MarkerRow>>, MARKER_ROWS_KEPT>,
    kinds: [bool; 3],
    picked_tracks: Vec<RowTrack>,
    dragging_track: Option<(RowTrack, usize)>,
    renaming: Option<(RowTrack, String)>,
    marker_color: Option<String>,
    marker_mode: MarkerMode,
    picked_marker: Option<MarkerKey>,
    search: String,
    sort: Option<(usize, bool)>,
    editing: Option<(MarkerKey, usize, String)>,
    saving: Option<Picked>,
    saving_pdf: Option<Picked>,
    creating_layout: Option<(String, bool)>,
    applied_layout: Option<(Option<String>, Option<IndexColumnLayout>)>,
    followed: Option<(Option<ClipId>, Option<TransitionId>)>,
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
            markers: Lru::default(),
            kinds: [true; 3],
            picked_tracks: Vec::new(),
            dragging_track: None,
            renaming: None,
            marker_color: None,
            marker_mode: MarkerMode::List,
            picked_marker: None,
            search: String::new(),
            sort: None,
            editing: None,
            saving: None,
            saving_pdf: None,
            creating_layout: None,
            applied_layout: None,
            followed: None,
        }
    }
}

impl IndexView {
    pub(super) fn clear_project_state(&mut self) {
        self.kept.clear();
        self.markers.clear();
        self.picked_tracks.clear();
        self.dragging_track = None;
        self.renaming = None;
        self.picked_marker = None;
        self.editing = None;
        self.followed = None;
    }
}

struct TrackRow {
    track: RowTrack,
    place: String,
    order: usize,
    kind: usize,
    color: Option<String>,
    bar_color: Color32,
    name: String,
    locked: bool,
    enabled: Option<bool>,
    solo: Option<bool>,
    muted: Option<bool>,
    format: Option<TrackFormat>,
    monitor: Option<bool>,
    adc: Option<bool>,
    adc_latency: u32,
    vca: Option<String>,
}

fn track_rows(p: &Project, sheet_id: &SheetId, kinds: [bool; 3]) -> Vec<TrackRow> {
    let mut out = Vec::new();
    let sample_rate = p.flat_settings().sample_rate;
    for want in [TrackKind::Video, TrackKind::Audio] {
        let kind = usize::from(want == TrackKind::Audio);
        if !kinds[kind] {
            continue;
        }
        let mut tracks: Vec<TrackView<'_>> = p
            .tracks(sheet_id)
            .iter()
            .filter(|t| t.kind == want)
            .collect();
        if want == TrackKind::Video {
            tracks.sort_by_key(|t| std::cmp::Reverse(t.number()));
        } else {
            tracks.sort_by_key(|t| t.number());
        }
        for t in tracks {
            let audio = t.kind == TrackKind::Audio;
            let bar_color =
                theme::clip_color(lookup::track_color(t)).unwrap_or_else(|| theme::colors().accent);
            out.push(TrackRow {
                track: RowTrack::Track(t.id),
                place: t.place(),
                order: t.number(),
                kind,
                color: t.color.clone(),
                bar_color,
                name: t.name.clone().unwrap_or_default(),
                locked: t.locked,
                enabled: (!audio).then_some(t.video_enabled),
                solo: audio.then_some(t.solo),
                muted: audio.then_some(t.muted),
                format: audio.then_some(t.format),
                monitor: audio.then_some(t.monitor),
                adc: audio.then_some(t.adc),
                adc_latency: lookup::tracks::track_latency_samples(t.head, sample_rate),
                vca: audio.then(|| t.vca.map(|v| v.to_string())).flatten(),
            });
        }
    }
    if kinds[2] {
        let bar_color = theme::colors().text_dim;
        for (at, s) in p.subtitles(sheet_id).iter().enumerate().rev() {
            out.push(TrackRow {
                track: RowTrack::Subtitle(s.id),
                place: SubtitleTrack::place(at),
                order: at + 1,
                kind: 2,
                color: None,
                bar_color,
                name: s.name.clone().unwrap_or_default(),
                locked: s.locked,
                enabled: Some(s.shown),
                solo: None,
                muted: None,
                format: None,
                monitor: None,
                adc: None,
                adc_latency: 0,
                vca: None,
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

fn column_layouts_submenu(
    ui: &mut egui::Ui,
    active: Option<&str>,
    layouts: &BTreeMap<String, IndexColumnLayout>,
) -> Option<LayoutAction> {
    let mut act = None;
    ui.menu_button("Column Layouts", |ui| {
        if ui.selectable_label(active.is_none(), "Default").clicked() {
            act = Some(LayoutAction::Use(None));
            ui.close();
        }
        if !layouts.is_empty() {
            ui.separator();
            for name in layouts.keys() {
                if ui
                    .selectable_label(active == Some(name.as_str()), name)
                    .clicked()
                {
                    act = Some(LayoutAction::Use(Some(name.clone())));
                    ui.close();
                }
            }
        }
        ui.separator();
        if ui.button("Create Column Layout...").clicked() {
            act = Some(LayoutAction::Create);
            ui.close();
        }
        ui.add_enabled_ui(!layouts.is_empty(), |ui| {
            ui.menu_button("Delete Column Layout", |ui| {
                for name in layouts.keys() {
                    if ui.button(name).clicked() {
                        act = Some(LayoutAction::Delete(name.clone()));
                        ui.close();
                    }
                }
            });
        });
    });
    act
}

impl Workspace {
    pub(crate) fn index_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        self.pool.unfocus();
        self.index_export_done(sheet_id);
        self.marker_pdf_done();
        self.sync_column_layout();
        self.column_layout_window(ui.ctx());
        let Some(p) = self.project_shared() else {
            ui.label(dim("Open a project to see its index"));
            return;
        };
        let mut export_csv = false;
        let mut export_pdf = false;
        let mut layout_act = None;
        let active_layout = self.snap.index_layout.clone();
        let saved_layouts = self.snap.index_layouts.clone();
        ui.horizontal(|ui| {
            for (tab, label) in [
                (IndexTab::Edits, "Edit Index"),
                (IndexTab::Tracks, "Tracks"),
                (IndexTab::Markers, "Markers"),
            ] {
                if ui
                    .selectable_label(self.pages.edit().index == tab, label)
                    .clicked()
                {
                    self.pages.set_index(tab);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("Options", |ui| match self.pages.edit().index {
                    IndexTab::Edits => {
                        let (exp, act) = self.timeline.edit_index_menu(
                            ui,
                            active_layout.as_deref(),
                            &saved_layouts,
                        );
                        export_csv = exp;
                        layout_act = act;
                    }
                    IndexTab::Tracks => self.timeline.track_index_menu(ui),
                    IndexTab::Markers => export_pdf = self.timeline.marker_index_menu(ui),
                });
                if self.pages.edit().index == IndexTab::Markers {
                    if ui
                        .selectable_label(
                            self.timeline.index.marker_mode == MarkerMode::Thumbnails,
                            "Thumbnails",
                        )
                        .clicked()
                    {
                        self.timeline.index.marker_mode = MarkerMode::Thumbnails;
                    }
                    if ui
                        .selectable_label(
                            self.timeline.index.marker_mode == MarkerMode::List,
                            "List",
                        )
                        .clicked()
                    {
                        self.timeline.index.marker_mode = MarkerMode::List;
                    }
                }
            });
        });
        ui.separator();
        if let Some(act) = layout_act {
            self.run_layout_action(act);
        }
        if export_csv {
            self.export_edit_index(ui.ctx());
        }
        if export_pdf {
            self.export_markers_pdf(ui.ctx());
        }
        match self.pages.edit().index {
            IndexTab::Edits => self.edit_index(sheet_id, ui, &p),
            IndexTab::Tracks => self.track_index(sheet_id, ui, &p),
            IndexTab::Markers => self.marker_index(sheet_id, ui, &p),
        }
    }

    fn sync_column_layout(&mut self) {
        let active = self.snap.index_layout.clone();
        let layout = active
            .as_deref()
            .and_then(|n| self.snap.index_layouts.get(n))
            .cloned();
        let want = (active, layout);
        if self.timeline.index.applied_layout.as_ref() == Some(&want) {
            return;
        }
        match &want.1 {
            Some(l) => self.timeline.index.edit_cols.apply_edit_layout(l),
            None => self.timeline.index.edit_cols = Columns::new(&EDIT_WIDTHS),
        }
        self.timeline.index.applied_layout = Some(want);
    }

    fn run_layout_action(&mut self, act: LayoutAction) {
        match act {
            LayoutAction::Use(name) => {
                if name.is_none() {
                    self.timeline.index.edit_cols = Columns::new(&EDIT_WIDTHS);
                } else if let Some(l) = name
                    .as_deref()
                    .and_then(|n| self.snap.index_layouts.get(n))
                    .cloned()
                {
                    self.timeline.index.edit_cols.apply_edit_layout(&l);
                }
                self.send_request(Request::Timeline(TimelineCommand::IndexLayoutsUse { name }));
            }
            LayoutAction::Create => {
                self.timeline.index.creating_layout = Some((String::new(), true));
            }
            LayoutAction::Delete(name) => {
                self.send_request(Request::Timeline(TimelineCommand::IndexLayoutsDelete {
                    name,
                }));
            }
        }
    }

    fn column_layout_window(&mut self, ctx: &egui::Context) {
        let Some((mut name, mut focus)) = self.timeline.index.creating_layout.take() else {
            return;
        };
        let prompt = NamePrompt {
            title: "Create Column Layout",
            form_id: "create-column-layout",
            ok: "Create",
            empty_why: Some("Enter a name"),
        };
        match dialog::name_window(ctx, prompt, &mut name, &mut focus, |_, _| {}) {
            Some(true) => {
                let cols = &self.timeline.index.edit_cols;
                let shown = cols.shown();
                let columns: Vec<IndexColumn> =
                    shown.iter().map(|&c| IndexColumn::ALL[c]).collect();
                let widths: Vec<f32> = shown.iter().map(|&c| cols.widths[c]).collect();
                self.send_request(Request::Timeline(TimelineCommand::IndexLayoutsSave {
                    name: name.trim().to_owned(),
                    columns,
                    widths,
                    overwrite: true,
                }));
            }
            Some(false) => {}
            None => self.timeline.index.creating_layout = Some((name, focus)),
        }
    }

    fn index_rows(
        &mut self,
        sheet_id: &SheetId,
        p: &Arc<Project>,
        tracks: &[TrackId],
    ) -> Arc<EditRows> {
        let filter = self.timeline.index.filter.clone();
        let missing = self.snap.missing.clone();
        let key = (
            Arc::as_ptr(p) as usize,
            p.rev,
            Arc::as_ptr(&missing) as usize,
            filter,
            tracks.to_vec(),
        );
        if let Some(rows) = self.timeline.index.kept.get(&key) {
            return rows.clone();
        }
        let present = |m: &vidcut_project::model::Media| !missing.contains(&m.id);
        let rows = bridge::ask().index_rows(p, sheet_id, &key.3, tracks, &present);
        let rows = Arc::new(EditRows::of(rows));
        self.timeline.index.kept.insert(key, rows.clone());
        rows
    }

    fn edit_index(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, p: &Arc<Project>) {
        let tracks = self.timeline.active_tracks(p, sheet_id);
        let kept = self.index_rows(sheet_id, p, &tracks);
        let at = self.snap.timeline.position;
        let shown = match self.timeline.index.filter {
            IndexFilter::Audio => None,
            _ => p.shown_clip(sheet_id, at).and_then(|c| kept.of_clip(c)),
        };
        let current = shown.or_else(|| kept.under(at));
        let rows = &kept.rows;
        let now =
            (current.map(|i| (rows[i].clip, rows[i].transition))).filter(|n| *n != (None, None));
        let scroll_to = current.filter(|_| self.timeline.index.followed != now);
        self.timeline.index.followed = now;
        let titles: Vec<&str> = IndexColumn::ALL.iter().map(|c| c.title()).collect();
        let picked = |r: usize| Some(r) == current;
        let active_layout = self.snap.index_layout.clone();
        let saved_layouts = self.snap.index_layouts.clone();
        let mut layout_act = None;
        let out = table_with_head(
            ui,
            Table {
                id: "edit-index",
                titles: &titles,
                rows: rows.len(),
                picked: &picked,
                scroll_to,
            },
            &mut self.timeline.index.edit_cols,
            &mut |ui, r, c| cell_text(ui, &rows[r].cell(IndexColumn::ALL[c])),
            None,
            Some(&mut |ui| {
                if let Some(act) =
                    column_layouts_submenu(ui, active_layout.as_deref(), &saved_layouts)
                {
                    layout_act = Some(act);
                }
            }),
        );
        if let Some(act) = layout_act {
            self.run_layout_action(act);
        }
        if let Some(r) = out.clicked.or(out.doubled) {
            self.seek(PlayerId::Timeline, rows[r].start, false);
        }
    }

    fn export_edit_index(&mut self, ctx: &egui::Context) {
        let stem = (self.snap.project.as_ref())
            .and_then(|s| s.path.file_stem())
            .map_or("timeline".into(), |s| s.to_string_lossy().into_owned());
        let file = format!("{stem} Edit Index.csv");
        let dialogs = self.desk.pickers.clone();
        let folder = (self.desk.folders.get(Kind::Exports))
            .or_else(|| self.project_folder())
            .unwrap_or_else(|| PathBuf::from("."));
        self.timeline.index.saving = Some(Picked::ask(
            ctx,
            dialogs.save_file("Export Edit Index", &folder, &file, &["csv", "txt"]),
        ));
    }

    fn index_export_done(&mut self, sheet_id: &SheetId) {
        let Some(picked) = &self.timeline.index.saving else {
            return;
        };
        let Some(path) = picked.take() else {
            return;
        };
        self.timeline.index.saving = None;
        let (Some(path), Some(p)) = (path, self.project_shared()) else {
            return;
        };
        let cols = &self.timeline.index.edit_cols;
        let columns: Vec<IndexColumn> = cols.shown().iter().map(|&c| IndexColumn::ALL[c]).collect();
        let tracks: Vec<TrackRef> = self
            .timeline
            .active_tracks(&p, sheet_id)
            .into_iter()
            .map(TrackRef::Id)
            .collect();
        self.send_request(Request::Timeline(TimelineCommand::TimelineIndex(
            TimelineIndex {
                filter: self.timeline.index.filter.clone(),
                tracks,
                out: Some(path),
                columns,
                layout: None,
                overwrite: true,
            },
        )));
    }

    fn export_markers_pdf(&mut self, ctx: &egui::Context) {
        let stem = (self.snap.project.as_ref())
            .and_then(|s| s.path.file_stem())
            .map_or("timeline".into(), |s| s.to_string_lossy().into_owned());
        let file = format!("{stem} Markers Report.pdf");
        let dialogs = self.desk.pickers.clone();
        let folder = (self.desk.folders.get(Kind::Exports))
            .or_else(|| self.project_folder())
            .unwrap_or_else(|| PathBuf::from("."));
        self.timeline.index.saving_pdf = Some(Picked::ask(
            ctx,
            dialogs.save_file("Export Markers Report", &folder, &file, &["pdf"]),
        ));
    }

    fn marker_pdf_done(&mut self) {
        let Some(picked) = &self.timeline.index.saving_pdf else {
            return;
        };
        let Some(path) = picked.take() else {
            return;
        };
        self.timeline.index.saving_pdf = None;
        let Some(path) = path else {
            return;
        };
        self.send_request(Request::Timeline(TimelineCommand::MarkersExport(
            MarkersExport {
                color: self.timeline.index.marker_color.clone(),
                overwrite: true,
                ..MarkersExport::new(path)
            },
        )));
    }

    fn track_index(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, p: &Arc<Project>) {
        let rows = track_rows(p, sheet_id, self.timeline.index.kinds);
        let mut sets: Vec<TrackSet> = Vec::new();
        let mut menu_sets: Vec<TrackSet> = Vec::new();
        let mut renamed: Option<(RowTrack, String)> = None;
        let mut removed: Option<Vec<RowTrack>> = None;
        let mut moved: Option<(RowTrack, RowTrack)> = None;
        let mut clicked_row: Option<usize> = None;
        let mut row_rects: Vec<(usize, Rect)> = Vec::new();
        let IndexView {
            track_cols,
            picked_tracks,
            dragging_track,
            renaming,
            ..
        } = &mut self.timeline.index;
        let picked = |r: usize| picked_tracks.contains(&rows[r].track);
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
                let set = |f: fn(&mut TrackSet, bool), on: bool| {
                    let mut s = TrackSet::new(row_track_ref(row.track));
                    f(&mut s, on);
                    s
                };
                match c {
                    0 => {
                        let rect = ui.max_rect();
                        let bar = Rect::from_min_max(
                            pos2(rect.left() + 2.0, rect.top() + 1.0),
                            pos2(rect.left() + 7.0, rect.bottom() - 1.0),
                        );
                        ui.painter().rect_filled(bar, 1.0, row.bar_color);
                    }
                    1 => {
                        let rect = ui.max_rect();
                        row_rects.push((r, rect));
                        cell_text(ui, &row.place);
                        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
                        if resp.hovered() || resp.dragged() {
                            ui.ctx().set_cursor_icon(CursorIcon::Grab);
                        }
                        if resp.clicked() {
                            clicked_row = Some(r);
                        }
                        if resp.drag_started() {
                            *dragging_track = Some((row.track, row.kind));
                        }
                    }
                    2 => match renaming.as_mut().filter(|(id, _)| *id == row.track) {
                        Some((_, text)) => {
                            let (done, gone) = text_cell(ui, text);
                            if done {
                                renamed = Some((row.track, text.clone()));
                            }
                            if done || gone {
                                *renaming = None;
                            }
                        }
                        None => {
                            if click_cell(ui, &row.name) {
                                *renaming = Some((row.track, row.name.clone()));
                            }
                        }
                    },
                    3 => {
                        if let Some(on) = switch(ui, Some(row.locked)) {
                            sets.push(set(|s, on| s.locked = Some(on), on));
                        }
                    }
                    4 => {
                        let field: fn(&mut TrackSet, bool) = if row.kind == 2 {
                            |s, on| s.shown = Some(on)
                        } else {
                            |s, on| s.video_enabled = Some(on)
                        };
                        if let Some(on) = switch(ui, row.enabled) {
                            sets.push(set(field, on));
                        }
                    }
                    5 => {
                        if let Some(on) = switch(ui, row.solo) {
                            sets.push(set(|s, on| s.solo = Some(on), on));
                        }
                    }
                    6 => {
                        if let Some(on) = switch(ui, row.muted) {
                            sets.push(set(|s, on| s.muted = Some(on), on));
                        }
                    }
                    7 => cell_text(ui, &row.format.map(TrackFormat::label).unwrap_or_default()),
                    8 => {
                        if let Some(on) = switch(ui, row.monitor) {
                            sets.push(set(|s, on| s.monitor = Some(on), on));
                        }
                    }
                    9 => {
                        if let Some(on) = switch(ui, row.adc) {
                            sets.push(set(|s, on| s.adc = Some(on), on));
                        }
                        if row.adc.is_some() && row.adc_latency > 0 {
                            ui.label(dim(row.adc_latency.to_string()));
                        }
                    }
                    _ => cell_text(ui, row.vca.as_deref().unwrap_or_default()),
                }
            },
            Some(&mut |ui, r| {
                let row = &rows[r];
                if row.kind != 2 {
                    ui.menu_button("Change Track Color", |ui| {
                        if let Some(color) =
                            crate::panels::timeline::track_color_menu(ui, row.color.as_deref())
                        {
                            let mut targets: Vec<RowTrack> = if picked_tracks.contains(&row.track) {
                                rows.iter()
                                    .filter(|r| picked_tracks.contains(&r.track) && r.kind != 2)
                                    .map(|r| r.track)
                                    .collect()
                            } else {
                                vec![row.track]
                            };
                            if targets.is_empty() {
                                targets.push(row.track);
                            }
                            for id in targets {
                                menu_sets.push(TrackSet {
                                    color: Some(color.clone()),
                                    ..TrackSet::new(row_track_ref(id))
                                });
                            }
                            ui.close();
                        }
                    });
                }
                if row.format.is_some() {
                    ui.menu_button("Change Track Type To", |ui| {
                        for f in TrackFormat::NAMED {
                            if ui
                                .selectable_label(row.format == Some(f), f.label())
                                .clicked()
                            {
                                menu_sets.push(TrackSet {
                                    format: Some(f),
                                    ..TrackSet::new(row_track_ref(row.track))
                                });
                                ui.close();
                            }
                        }
                    });
                }
                if ui.button("Delete Tracks").clicked() {
                    let mut ids: Vec<(usize, usize, RowTrack)> =
                        if picked_tracks.contains(&row.track) {
                            rows.iter()
                                .filter(|r| picked_tracks.contains(&r.track))
                                .map(|r| (r.kind, r.order, r.track))
                                .collect()
                        } else {
                            vec![(row.kind, row.order, row.track)]
                        };
                    ids.sort_by_key(|(k, n, _)| (*k, std::cmp::Reverse(*n)));
                    removed = Some(ids.into_iter().map(|(_, _, t)| t).collect::<Vec<_>>());
                    ui.close();
                }
            }),
        );
        if let Some((from_id, kind)) = *dragging_track {
            let down = ui.input(|i| i.pointer.primary_down());
            let ptr = ui.input(|i| i.pointer.interact_pos());
            let same_kind: Vec<usize> = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.kind == kind)
                .map(|(i, _)| i)
                .collect();
            let src_slot = same_kind.iter().position(|&r| rows[r].track == from_id);
            let target = ptr.and_then(|pos| {
                row_rects
                    .iter()
                    .filter(|&&(r, _)| rows[r].kind == kind)
                    .min_by(|(_, a), (_, b)| {
                        (a.center().y - pos.y)
                            .abs()
                            .total_cmp(&(b.center().y - pos.y).abs())
                    })
                    .and_then(|&(r, trect)| {
                        let slot = same_kind.iter().position(|&i| i == r)?;
                        Some((slot, trect))
                    })
            });
            let resolved = src_slot.zip(target).and_then(|(s, (t, trect))| {
                let above = ptr.is_some_and(|p| p.y < trect.center().y);
                let dest = track_drop_target(s, t, above)?;
                Some((dest, trect, above))
            });
            if down {
                if let (Some((_, trect, above)), Some(table_rect)) = (resolved, out.rows_rect) {
                    let y = if above { trect.top() } else { trect.bottom() };
                    ui.painter().line_segment(
                        [pos2(table_rect.left(), y), pos2(table_rect.right(), y)],
                        Stroke::new(2.0, theme::colors().accent),
                    );
                }
            } else {
                *dragging_track = None;
                if let (Some(src), Some((dest, _, _))) = (src_slot, resolved) {
                    moved = Some((rows[same_kind[src]].track, rows[same_kind[dest]].track));
                }
            }
        }
        if let Some(r) = out.clicked.or(clicked_row) {
            let id = rows[r].track;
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
            sets.push(TrackSet {
                name: Some(name),
                ..TrackSet::new(row_track_ref(id))
            });
        }
        sets.extend(menu_sets);
        let requests = sets
            .into_iter()
            .map(|s| Request::Timeline(TimelineCommand::TrackSet(s)))
            .collect();
        self.send_requests(requests, None);
        if let Some((from, to)) = moved {
            self.send_request(Request::Timeline(TimelineCommand::TrackMove {
                track: row_track_ref(from),
                to: row_track_ref(to),
            }));
        }
        if let Some(ids) = removed {
            self.timeline.index.picked_tracks.clear();
            let gone = ids
                .into_iter()
                .map(|t| {
                    Request::Timeline(TimelineCommand::TrackRemove {
                        track: row_track_ref(t),
                        force: true,
                    })
                })
                .collect();
            self.send_requests(gone, None);
        }
    }

    fn marker_index(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, p: &Arc<Project>) {
        ui.horizontal(|ui| {
            ui.label(dim("Search"));
            ui.add(
                egui::TextEdit::singleline(&mut self.timeline.index.search).desired_width(160.0),
            );
        });
        let rows = self.timeline.marker_rows(sheet_id, p);
        match self.timeline.index.marker_mode {
            MarkerMode::List => self.marker_list(ui, p, &rows),
            MarkerMode::Thumbnails => self.marker_grid(ui, p, &rows),
        }
    }

    fn marker_list(&mut self, ui: &mut egui::Ui, p: &Arc<Project>, rows: &[MarkerRow]) {
        let ctx = ui.ctx().clone();
        let tiles = self.desk.tiles.as_deref();
        let mut sets: Vec<MarkersSet> = Vec::new();
        let IndexView {
            marker_cols,
            editing,
            sort,
            picked_marker,
            ..
        } = &mut self.timeline.index;
        let picked = |r: usize| picked_marker.as_ref() == Some(&marker_key(&rows[r]));
        let out = table(
            ui,
            Table {
                id: "marker-index",
                titles: &MARKER_TITLES,
                rows: rows.len(),
                picked: &picked,
                scroll_to: None,
            },
            marker_cols,
            &mut |ui, r, c| {
                let k = &rows[r];
                match c {
                    0 => cell_text(ui, &k.number.to_string()),
                    1 => {
                        let (rect, _) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::hover());
                        if let Some(tex) = marker_thumb(tiles, &ctx, p, k, 20.0) {
                            tiles::paint(&tex, ui.painter(), rect, Color32::WHITE);
                        } else {
                            ui.painter()
                                .rect_filled(rect, 2.0, theme::colors().panel_dark);
                            let stripe = Rect::from_min_max(
                                rect.left_top(),
                                pos2(rect.left() + 3.0, rect.bottom()),
                            );
                            ui.painter()
                                .rect_filled(stripe, 1.0, marker_color(&k.color));
                        }
                    }
                    3 => cell_text(ui, &k.start_tc),
                    4 => cell_text(ui, &k.end_tc),
                    5 => cell_text(ui, &k.duration_tc),
                    6 => {
                        swatch(ui, marker_color(&k.color));
                        ui.label(theme::color_title(&k.color));
                    }
                    2 | 7 | 8 => {
                        let key = marker_key(k);
                        let now = match c {
                            2 => k.name.clone(),
                            7 => k.note.clone(),
                            _ => k.keywords.join(", "),
                        };
                        match editing
                            .as_mut()
                            .filter(|(ek, col, _)| *ek == key && *col == c)
                        {
                            Some((_, _, text)) => {
                                let (done, gone) = text_cell(ui, text);
                                if done && *text != now {
                                    let mut payload = MarkersSet::new(k.id);
                                    match c {
                                        2 => payload.name = Some(text.clone()),
                                        7 => payload.note = Some(text.clone()),
                                        _ => {
                                            payload.keywords =
                                                Some(lookup::clean_keywords(vec![text.clone()]));
                                        }
                                    }
                                    sets.push(payload);
                                }
                                if done || gone {
                                    *editing = None;
                                }
                            }
                            None => {
                                if click_cell(ui, &now) {
                                    *editing = Some((key, c, now));
                                }
                            }
                        }
                    }
                    _ => {}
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
        if let Some(r) = out.clicked {
            *picked_marker = Some(marker_key(&rows[r]));
        }
        let seek = out.doubled.map(|r| rows[r].at);
        let requests = sets
            .into_iter()
            .map(|s| Request::Timeline(TimelineCommand::MarkersSet(s)))
            .collect();
        self.send_requests(requests, None);
        if let Some(at) = seek {
            self.seek(PlayerId::Timeline, at, false);
        }
    }

    fn marker_grid(&mut self, ui: &mut egui::Ui, p: &Arc<Project>, rows: &[MarkerRow]) {
        let ctx = ui.ctx().clone();
        let tiles = self.desk.tiles.as_deref();
        let mut seek = None;
        let avail = ui.available_width().max(160.0);
        let card_w = 164.0f32;
        let cols = ((avail / (card_w + 8.0)).floor() as usize).max(1);
        let row_count = rows.len().div_ceil(cols);
        let colors = theme::colors();
        let picked_marker = &mut self.timeline.index.picked_marker;
        egui::ScrollArea::vertical()
            .id_salt("marker-grid")
            .auto_shrink([false, false])
            .show_rows(ui, 146.0, row_count, |ui, range| {
                for chunk_i in range {
                    let start = chunk_i * cols;
                    let end = (start + cols).min(rows.len());
                    ui.horizontal(|ui| {
                        for k in &rows[start..end] {
                            let key = marker_key(k);
                            let selected = picked_marker.as_ref() == Some(&key);
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(card_w, 142.0), Sense::click());
                            let bg = if selected {
                                colors.selection
                            } else {
                                colors.panel_dark
                            };
                            ui.painter().rect_filled(rect, 4.0, bg);
                            ui.painter().rect_stroke(
                                rect,
                                4.0,
                                Stroke::new(1.0, colors.track),
                                egui::StrokeKind::Inside,
                            );
                            let pic = Rect::from_min_size(
                                pos2(rect.left() + 6.0, rect.top() + 6.0),
                                vec2(card_w - 12.0, 86.0),
                            );
                            let tex = ui
                                .is_rect_visible(rect)
                                .then(|| marker_thumb(tiles, &ctx, p, k, 90.0))
                                .flatten();
                            if let Some(tex) = tex {
                                tiles::paint(&tex, ui.painter(), pic, Color32::WHITE);
                            } else {
                                ui.painter().rect_filled(pic, 2.0, colors.track);
                                ui.painter().text(
                                    pic.center(),
                                    Align2::CENTER_CENTER,
                                    &k.start_tc,
                                    egui::TextStyle::Small.resolve(ui.style()),
                                    colors.text_dim,
                                );
                            }
                            let bar = Rect::from_min_size(pic.left_top(), vec2(pic.width(), 3.0));
                            ui.painter().rect_filled(bar, 1.0, marker_color(&k.color));
                            let mut ty = pic.bottom() + 4.0;
                            let title = if k.name.is_empty() {
                                format!("#{}", k.number)
                            } else {
                                format!("#{} {}", k.number, k.name)
                            };
                            let text_clip = Rect::from_min_max(
                                pos2(rect.left() + 6.0, ty),
                                pos2(rect.right() - 6.0, rect.bottom() - 4.0),
                            );
                            ui.painter().with_clip_rect(text_clip).text(
                                pos2(rect.left() + 6.0, ty),
                                Align2::LEFT_TOP,
                                title,
                                egui::TextStyle::Body.resolve(ui.style()),
                                colors.text,
                            );
                            ty += 15.0;
                            let sub = match &k.track {
                                Some(t) => format!("{}  {}f  {t}", k.start_tc, k.duration),
                                None => format!("{}  {}f", k.start_tc, k.duration),
                            };
                            ui.painter().with_clip_rect(text_clip).text(
                                pos2(rect.left() + 6.0, ty),
                                Align2::LEFT_TOP,
                                sub,
                                egui::TextStyle::Small.resolve(ui.style()),
                                colors.text_dim,
                            );
                            ty += 13.0;
                            let detail = if !k.note.is_empty() {
                                k.note.clone()
                            } else {
                                k.keywords.join(", ")
                            };
                            if !detail.is_empty() {
                                ui.painter().with_clip_rect(text_clip).text(
                                    pos2(rect.left() + 6.0, ty),
                                    Align2::LEFT_TOP,
                                    detail,
                                    egui::TextStyle::Small.resolve(ui.style()),
                                    colors.text_dim,
                                );
                            }
                            if resp.clicked() {
                                *picked_marker = Some(key);
                            }
                            if resp.double_clicked() {
                                seek = Some(k.at);
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
            });
        if let Some(at) = seek {
            self.seek(PlayerId::Timeline, at, false);
        }
    }
}

impl crate::panels::timeline::TimelineView {
    fn edit_index_menu(
        &mut self,
        ui: &mut egui::Ui,
        active_layout: Option<&str>,
        saved_layouts: &BTreeMap<String, IndexColumnLayout>,
    ) -> (bool, Option<LayoutAction>) {
        let v = &mut self.index;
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
        ui.menu_button("Show Flags", |ui| {
            pick(ui, "All", IndexFilter::Flags { color: None }, false);
            for name in lookup::MARKER_COLORS {
                let color = Some(name.to_string());
                pick(
                    ui,
                    &theme::color_title(name),
                    IndexFilter::Flags { color },
                    false,
                );
            }
        });
        ui.menu_button("Show Markers", |ui| {
            pick(ui, "All", IndexFilter::Markers { color: None }, false);
            for name in lookup::MARKER_COLORS {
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
            for (name, _) in lookup::CLIP_COLORS {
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
        let layout_act = column_layouts_submenu(ui, active_layout, saved_layouts);
        ui.separator();
        let export = ui.button("Export Edit Index...").clicked();
        if export {
            ui.close();
        }
        (export, layout_act)
    }

    fn track_index_menu(&mut self, ui: &mut egui::Ui) {
        let kinds = &mut self.index.kinds;
        ui.checkbox(&mut kinds[0], "Video Tracks");
        ui.checkbox(&mut kinds[1], "Audio Tracks");
        ui.checkbox(&mut kinds[2], "Subtitle Tracks");
    }

    fn marker_index_menu(&mut self, ui: &mut egui::Ui) -> bool {
        let v = &mut self.index;
        if ui
            .selectable_label(v.marker_color.is_none(), "Show All")
            .clicked()
        {
            v.marker_color = None;
            ui.close();
        }
        ui.menu_button("Show Only", |ui| {
            for name in lookup::MARKER_COLORS {
                let on = v.marker_color.as_deref() == Some(*name);
                if ui.selectable_label(on, theme::color_title(name)).clicked() {
                    v.marker_color = Some(name.to_string());
                    ui.close();
                }
            }
        });
        ui.separator();
        let pdf = ui.button("Export as PDF...").clicked();
        if pdf {
            ui.close();
        }
        pdf
    }

    fn active_tracks(&self, p: &Project, sheet_id: &SheetId) -> Vec<TrackId> {
        if !self.index.active {
            return Vec::new();
        }
        let tracks_ref = p.tracks(sheet_id);
        let target = self.target(p, sheet_id);
        let rows = self
            .source_controls
            .rows_of(true, 1, false, target.map(TrackSlot::of));
        let mut tracks: Vec<TrackId> = target
            .map(|t| t.id)
            .or_else(|| tracks_ref.id_of_slot(TrackSlot::MAIN))
            .into_iter()
            .collect();
        for (_, to) in rows {
            if let Some(id) = tracks_ref.id_of_slot(to)
                && !tracks.contains(&id)
            {
                tracks.push(id);
            }
        }
        tracks
    }

    fn marker_rows(&mut self, sheet_id: &SheetId, p: &Arc<Project>) -> Arc<Vec<MarkerRow>> {
        let key = (
            Arc::as_ptr(p) as usize,
            p.rev,
            self.index.marker_color.clone(),
            self.index.search.to_lowercase(),
            self.index.sort,
        );
        if let Some(rows) = self.index.markers.get(&key) {
            return rows.clone();
        }
        let search = &key.3;
        let mut rows: Vec<MarkerRow> =
            lookup::index::marker_rows(p, sheet_id, self.index.marker_color.as_deref(), true)
                .into_iter()
                .filter(|k| k.name.to_lowercase().contains(search))
                .collect();
        if let Some((c, down)) = self.index.sort {
            rows.sort_by(|a, b| {
                let order = match c {
                    0 => a.number.cmp(&b.number),
                    1 => a.at.cmp(&b.at),
                    2 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                    3 => a.at.cmp(&b.at),
                    4 => a.end.cmp(&b.end),
                    5 => a.duration.cmp(&b.duration),
                    6 => a.color.cmp(&b.color),
                    7 => a.note.cmp(&b.note),
                    8 => a.keywords.join(", ").cmp(&b.keywords.join(", ")),
                    _ => a.at.cmp(&b.at),
                };
                if down { order.reverse() } else { order }
            });
        }
        let rows = Arc::new(rows);
        self.index.markers.insert(key, rows.clone());
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::track_drop_target;

    #[test]
    fn track_drop_target_matches_visual_gap_for_ascending_and_descending() {
        assert_eq!(track_drop_target(0, 0, true), None);
        assert_eq!(track_drop_target(0, 0, false), None);
        assert_eq!(track_drop_target(0, 1, true), None);
        assert_eq!(track_drop_target(0, 1, false), Some(1));
        assert_eq!(track_drop_target(0, 2, true), Some(1));
        assert_eq!(track_drop_target(0, 2, false), Some(2));
        assert_eq!(track_drop_target(2, 0, true), Some(0));
        assert_eq!(track_drop_target(2, 0, false), Some(1));
        assert_eq!(track_drop_target(2, 1, true), Some(1));
        assert_eq!(track_drop_target(2, 1, false), None);
    }
}
