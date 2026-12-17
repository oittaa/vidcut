use super::geometry::{NEW_TRACK_STRIP, RowTrack, Rows};
use crate::bridge;
use crate::bridge::PlayerId;
use crate::theme;
use crate::workspace::{Workspace, dim};
use eframe::egui;
use eframe::egui::{Align2, Rect, RichText, Sense, pos2, vec2};
use serde_json::{Value, json};
use vidcut_commands::GuiPanel;
use vidcut_commands::{EditTool, Page};
use vidcut_project::automation::Param;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    ADAPTIVE_MOST, Clip, Project, TrackFormat, TrackId, TrackKind, TrackSlot, TrackView,
};
use vidcut_settings::shortcuts::Action;

use super::edit_points::ZOOM;
use super::widgets::{
    Toolbar, colored_header_button, every_track, format_label, header_button, held_header_button,
    icon, icon_toggle, kind_title, label_line, slot, spread, track_color_menu, track_title,
};
use super::{BOX_CONTROL, HEADER, geometry, tools, view};
use vidcut_project::lookup;

impl Workspace {
    pub(super) fn timeline_toolbar(&mut self, ui: &mut egui::Ui, p: &Project, sheet_id: &SheetId) {
        profiling::function_scope!();
        use Toolbar as T;
        let page = self.desk.page;
        let filter = p
            .timeline()
            .map(|t| t.clip_filter.clone())
            .unwrap_or_default();
        let row = crate::row::Row {
            left: match page {
                vidcut_commands::Page::Export => &[T::Title, T::Render, T::Clips],
                vidcut_commands::Page::Color => &[T::Title, T::Clips, T::Filter],
                vidcut_commands::Page::Audio if p.automation_on() => &[
                    T::Title,
                    T::Monitor,
                    T::BusAssign,
                    T::Automation,
                    T::FollowsEdit,
                    T::Pencil,
                    T::Recording,
                ],
                vidcut_commands::Page::Audio => {
                    &[T::Title, T::Monitor, T::BusAssign, T::Automation]
                }
                vidcut_commands::Page::Edit => &[
                    T::ViewOptions,
                    T::Title,
                    T::Insert,
                    T::Overwrite,
                    T::Replace,
                    T::Snap,
                    T::Linked,
                    T::PositionLock,
                    T::Flag,
                ],
                _ => &[T::Title],
            },
            fill: None,
            right: &[T::Marks, T::ZoomOut, T::ZoomIn, T::Summary],
            leaving: &[
                T::Marks,
                T::Summary,
                T::ZoomOut,
                T::ZoomIn,
                T::Flag,
                T::PositionLock,
                T::Linked,
                T::Snap,
                T::Replace,
                T::Overwrite,
                T::Insert,
            ],
            group: |t| match t {
                T::ViewOptions
                | T::Title
                | T::Render
                | T::Clips
                | T::Filter
                | T::Monitor
                | T::BusAssign
                | T::Automation
                | T::FollowsEdit
                | T::Pencil
                | T::Recording => 0,
                T::Marks | T::ZoomOut | T::ZoomIn => 1,
                T::Summary => 2,
                T::Insert | T::Overwrite | T::Replace => 3,
                T::Snap | T::Linked | T::PositionLock => 4,
                T::Flag => 5,
            },
        };
        ui.horizontal(|ui| {
            self.fit_row(ui, row, |ws, ui, t| match t {
                T::Title => ui.label(RichText::new("Timeline").strong()),
                T::ViewOptions => {
                    let glyph = RichText::new(icon::VIEW_OPTIONS).size(15.0);
                    let r = ui.menu_button(glyph, |ui| ws.view_options_menu(sheet_id, ui));
                    r.response.on_hover_text("Timeline View Options")
                }
                T::Insert | T::Overwrite | T::Replace | T::Snap | T::Linked | T::PositionLock => {
                    ws.edit_tools(ui, p, sheet_id, t)
                }
                T::Flag => ws.flag_tool(sheet_id, ui),
                T::Render => ws.render_range_menu(ui),
                T::Clips => {
                    let r = ui.selectable_label(!ws.export.clips_hidden(), "Clips");
                    if r.clicked() {
                        ws.export.hide_clips(!ws.export.clips_hidden());
                    }
                    if !filter.is_all() {
                        crate::pool::clip_filter::underline(ui, &r);
                    }
                    r
                }
                T::Filter => {
                    let mut to = None;
                    let ctx = crate::pool::clip_filter::Context {
                        project: p,
                        selected: ws.selected_strip_clips(p, sheet_id),
                        current: ws.current_strip_clip(p, sheet_id),
                        open_bin: (ws.desk.left == crate::library::title_browser::LeftTab::Pool)
                            .then_some(ws.snap.pool.bin.as_str()),
                    };
                    let r = ui.menu_button(icon::CLIP_FILTER, |ui| {
                        to = crate::pool::clip_filter::menu(ui, &filter, &ctx);
                    });
                    if let Some(f) = to {
                        ws.send("timeline.set", json!({ "clip_filter": f }));
                    }
                    r.response
                }
                T::Monitor => ws.monitor_menu(ui, p, sheet_id),
                T::BusAssign => {
                    let can = p.compound_path.is_empty();
                    let r = ui.add_enabled(
                        can,
                        egui::Button::selectable(ws.sound.bus_assign_open(), "Bus Assign"),
                    );
                    if r.clicked() {
                        if ws.sound.bus_assign_open() {
                            ws.sound.close_bus_assign();
                        } else {
                            let _ = ws.open_bus_assign();
                        }
                    }
                    r
                }
                T::Automation => {
                    let r = ui.selectable_label(p.automation_on(), "Automation");
                    if r.clicked() {
                        ws.toggle_automation();
                    }
                    r
                }
                T::FollowsEdit => {
                    let on = p.settings.automation_follows_edit;
                    let r = ui.selectable_label(on, "Follows Edit");
                    if r.clicked() {
                        ws.send("project.set", json!({ "automation_follows_edit": !on }));
                    }
                    r
                }
                T::Pencil => {
                    let on = ws.timeline.automation.pencil;
                    let r = ui.selectable_label(on, "Pencil");
                    if r.clicked() {
                        ws.timeline.automation.pencil = !on;
                    }
                    r
                }
                T::Recording => ws.recording_menu(ui, p),
                T::Summary => ui.label(dim(format!(
                    "{} clips, {}",
                    p.tracks(sheet_id)
                        .iter()
                        .map(TrackView::clip_count)
                        .sum::<usize>(),
                    ws.tc(p.end(sheet_id))
                ))),
                T::ZoomIn => {
                    let r = ui.small_button("+");
                    if r.clicked() {
                        let o = &mut ws.timeline.options;
                        o.ppf = (o.ppf * 1.5).min(*ZOOM.end());
                        o.save();
                    }
                    r
                }
                T::ZoomOut => {
                    let r = ui.small_button("−");
                    if r.clicked() {
                        let o = &mut ws.timeline.options;
                        o.ppf = (o.ppf / 1.5).max(*ZOOM.start());
                        o.save();
                    }
                    r
                }
                T::Marks => {
                    let marks = match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
                        (None, None) => "no In/Out".to_string(),
                        (a, b) => format!(
                            "In {}  Out {}",
                            a.map_or("-".into(), |f| ws.tc(f)),
                            b.map_or("-".into(), |f| ws.tc(f - 1)),
                        ),
                    };
                    ui.label(dim(marks))
                }
            });
        });
    }

    pub(super) fn timeline_boxes(
        &mut self,
        ui: &mut egui::Ui,
        upper: Rect,
        lower: Rect,
        rows: &Rows,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        profiling::function_scope!();
        if self.one_timeline() {
            let area = lower.shrink2(vec2(3.0, 0.0));
            let split = area.left() + area.width() * 3.0 / (3 + self.tool_count()) as f32;
            let menus = Rect::from_min_max(area.min, pos2(split, area.bottom()));
            self.timeline_menus(ui, menus, p, sheet_id);
            let tools = Rect::from_min_max(pos2(split, area.top()), area.max);
            self.timeline_tools(ui, tools, p, sheet_id);
            return;
        }
        let strip = upper.right() - geometry::HEADER_LABEL;
        label_line(ui, Rect::from_min_max(pos2(strip, upper.top()), upper.max));
        let menus = Rect::from_min_max(upper.min, pos2(strip, upper.bottom()));
        self.timeline_menus(ui, menus, p, sheet_id);
        for row in &rows.rows {
            let r = row.rect.rect;
            let at = Rect::from_min_max(pos2(strip, r.top()), pos2(upper.right(), r.bottom()));
            self.track_label(ui, at, row.track, p, sheet_id, true);
        }
        self.timeline_tools(ui, lower.shrink2(vec2(3.0, 0.0)), p, sheet_id);
    }

    pub(super) fn timeline_menus(
        &mut self,
        ui: &mut egui::Ui,
        menus: Rect,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        let mut slots = spread(menus, 3).into_iter();
        let named = |r: egui::Response, name: &str| {
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            r.on_hover_text(name);
        };
        let glyph = |g: &str| RichText::new(g).size(15.0);
        let mut menu = |ui: &mut egui::Ui| {
            let mut child = slot(ui, slots.next().unwrap_or(menus));
            child.spacing_mut().button_padding = vec2(3.0, 1.0);
            child
        };
        let r = menu(ui).menu_button(glyph(icon::TIMELINE_OPTIONS), |ui| self.options_menu(ui, p));
        named(r.response, "Timeline Options");
        let r = menu(ui).menu_button(glyph(icon::TIMELINE_ACTIONS), |ui| {
            self.timeline_actions_menu(ui, p, sheet_id, true)
        });
        named(r.response, "Timeline Actions");
        let r = menu(ui).menu_button(glyph(icon::EDIT_ACTIONS), |ui| {
            self.edit_actions_menu(sheet_id, ui)
        });
        named(r.response, "Edit Actions");
    }

    pub(super) fn take_edit_only(&mut self, ui: &egui::Ui) {
        let id = egui::Id::unique("edit-only-rev");
        let seen = ui.data(|d| d.get_temp::<u64>(id).unwrap_or(0));
        if self.snap.edit_only_rev != seen {
            ui.data_mut(|d| d.insert_temp(id, self.snap.edit_only_rev));
            self.timeline.video_only = self.snap.video_only;
            self.timeline.audio_only = self.snap.audio_only;
        }
        let id = egui::Id::unique("source-controls-rev");
        let seen = ui.data(|d| d.get_temp::<u64>(id).unwrap_or(0));
        if self.snap.source_controls_rev != seen {
            ui.data_mut(|d| d.insert_temp(id, self.snap.source_controls_rev));
            self.timeline.source_controls = self.snap.source_controls.clone();
        }
    }

    pub(super) fn source_shape(&self, p: &Project) -> Option<(bool, Vec<TrackFormat>)> {
        if self.snap.open_generator().is_some() {
            return Some((true, Vec::new()));
        }
        if let Some(k) = self.snap.open_compound() {
            let sound = k.has_sound().then_some(TrackFormat::Stereo);
            return (!self.snap.decompose_on_edit).then(|| {
                (
                    k.has_picture() || !k.has_sound(),
                    sound.into_iter().collect(),
                )
            });
        }
        if let Some(t) = self.snap.open_source_timeline() {
            let k = p.played(t.id)?;
            let sound = k.has_sound().then_some(TrackFormat::Stereo);
            return (!self.snap.decompose_on_edit).then(|| {
                (
                    k.has_picture() || !k.has_sound(),
                    sound.into_iter().collect(),
                )
            });
        }
        if self.snap.viewer != vidcut_commands::ViewerMode::SourceClip {
            return None;
        }
        let m = p.media(self.snap.source_media?)?;
        let formats = m.info.sound_tracks().iter().map(|t| t.format).collect();
        Some((m.info.video.is_some(), formats))
    }

    pub(super) fn source_rows(
        &self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> (Vec<TrackFormat>, Vec<(TrackSlot, TrackSlot)>) {
        let Some((picture, formats)) = self.source_shape(p) else {
            return (Vec::new(), Vec::new());
        };
        let target = self
            .timeline
            .target
            .and_then(|id| p.tracks(sheet_id).by_id(id))
            .map(TrackSlot::of);
        let rows = self.timeline.source_controls.slot_rows_of(
            picture,
            formats.len(),
            self.timeline.audio_only,
            target,
        );
        (formats, rows)
    }

    pub(super) fn source_control(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        id: TrackSlot,
        rows: &[(TrackSlot, TrackSlot)],
    ) {
        let label = id.to_string();
        let on = !self.timeline.source_controls.off.contains(&label);
        let r = header_button(ui, at, &label, &format!("Source {label}"), on);
        if r.clicked() {
            let mut off = self.timeline.source_controls.off.clone();
            if on {
                off.insert(label.clone());
            } else {
                off.remove(&label);
            }
            self.timeline.source_controls.off = off.clone();
            self.send("gui.source_tracks", json!({ "off": off }));
        }
        if id.kind != TrackKind::Audio {
            return;
        }
        r.context_menu(|ui| {
            for &(other, _) in rows
                .iter()
                .filter(|(o, _)| o.kind == TrackKind::Audio && *o != id)
            {
                let other_name = other.to_string();
                if ui.button(&other_name).clicked() {
                    let next = self.timeline.source_controls.swapped(&label, &other_name);
                    self.send("gui.source_tracks", json!({ "rows": next.rows }));
                    self.timeline.source_controls = next;
                    ui.close();
                }
            }
        });
    }

    pub(super) fn track_name_edit(&mut self, ui: &mut egui::Ui, t: TrackView<'_>) {
        let field = egui::Id::unique(("track-name", &t.id));
        let Some((_, text)) = self.timeline.track_naming.as_mut() else {
            return;
        };
        let r = ui.add(
            egui::TextEdit::singleline(text)
                .id(field)
                .font(egui::TextStyle::Small)
                .desired_width(f32::INFINITY),
        );
        if r.has_focus() {
            return;
        }
        let text = text.trim().to_string();
        self.timeline.track_naming = None;
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) && text != track_title(t) {
            self.send("track.set", json!({ "track": t.place(), "name": text }));
        }
    }

    pub(super) fn source_only_rows(
        &mut self,
        ui: &mut egui::Ui,
        lower_rect: Rect,
        rows: &Rows,
        p: &Project,
        sheet_id: &SheetId,
        source: &(Vec<TrackFormat>, Vec<(TrackSlot, TrackSlot)>),
    ) {
        let (formats, all) = source;
        let mut lone: Vec<(usize, TrackSlot, TrackSlot)> = all
            .iter()
            .filter(|(id, row)| {
                id.kind == TrackKind::Audio && p.tracks(sheet_id).by_slot(*row).is_none()
            })
            .map(|&(id, row)| (row.number, id, row))
            .collect();
        lone.sort();
        let Some(bottom) = rows
            .rows
            .iter()
            .filter(|r| {
                r.track
                    .track()
                    .is_some_and(|id| p.tracks(sheet_id).by_id(id).is_some())
            })
            .map(|r| r.rect.rect.bottom())
            .reduce(f32::max)
        else {
            return;
        };
        for (k, (_, id, row)) in lone.into_iter().enumerate() {
            let top = bottom + k as f32 * geometry::SOURCE_ROW;
            let line = Rect::from_min_max(
                pos2(lower_rect.left() + 2.0, top),
                pos2(lower_rect.left() + HEADER - 4.0, top + geometry::SOURCE_ROW),
            );
            if !line.intersects(rows.area) {
                continue;
            }
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(line));
            child.set_clip_rect(line.intersect(child.clip_rect()));
            let (at, rest) = geometry::source_strip(line);
            self.source_control(&mut child, at, id, all);
            let format = formats.get(id.index()).map_or(String::new(), |f| f.label());
            let c = theme::colors();
            let font = egui::TextStyle::Small.resolve(child.style());
            let painter = child.painter();
            painter.text(
                rest.right_center() - vec2(4.0, 0.0),
                Align2::RIGHT_CENTER,
                row.to_string(),
                font.clone(),
                c.text_dim,
            );
            painter.text(
                rest.right_center() - vec2(geometry::HEADER_LABEL + 6.0, 0.0),
                Align2::RIGHT_CENTER,
                format,
                font,
                c.text_dim,
            );
        }
    }

    pub(crate) fn edit_only_toggles(&mut self, ui: &mut egui::Ui, size: f32) {
        let video = self.timeline.video_only;
        let r = ui.add(egui::Button::selectable(
            video,
            RichText::new(icon::VIDEO_ONLY).size(size),
        ));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, video, "Video Only"));
        if r.on_hover_text("Insert Video Only").clicked() {
            let on = !video;
            self.timeline.video_only = on;
            if on {
                self.timeline.audio_only = false;
            }
            self.send("gui.only", json!({ "video_only": on }));
        }
        let audio = self.timeline.audio_only;
        let r = ui.add(egui::Button::selectable(
            audio,
            RichText::new(icon::AUDIO_ONLY).size(size),
        ));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, audio, "Audio Only"));
        if r.on_hover_text("Insert Audio Only").clicked() {
            let on = !audio;
            self.timeline.audio_only = on;
            if on {
                self.timeline.video_only = false;
            }
            self.send("gui.only", json!({ "audio_only": on }));
        }
    }

    pub(super) fn timeline_tools(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        let mut slots = spread(area, self.tool_count()).into_iter();
        let mut tool = |ui: &mut egui::Ui| {
            let mut child = slot(ui, slots.next().unwrap_or(area));
            child.spacing_mut().button_padding = vec2(2.0, 0.0);
            child.spacing_mut().interact_size.y = BOX_CONTROL;
            child
        };
        match self.edit_tool() {
            Some(_) => {
                self.tool_button(
                    &mut tool(ui),
                    (icon::SELECTION_TOOL, "Selection Mode"),
                    Action::SelectionTool,
                    EditTool::Selection,
                );
                self.tool_button(
                    &mut tool(ui),
                    (icon::TRIM_TOOL, "Trim Edit Mode"),
                    Action::TrimTool,
                    EditTool::Trim,
                );
            }
            None => {
                let ripple = p.settings.ripple_on;
                if icon_toggle(&mut tool(ui), icon::RIPPLE, "Ripple On", ripple)
                    .on_hover_text("Ripple On")
                    .clicked()
                {
                    self.send("project.set", json!({ "ripple_on": !ripple }));
                }
            }
        }
        let mode = match self.timeline.options.dynamic_mode {
            tools::DynamicMode::Slip => "Dynamic Trim Mode (Slip)",
            tools::DynamicMode::Slide => "Dynamic Trim Mode (Slide)",
        };
        let r = icon_toggle(
            &mut tool(ui),
            icon::DYNAMIC_TRIM,
            "Dynamic Trim",
            self.timeline.dynamic.is_some(),
        )
        .on_hover_text(mode);
        if r.clicked() {
            self.toggle_dynamic(sheet_id);
        }
        r.context_menu(|ui| {
            let o = &mut self.timeline.options;
            let before = o.dynamic_mode;
            ui.radio_value(&mut o.dynamic_mode, tools::DynamicMode::Slip, "Slip");
            ui.radio_value(&mut o.dynamic_mode, tools::DynamicMode::Slide, "Slide");
            if o.dynamic_mode != before {
                o.save();
                ui.close();
            }
        });
        match self.edit_tool() {
            Some(_) => self.tool_button(
                &mut tool(ui),
                (icon::BLADE_TOOL, "Blade Edit Mode"),
                Action::BladeTool,
                EditTool::Blade,
            ),
            None => {
                if icon_toggle(&mut tool(ui), icon::SPLIT, "Split", false)
                    .on_hover_text("Split")
                    .clicked()
                {
                    self.split_at_playhead(sheet_id);
                }
            }
        }
        if icon_toggle(&mut tool(ui), icon::MARKER, "Marker", false)
            .on_hover_text("Add Marker")
            .clicked()
        {
            self.send("markers.add", json!({ "at": self.snap.timeline.position }));
        }
        if self.edit_tool().is_none()
            && icon_toggle(&mut tool(ui), icon::SNAP, "Snap", self.timeline.snapping())
                .on_hover_text("Snap")
                .clicked()
        {
            self.timeline.toggle_snap();
        }
        if icon_toggle(
            &mut tool(ui),
            icon::KEYFRAMES,
            "Keyframes",
            self.pages.key_tray(),
        )
        .on_hover_text("Keyframes")
        .clicked()
        {
            let on = !self.pages.key_tray();
            self.pages
                .set_open(self.desk.page, GuiPanel::KeyframeTray, on);
        }
    }

    pub(super) fn edit_tools(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        which: Toolbar,
    ) -> egui::Response {
        let named = |ws: &Self, name: &str, action: Action| ws.snap.bindings.named(name, action);
        match which {
            Toolbar::Insert => {
                let tip = named(self, "Insert Clip", Action::SmartInsert);
                let r = icon_toggle(ui, icon::INSERT_CLIP, "Insert Clip", false).on_hover_text(tip);
                if r.clicked() {
                    self.edit_function(sheet_id, "edit.insert");
                }
                r
            }
            Toolbar::Overwrite => {
                let tip = named(self, "Overwrite Clip", Action::Overwrite);
                let r = icon_toggle(ui, icon::OVERWRITE_CLIP, "Overwrite Clip", false)
                    .on_hover_text(tip);
                if r.clicked() {
                    self.edit_function(sheet_id, "edit.overwrite");
                }
                r
            }
            Toolbar::Replace => {
                let tip = named(self, "Replace Clip", Action::ReplaceClip);
                let r =
                    icon_toggle(ui, icon::REPLACE_CLIP, "Replace Clip", false).on_hover_text(tip);
                if r.clicked() {
                    self.replace_clip(sheet_id);
                }
                r
            }
            Toolbar::Snap => {
                let tip = named(self, "Snap", Action::Snapping);
                let r = icon_toggle(ui, icon::SNAP, "Snap", self.timeline.snapping())
                    .on_hover_text(tip);
                if r.clicked() {
                    self.timeline.toggle_snap();
                }
                r
            }
            Toolbar::Linked => {
                let linked = self.timeline.options.linked_selection;
                let glyph = if linked { icon::LINKED } else { icon::UNLINKED };
                let tip = named(self, "Linked Selection", Action::LinkedSelection);
                let r = icon_toggle(ui, glyph, "Linked Selection", linked).on_hover_text(tip);
                if r.clicked() {
                    self.timeline.options.linked_selection = !linked;
                    self.timeline.options.save();
                }
                r
            }
            _ => {
                let on = p.settings.position_lock;
                let r = icon_toggle(ui, icon::POSITION_LOCK, "Position Lock", on)
                    .on_hover_text("Position Lock");
                if r.clicked() {
                    self.send("project.set", json!({ "position_lock": !on }));
                }
                r
            }
        }
    }

    pub(super) fn tool_button(
        &mut self,
        ui: &mut egui::Ui,
        (glyph, name): (&str, &str),
        action: Action,
        which: EditTool,
    ) {
        let label = self.snap.bindings.named(name, action);
        if icon_toggle(ui, glyph, name, self.timeline.tool == which)
            .on_hover_text(label)
            .clicked()
        {
            self.timeline.tool = which;
        }
    }

    pub(super) fn options_menu(&mut self, ui: &mut egui::Ui, p: &Project) {
        let mut ripple = p.settings.ripple_on;
        if self.edit_tool().is_none() && ui.checkbox(&mut ripple, "Ripple On").changed() {
            self.send("project.set", json!({ "ripple_on": ripple }));
        }
        let snap = self.snap.bindings.named("Snap", Action::Snapping);
        let linked = self
            .snap
            .bindings
            .named("Linked Selection", Action::LinkedSelection);
        let cut = self.desk.page == Page::Cut;
        let edit = self.desk.page == Page::Edit;
        let o = &mut self.timeline.options;
        let before = o.clone();
        ui.checkbox(&mut o.snapping, snap);
        if !edit {
            ui.checkbox(&mut o.fixed_playhead, "Fixed Playhead");
        }
        ui.checkbox(&mut o.trim_to_audio, "Trim to Audio");
        if !cut {
            ui.checkbox(&mut o.linked_selection, linked);
        }
        ui.checkbox(&mut o.safe_edit, "Trim with Safe Edit");
        ui.separator();
        if !edit {
            ui.checkbox(&mut o.names, "Display Clip Names");
            ui.checkbox(&mut o.durations, "Display Clip Durations");
        }
        ui.checkbox(&mut o.status, "Display Clip Status");
        ui.checkbox(&mut o.speed_keyframes, "Display Speed Keyframes");
        if !edit {
            view::clip_view_items(ui, &mut o.clip_view);
            ui.checkbox(&mut o.waveforms, "Waveforms");
        }
        ui.checkbox(&mut o.minimize_subtitles, "Minimize Subtitle Track");
        ui.separator();
        ui.checkbox(&mut o.boring, "Boring Detector");
        let open_boring = ui.button("Analyze Timeline Edits…").clicked();
        if *o != before {
            o.save();
        }
        if open_boring {
            self.timeline.boring_dialog = Some((
                self.timeline.options.boring_secs,
                self.timeline.options.jump_frames,
            ));
            ui.close();
        }
    }

    pub(crate) fn speech_item(&mut self, ui: &mut egui::Ui) {
        if ui.button("Create Subtitles from Audio…").clicked() {
            self.open_speech();
            ui.close();
        }
    }

    pub(crate) fn timeline_actions_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        speech: bool,
    ) {
        let selected = self.snap.selection.clips.clone();
        let with = |want: fn(&vidcut_project::model::Clip) -> bool| {
            selected
                .iter()
                .any(|&id| p.clip(sheet_id, id).is_some_and(|c| want(&c)))
        };
        if speech {
            self.speech_item(ui);
        }
        let video = with(|c| c.video);
        if ui
            .add_enabled(video, egui::Button::new("Detect Scene Cuts"))
            .clicked()
        {
            self.send("edit.detect_scene_cuts", json!({ "clips": selected }));
            ui.close();
        }
        if !video {
            crate::dialog::why(ui, "select clips with video");
        }
        ui.separator();
        if ui.button("Add Video Track").clicked() {
            self.send("track.add", json!({ "kind": "video" }));
            ui.close();
        }
        if ui.button("Add Audio Track").clicked() {
            self.send("track.add", json!({ "kind": "audio" }));
            ui.close();
        }
        if ui.button("Add Subtitle Track").clicked() {
            self.send("track.add", json!({ "kind": "subtitle" }));
            ui.close();
        }
        ui.separator();
        let at = self.snap.timeline.position;
        let bindings = self.snap.bindings.clone();
        if ui
            .button(bindings.named("Split Clips", Action::Split))
            .clicked()
        {
            self.split_at_playhead(sheet_id);
            ui.close();
        }
        if ui.button("Join Match Edit Clips").clicked() {
            self.send(
                "edit.join",
                json!({ "at": at, "clips": self.snap.selection.clips }),
            );
            ui.close();
        }
        if ui
            .button(bindings.named("Add Marker", Action::AddMarker))
            .clicked()
        {
            self.send("markers.add", json!({ "at": at }));
            ui.close();
        }
        ui.separator();
        if ui.button("Clear Transition from All Edits").clicked() {
            self.send("edit.remove_transition", json!({ "all": true }));
            ui.close();
        }
        if ui.button("Add Dissolve to All Edits").clicked() {
            self.send("edit.dissolve", json!({ "all": true }));
            ui.close();
        }
        ui.separator();
        if ui.button("Add Title").clicked() {
            self.add_title(ui.ctx());
            ui.close();
        }
        if ui.button("Add Subtitle").clicked() {
            self.add_subtitle(sheet_id, ui.ctx(), None);
            ui.close();
        }
        let shown = lookup::subtitles::shown(p, sheet_id)
            .ok()
            .filter(|&i| !p.subtitles(sheet_id)[i].cues.is_empty());
        if ui
            .add_enabled(
                shown.is_some(),
                egui::Button::new("Re-time Subtitles to Speech…"),
            )
            .clicked()
            && let Some(t) = shown
        {
            self.timeline.open_retime(p.subtitles(sheet_id)[t].id);
            ui.close();
        }
        if shown.is_none() {
            crate::dialog::why(ui, "the shown subtitle track has no subtitles");
        }
        let sound = lookup::linked::sounds(p, sheet_id, &selected)
            .into_iter()
            .any(|id| p.clip(sheet_id, id).is_some_and(|c| c.audio.is_some()));
        if ui
            .add_enabled(sound, egui::Button::new("Ripple Delete Silence…"))
            .clicked()
        {
            self.timeline.open_silence(selected.to_vec());
            ui.close();
        }
        if !sound {
            crate::dialog::why(ui, "select clips with sound");
        }
    }

    pub(super) fn edit_actions_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let at = self.snap.timeline.position;
        for (label, edge) in [
            ("Trim Start to Playhead", "head"),
            ("Trim End to Playhead", "tail"),
        ] {
            if ui.button(label).clicked() {
                if self.desk.page == Page::Edit {
                    self.trim_start_end(edge, None);
                } else {
                    let params =
                        json!({ "edge": edge, "at": at, "clips": self.snap.selection.clips });
                    self.send("edit.trim_to_playhead", params);
                }
                ui.close();
            }
        }
        let target = (self.project()).and_then(|p| {
            bridge::ask().timecode_target(p, sheet_id, &self.snap.selection.clips, at)
        });
        if ui
            .add_enabled(target.is_some(), egui::Button::new("Resync Clip"))
            .on_disabled_hover_text("Select or put the playhead on a clip off its timecode")
            .clicked()
        {
            if let Some(id) = target {
                let gap = self.desk.page == Page::Edit;
                self.send(
                    "edit.resync",
                    json!({ "clip": id, "how": "timecode", "gap": gap }),
                );
            }
            ui.close();
        }
        if ui
            .add_enabled(
                !self.snap.selection.clips.is_empty(),
                egui::Button::new(
                    self.snap
                        .bindings
                        .named("Change Clip Duration…", Action::ChangeDuration),
                ),
            )
            .clicked()
        {
            self.timeline.duration_dialog = Some(String::new());
            ui.close();
        }
        if ui
            .add_enabled(
                !self.snap.selection.clips.is_empty(),
                egui::Button::new(
                    self.snap
                        .bindings
                        .named("Change Clip Speed…", Action::ChangeSpeed),
                ),
            )
            .clicked()
        {
            self.open_speed_dialog(sheet_id);
            ui.close();
        }
        if self.snap.selection.clips.is_empty() {
            crate::dialog::why(ui, "select clips first");
        }
    }

    pub(super) fn track_label(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        track: RowTrack,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
    ) -> egui::Response {
        let r = ui.interact(
            at,
            egui::Id::unique(("track-label", track, upper)),
            Sense::click(),
        );
        let subtitle = track
            .subtitle()
            .and_then(|id| p.subtitle_index_of(sheet_id, id))
            .map(|ti| (ti, &p.subtitles(sheet_id)[ti]));
        let av = track.track().and_then(|id| p.tracks(sheet_id).by_id(id));
        let auto = av.filter(|_| self.desk.page == Page::Edit && !upper);
        let place = track.place(p, sheet_id).unwrap_or_default();
        let (on, text) = match (subtitle, auto, av) {
            (Some((ti, _)), _, _) => (false, format!("ST{}", ti + 1)),
            (None, Some(t), _) => (t.auto_select, place.clone()),
            (None, None, Some(t)) => (self.timeline.is_target(t), place.clone()),
            (None, None, None) => (false, place.clone()),
        };
        r.widget_info(|| match (subtitle, auto) {
            (Some(_), _) => {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Inspector {place}"))
            }
            (None, Some(_)) => egui::WidgetInfo::selected(
                egui::Role::Button,
                true,
                on,
                format!("Auto Select {place}"),
            ),
            (None, None) => {
                egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("Target {place}"))
            }
        });
        let c = theme::colors();
        let color = if on {
            c.accent
        } else if r.hovered() {
            c.text
        } else {
            c.text_dim
        };
        let font = egui::TextStyle::Small.resolve(ui.style());
        let under = av
            .filter(|_| self.paired_rows())
            .and_then(|t| geometry::over(p, sheet_id, t))
            .and_then(|id| p.tracks(sheet_id).place_of(id));
        let lines = |s: String| ui.painter().layout_no_wrap(s, font.clone(), color);
        let mut galley = lines(match &under {
            Some(a) => format!("{text}\n{a}"),
            None => text.clone(),
        });
        if under.is_some() && galley.size().y > at.height() + 2.0 {
            galley = lines(text);
        }
        if galley.size().y <= at.height() + 2.0 {
            let pos = egui::Align2::CENTER_CENTER
                .anchor_size(at.center(), galley.size())
                .min;
            ui.painter()
                .with_clip_rect(at.intersect(ui.clip_rect()))
                .galley(pos, galley, color);
        }
        if r.clicked() {
            match (subtitle, auto, av) {
                (Some((ti, s)), _, _) => self.open_track_dialog(sheet_id, ti, s),
                (None, Some(t), _) => {
                    let keys = ui.input(|i| i.modifiers);
                    self.auto_select_click(p, sheet_id, t, keys);
                }
                (None, None, Some(t)) => self.timeline.target = (!t.is_main()).then_some(t.id),
                (None, None, None) => {}
            }
        }
        r
    }

    pub(super) fn auto_select_click(
        &mut self,
        p: &Project,
        sheet_id: &SheetId,
        t: TrackView<'_>,
        keys: egui::Modifiers,
    ) {
        let kind = |x: &TrackView<'_>| x.kind == t.kind;
        let (change, label): (Vec<(TrackId, bool)>, String) = if keys.alt {
            let all = p.tracks(sheet_id).iter().filter(kind);
            let change = all.map(|x| (x.id, x.id == t.id)).collect();
            (change, format!("Auto Select Only {}", t.place()))
        } else if keys.shift {
            let on = !t.auto_select;
            let change = p
                .tracks(sheet_id)
                .iter()
                .filter(kind)
                .map(|x| (x.id, on))
                .collect();
            let what = if on { "On" } else { "Off" };
            (
                change,
                format!("Auto Select {what} for {}", kind_title(t.kind)),
            )
        } else {
            let change = vec![(t.id, !t.auto_select)];
            (change, format!("Auto Select {}", t.place()))
        };
        let change: Vec<(String, bool)> = change
            .into_iter()
            .filter_map(|(id, on)| {
                let x = p.tracks(sheet_id).by_id(id)?;
                (x.auto_select != on).then(|| (x.place(), on))
            })
            .collect();
        let refs: Vec<(&str, bool)> = change.iter().map(|(id, on)| (id.as_str(), *on)).collect();
        self.set_tracks(&refs, "auto_select", label);
    }

    pub(super) fn set_tracks(&mut self, change: &[(&str, bool)], field: &str, label: String) {
        let params = |id: &str, on: bool| {
            let mut params = json!({ "track": id });
            params[field] = json!(on);
            params
        };
        match change {
            [] => {}
            [(id, on)] => self.send("track.set", params(id, *on)),
            _ => {
                let commands: Vec<Value> = change
                    .iter()
                    .map(|(id, on)| json!({ "method": "track.set", "params": params(id, *on) }))
                    .collect();
                self.send("apply", json!({ "commands": commands, "label": label }));
            }
        }
    }

    pub(super) fn track_headers(
        &mut self,
        ui: &mut egui::Ui,
        lower_rect: Rect,
        rows: &Rows,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        profiling::function_scope!();
        let source = self.source_rows(p, sheet_id);
        for row in &rows.rows {
            let r = row.rect.rect;
            if !r.intersects(rows.area) {
                continue;
            }
            let rect = Rect::from_min_max(
                pos2(lower_rect.left() + 2.0, r.top()),
                pos2(lower_rect.left() + HEADER - 4.0, r.bottom()),
            );
            if let Some(sub_id) = row.track.subtitle() {
                if let Some(ti) = p.subtitle_index_of(sheet_id, sub_id) {
                    self.subtitle_header(ui, rect, ti, p, sheet_id);
                }
                continue;
            }
            let Some(t) = row
                .track
                .track()
                .and_then(|id| p.tracks(sheet_id).by_id(id))
            else {
                continue;
            };
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            child.set_clip_rect(rect.intersect(child.clip_rect()));
            child.spacing_mut().button_padding.x = 3.0;
            let edit = self.desk.page == Page::Edit;
            if let Some(color) = theme::clip_color(lookup::track_color(t)).filter(|_| edit) {
                let bar = Rect::from_min_max(
                    pos2(lower_rect.left(), r.top()),
                    pos2(lower_rect.left() + 2.0, r.bottom()),
                );
                ui.painter().rect_filled(bar, 0.0, color);
            }
            let (source_at, rect) = geometry::source_strip(rect);
            if let Some(&(id, _)) = source.1.iter().find(|(_, r)| *r == TrackSlot::of(t)) {
                self.source_control(&mut child, source_at, id, &source.1);
            } else if edit {
                self.timeline
                    .empty_source_slot(&mut child, source_at, t, &source.1);
            }
            let parts = geometry::header_parts(rect);
            label_line(&child, parts.label);
            let area = child.interact(
                parts.name,
                egui::Id::unique(("track-header", &t.id)),
                Sense::click(),
            );
            let naming = edit
                && (self.timeline.track_naming.as_ref())
                    .is_some_and(|(id, _)| *id == RowTrack::Track(t.id));
            let shown = match edit {
                true => Some(track_title(t)),
                false => t.name.clone(),
            };
            let mut name = child.new_child(
                egui::UiBuilder::new()
                    .max_rect(parts.name)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            if naming {
                self.track_name_edit(&mut name, t);
            } else if let Some(n) = shown {
                name.add(
                    egui::Label::new(RichText::new(n).small())
                        .truncate()
                        .selectable(false),
                );
            }
            if edit && r.height() >= geometry::TWO_LINES {
                let n = t.clip_count();
                let text = match n {
                    1 => "1 Clip".to_string(),
                    _ => format!("{n} Clips"),
                };
                child.painter().text(
                    pos2(parts.name.left(), parts.name.bottom() + 2.0),
                    Align2::LEFT_TOP,
                    text,
                    egui::TextStyle::Small.resolve(child.style()),
                    theme::colors().text_dim,
                );
            }
            if area.clicked() && !naming {
                match edit {
                    true => {
                        let field = egui::Id::unique(("track-name", &t.id));
                        self.timeline.track_naming = Some((RowTrack::Track(t.id), track_title(t)));
                        child.memory_mut(|m| m.request_focus(field));
                    }
                    false => self.timeline.target = (!t.is_main()).then_some(t.id),
                }
            }
            if t.has_sound() {
                format_label(&child, parts.name, t);
            }
            let pick = self.track_label(
                &mut child,
                parts.label,
                RowTrack::Track(t.id),
                p,
                sheet_id,
                false,
            );
            let cut = self.desk.page == Page::Cut;
            let sound_row = cut && t.kind == TrackKind::Audio;
            area.union(pick).context_menu(|ui| {
                if !sound_row && ui.button("Add Video Track").clicked() {
                    self.send("track.add", json!({ "kind": "video" }));
                    ui.close();
                }
                if (!cut || sound_row) && ui.button("Add Audio Track").clicked() {
                    self.send("track.add", json!({ "kind": "audio" }));
                    ui.close();
                }
                if !cut && ui.button("Add Subtitle Track").clicked() {
                    self.send("track.add", json!({ "kind": "subtitle" }));
                    ui.close();
                }
                let pair: Vec<TrackView<'_>> = std::iter::once(t)
                    .chain(
                        geometry::over(p, sheet_id, t)
                            .filter(|&a| rows.rows.iter().all(|r| r.track != RowTrack::Track(a)))
                            .and_then(|a| p.tracks(sheet_id).by_id(a))
                            .filter(|a| a.number() == t.number()),
                    )
                    .collect();
                let n: usize = pair.iter().map(|x| x.clip_count()).sum();
                let text = if n == 0 {
                    "Delete Track".to_string()
                } else {
                    format!("Delete Track and Its {n} Clip(s)")
                };
                let kept = pair
                    .iter()
                    .any(|x| lookup::tracks::last_of_kind(p, sheet_id, *x));
                if ui.add_enabled(!kept, egui::Button::new(text)).clicked() {
                    let commands: Vec<Value> = pair
                        .iter()
                        .map(|x| {
                            let params = json!({ "track": x.place(), "force": true });
                            json!({ "method": "track.remove", "params": params })
                        })
                        .collect();
                    let label = format!("Delete Track {}", t.place());
                    self.send("apply", json!({ "commands": commands, "label": label }));
                    if pair.iter().all(|x| !x.locked) {
                        for x in &pair {
                            self.timeline.forget_track(x.id);
                        }
                    }
                    ui.close();
                }
                if !cut && t.has_sound() {
                    self.track_type_menu(ui, t);
                }
                if edit {
                    ui.menu_button("Change Track Color", |ui| {
                        if let Some(color) = track_color_menu(ui, t.color.as_deref()) {
                            self.send("track.set", json!({ "track": t.place(), "color": color }));
                            ui.close();
                        }
                    });
                }
                if t.kind == TrackKind::Video {
                    ui.separator();
                    let mut excluded = !t.render_cache;
                    if ui
                        .checkbox(&mut excluded, "Exclude Track from Caching")
                        .changed()
                    {
                        self.send(
                            "track.set",
                            json!({ "track": t.place(), "render_cache": !excluded }),
                        );
                        ui.close();
                    }
                }
            });
            let (lock_at, second) = match edit {
                true => (parts.icons[0], parts.icons[1]),
                false => (parts.icons[1], parts.icons[0]),
            };
            if !edit {
                let enlarged = self.timeline.enlarged == Some(t.id);
                let glyph = if enlarged {
                    icon::SHRINK
                } else {
                    icon::ENLARGE
                };
                let name = format!("Enlarge {}", t.place());
                if header_button(&mut child, second, glyph, &name, enlarged)
                    .on_hover_text("Enlarge Track")
                    .clicked()
                {
                    self.timeline.enlarged = (!enlarged).then_some(t.id);
                }
            }
            let shift = edit && child.input(|i| i.modifiers.shift);
            let lock = if t.locked {
                icon::LOCKED
            } else {
                icon::UNLOCKED
            };
            let command = edit && child.input(|i| i.modifiers.command);
            let held = edit && (p.settings.position_lock || t.position_lock);
            let locks = match (shift, t.locked) {
                _ if command => json!({ "track": t.place(), "position_lock": true }),
                _ if edit && t.position_lock => {
                    json!({ "track": t.place(), "position_lock": false })
                }
                (true, false) => every_track(p, sheet_id, None, "locked", true, "Lock All Tracks"),
                (true, true) => {
                    every_track(p, sheet_id, None, "locked", false, "Unlock All Tracks")
                }
                (false, _) => json!({ "track": t.place(), "locked": !t.locked }),
            };
            let tip = if held { "Position Lock" } else { "Lock Track" };
            let mut buttons = vec![("Lock", tip, t.locked, lock, locks, lock_at)];
            if edit {
                let syncs = match shift {
                    true => {
                        let label = format!("Sync Lock {}", kind_title(t.kind));
                        every_track(p, sheet_id, Some(t.kind), "sync_lock", !t.sync_lock, &label)
                    }
                    false => json!({ "track": t.place(), "sync_lock": !t.sync_lock }),
                };
                let tip = "Sync Lock";
                buttons.push((
                    "Sync Lock",
                    tip,
                    t.sync_lock,
                    icon::SYNC_LOCK,
                    syncs,
                    second,
                ));
            }
            if t.has_sound() || self.paired_rows() {
                let (shown, heard) = if t.has_sound() {
                    (Some(t.id), vec![t.place()])
                } else {
                    (
                        geometry::over(p, sheet_id, t),
                        (geometry::heard_on(p, sheet_id, t).iter().map(|a| a.place())).collect(),
                    )
                };
                let muted = shown
                    .and_then(|id| p.tracks(sheet_id).by_id(id))
                    .is_some_and(|a| a.muted);
                let sound = if muted {
                    icon::AUDIO_OFF
                } else {
                    icon::AUDIO_ON
                };
                let commands: Vec<Value> = heard
                    .iter()
                    .map(|id| json!({ "track": id, "muted": !muted }))
                    .collect();
                let change = match commands.as_slice() {
                    [] => Value::Null,
                    [one] => one.clone(),
                    _ => json!({
                        "commands": commands
                            .iter()
                            .map(|c| json!({ "method": "track.set", "params": c }))
                            .collect::<Vec<_>>(),
                        "label": format!(
                            "{} {}",
                            if muted { "Unmute" } else { "Mute" },
                            heard.join(", ")
                        ),
                    }),
                };
                let tip = if muted { "Unmute Track" } else { "Mute Track" };
                buttons.push(("Audio", tip, muted, sound, change, parts.icons[3]));
            }
            if t.kind == TrackKind::Video {
                let picture = if t.video_enabled {
                    icon::VIDEO_ON
                } else {
                    icon::VIDEO_OFF
                };
                let change = json!({ "track": t.place(), "video_enabled": !t.video_enabled });
                buttons.push((
                    "Video",
                    "Disable Track",
                    !t.video_enabled,
                    picture,
                    change,
                    parts.icons[4],
                ));
            }
            for (what, tip, lit, glyph, change, at) in buttons {
                let name = format!("{what} {}", t.place());
                let red = held && what == "Lock";
                if colored_header_button(&mut child, at, glyph, &name, (lit, red))
                    .on_hover_text(tip)
                    .clicked()
                    && !change.is_null()
                {
                    let method = if change.get("commands").is_some() {
                        "apply"
                    } else {
                        "track.set"
                    };
                    self.send(method, change);
                }
            }
            let paired = geometry::over(p, sheet_id, t)
                .filter(|_| self.paired_rows())
                .and_then(|id| p.tracks(sheet_id).by_id(id));
            let solo = if t.kind == TrackKind::Audio {
                Some(t)
            } else {
                paired
            };
            if let Some(a) = solo {
                let tip = if a.solo {
                    "Solo Track Off"
                } else {
                    "Solo Track On"
                };
                self.solo_button(&mut child, parts.icons[2], a, p, tip);
            }
        }
        self.source_only_rows(ui, lower_rect, rows, p, sheet_id, &source);
    }

    pub(super) fn solo_button(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        t: TrackView<'_>,
        p: &Project,
        tip: &str,
    ) {
        let vca = p.vca_level(t.vca);
        let solo = ui.put(
            at,
            crate::sound::mixer::solo_look(t, vca, RichText::new("S").size(13.0)),
        );
        let name = format!("Solo {}", t.place());
        solo.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, t.solo, &name));
        let solo = solo.on_hover_text(tip);
        self.solo_clicked(&solo, t);
    }

    pub(super) fn audio_headers(
        &mut self,
        ui: &mut egui::Ui,
        lower_rect: Rect,
        rows: &Rows,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        let meters = self.timeline_levels(sheet_id);
        let width = self.viewer_meter_width();
        for row in &rows.rows {
            let r = row.rect.rect;
            if !r.intersects(rows.area) {
                continue;
            }
            let Some(t) = row
                .track
                .track()
                .and_then(|id| p.tracks(sheet_id).by_id(id))
            else {
                continue;
            };
            let rect = Rect::from_min_max(
                pos2(lower_rect.left() + 6.0, r.top()),
                pos2(lower_rect.left() + HEADER - 6.0, r.bottom()),
            );
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            child.set_clip_rect(rect.intersect(child.clip_rect()));
            child.spacing_mut().button_padding.x = 3.0;
            let parts = geometry::audio_header_parts(
                rect,
                width,
                p.compound_path.is_empty(),
                p.automation_on(),
            );
            let area = child.interact(
                rect,
                egui::Id::unique(("audio-header", &t.id)),
                Sense::click(),
            );
            if area.clicked() {
                self.timeline.target = (!t.is_main()).then_some(t.id);
                self.timeline.automation.focus = None;
            }
            let pick = self.track_label(
                &mut child,
                parts.label,
                RowTrack::Track(t.id),
                p,
                sheet_id,
                false,
            );
            area.union(pick)
                .context_menu(|ui| self.audio_header_menu(ui, p, sheet_id, t));
            if let Some(at) = parts.name {
                format_label(&child, at, t);
            }
            if let (Some(at), Some(n)) = (parts.name, &t.name) {
                let mut name = child.new_child(
                    egui::UiBuilder::new()
                        .max_rect(at)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                name.add(
                    egui::Label::new(RichText::new(n).small())
                        .truncate()
                        .selectable(false),
                );
            }
            let lock = if t.locked {
                icon::LOCKED
            } else {
                icon::UNLOCKED
            };
            let [lock_at, solo_at, mute_at] = parts.buttons;
            let now = self.snap.player(PlayerId::Timeline).position as f64;
            let vca = p.vca_level_at(t.vca, now);
            let auto = |param: Param| {
                (!p.followed(t).points(param).is_empty())
                    .then(|| lookup::automation::Strip::from(t).value_at(param, now))
            };
            let muted = auto(Param::Mute).map_or(t.muted, |v| v == 1.0);
            let buttons = [
                (
                    "Lock",
                    "Lock Track",
                    lock,
                    t.locked,
                    t.locked,
                    "locked",
                    lock_at,
                ),
                (
                    "Mute",
                    "Mute",
                    "M",
                    muted || vca.muted,
                    t.muted,
                    "muted",
                    mute_at,
                ),
            ];
            for (what, tip, glyph, lit, own, key, at) in buttons {
                let name = format!("{what} {}", t.place());
                if key == "muted" && auto(Param::Mute).is_some() {
                    held_header_button(&mut child, at, glyph, &name, lit);
                    continue;
                }
                if header_button(&mut child, at, glyph, &name, lit)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.send("track.set", json!({ "track": t.place(), key: !own }));
                }
            }
            self.solo_button(&mut child, solo_at, t, p, "Solo");
            match auto(Param::Fader) {
                Some(db) => self.automated_fader(&mut child, parts.fader, db, vca.volume_db),
                None => {
                    self.fader_field(&mut child, parts.fader, t, vca.volume_db);
                }
            }
            if let Some(at) = parts.outputs {
                self.audio_header_outputs(&mut child, at, p, t);
            }
            if let Some(line) = parts.automation {
                let mut at = child.new_child(egui::UiBuilder::new().max_rect(line));
                (self.timeline.automation).row_menu(&mut at, t.into(), line.width());
            }
            self.track_meter(child.painter(), parts.meter, &t.place(), &meters.of(t.id));
        }
        self.keep_meters_live(ui.ctx(), &meters.mix);
    }

    pub(super) fn track_type_menu(&mut self, ui: &mut egui::Ui, t: TrackView<'_>) {
        let mut chosen = None;
        ui.menu_button("Change Track Type to", |ui| {
            let mut pick = |ui: &mut egui::Ui, f: TrackFormat, text: String| {
                if ui.selectable_label(t.format == f, text).clicked() {
                    chosen = Some(f);
                    ui.close();
                }
            };
            for f in [TrackFormat::Mono, TrackFormat::Stereo] {
                pick(ui, f, f.title());
            }
            let groups: [(&str, &[TrackFormat]); 4] = [
                ("3.0", &[TrackFormat::Lrc, TrackFormat::Lcr]),
                (
                    "4.0",
                    &[TrackFormat::Lrcs, TrackFormat::Lcrs, TrackFormat::Quad],
                ),
                (
                    "5.x",
                    &[
                        TrackFormat::Five,
                        TrackFormat::FiveFilm,
                        TrackFormat::FiveOne,
                        TrackFormat::FiveOneFilm,
                    ],
                ),
                (
                    "7.x",
                    &[
                        TrackFormat::Seven,
                        TrackFormat::SevenFilm,
                        TrackFormat::SevenOne,
                        TrackFormat::SevenOneFilm,
                    ],
                ),
            ];
            for (group, formats) in groups {
                ui.menu_button(group, |ui| {
                    for &f in formats {
                        pick(ui, f, f.title());
                    }
                });
            }
            ui.menu_button("Adaptive", |ui| {
                for n in 1..=ADAPTIVE_MOST {
                    pick(ui, TrackFormat::Adaptive(n), n.to_string());
                }
            });
        });
        if let Some(f) = chosen.filter(|&f| f != t.format) {
            self.send("track.set", json!({ "track": t.place(), "format": f }));
        }
    }

    pub(super) fn audio_channel_menu(&mut self, ui: &mut egui::Ui, c: &Clip) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let (Some(a), Some(m)) = (c.audio.as_ref(), p.clip_media(c)) else {
            return;
        };
        let [ch] = m.info.heard(a)[..] else {
            return;
        };
        let current = m.info.embedded(a.stream, ch);
        let mut chosen = None;
        ui.menu_button("Audio Channel", |ui| {
            for n in 1..=m.info.embedded_count() {
                let text = format!("Embedded Channel {n}");
                if ui.selectable_label(n == current, text).clicked() {
                    chosen = Some(n);
                    ui.close();
                }
            }
        });
        if let Some(n) = chosen.filter(|&n| n != current) {
            self.send("clip.set", json!({ "clips": [c.id], "channel": n }));
        }
    }

    pub(super) fn audio_header_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        t: TrackView<'_>,
    ) {
        if ui.button("Add Audio Track").clicked() {
            self.send("track.add", json!({ "kind": "audio" }));
            ui.close();
        }
        self.timeline.automation.clear_item(ui, t.into());
        self.audio_header_bus_menu(ui, p, t);
        self.track_type_menu(ui, t);
        let text = match t.clip_count() {
            0 => "Delete Track".to_string(),
            n => format!("Delete Track and Its {n} Clip(s)"),
        };
        if ui.button(text).clicked() {
            match (lookup::tracks::last_of_kind(p, sheet_id, t), t.has_clips()) {
                (true, _) => {}
                (false, true) => self.timeline.delete_track = Some(RowTrack::Track(t.id)),
                (false, false) => self.remove_track(sheet_id, RowTrack::Track(t.id)),
            }
            ui.close();
        }
    }

    pub(super) fn remove_track(&mut self, sheet_id: &SheetId, id: RowTrack) {
        let Some(place) = self.project().and_then(|p| id.place(p, sheet_id)) else {
            return;
        };
        self.send("track.remove", json!({ "track": place, "force": true }));
        let locked = self.project().is_some_and(|p| match id {
            RowTrack::Track(tid) => p.tracks(sheet_id).by_id(tid).is_some_and(|t| t.locked),
            RowTrack::Subtitle(sid) => p.subtitle_by_id(sheet_id, sid).is_some_and(|t| t.locked),
        });
        if !locked && let RowTrack::Track(tid) = id {
            self.timeline.forget_track(tid);
        }
    }

    pub(super) fn delete_track_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(id) = self.timeline.delete_track.take() else {
            return;
        };
        let (mut open, mut delete, mut cancel) = (true, false, false);
        crate::dialog::window(ctx, "Delete Track?", &mut open, |ui| {
            ui.label("The selection has active data.");
            crate::dialog::footer(ui, |ui| {
                delete = crate::dialog::main_button(ui, "Delete", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if delete {
            self.remove_track(sheet_id, id);
        } else if open && !cancel {
            self.timeline.delete_track = Some(id);
        }
    }
}

impl crate::timeline::TimelineView {
    pub(super) fn empty_source_slot(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        t: TrackView<'_>,
        rows: &[(TrackSlot, TrackSlot)],
    ) {
        let want = match t.kind {
            TrackKind::Video => TrackSlot::MAIN,
            TrackKind::Audio => TrackSlot::new(TrackKind::Audio, 1).expect("A1"),
        };
        if rows.iter().all(|&(id, _)| id != want) {
            return;
        }
        let r = ui.interact(at, egui::Id::unique(("source-slot", &t.id)), Sense::click());
        let name = format!("Source Slot {}", t.place());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        r.context_menu(|ui| {
            if ui.button(want.to_string()).clicked() {
                self.target = (!t.is_main()).then_some(t.id);
                ui.close();
            }
        });
    }

    pub(super) fn toggle_snap(&mut self) {
        self.options.snapping = !self.options.snapping;
        self.options.save();
    }

    pub(super) fn scroll_rows(&mut self, ui: &egui::Ui, band: Rect, rows: &Rows) {
        let over = rows.overflow(NEW_TRACK_STRIP);
        if over <= 0.0 || self.drag.is_some() || !ui.rect_contains_pointer(band) {
            return;
        }
        let dy = ui.input(
            |i| match i.modifiers.command || i.modifiers.alt || i.modifiers.shift {
                true => 0.0,
                false => i.smooth_scroll_delta.y,
            },
        );
        if dy != 0.0 {
            self.rows_lift = (self.rows_lift + dy).clamp(0.0, over);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn row_scrollbar(&mut self, ui: &egui::Ui, rows: &Rows) {
        let over = rows.overflow(NEW_TRACK_STRIP);
        if over <= 0.0 {
            return;
        }
        let area = rows.area;
        let bar = Rect::from_min_max(
            pos2(area.right() - 8.0, area.top() + NEW_TRACK_STRIP),
            pos2(area.right() - 2.0, area.bottom()),
        );
        let used = rows.used().max(1.0);
        let h = bar.height();
        let thumb_h = (h * (used - over) / used).clamp(16.0_f32.min(h), h);
        let travel = (h - thumb_h).max(1.0);
        let resp = ui.interact(
            bar,
            ui.scope_id().with("row-scrollbar"),
            Sense::click_and_drag(),
        );
        if resp.dragged() {
            let dy = resp.drag_delta().y;
            self.rows_lift = (self.rows_lift - dy * over / travel).clamp(0.0, over);
        } else if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let at = ((pos.y - bar.top() - thumb_h / 2.0) / travel).clamp(0.0, 1.0);
            self.rows_lift = over * (1.0 - at);
        }
        let top = bar.top() + travel * (over - self.rows_lift) / over;
        let thumb = Rect::from_min_size(pos2(bar.left(), top), vec2(bar.width(), thumb_h));
        let c = theme::colors();
        let painter = ui.painter_at(bar);
        painter.rect_filled(bar, 3.0, c.panel_dark.gamma_multiply(0.8));
        let shade = if resp.hovered() || resp.dragged() {
            c.text_dim
        } else {
            c.line
        };
        painter.rect_filled(thumb, 3.0, shade);
    }

    pub(super) fn forget_track(&mut self, removed: TrackId) {
        if self.target == Some(removed) {
            self.target = None;
        }
        if self.enlarged == Some(removed) {
            self.enlarged = None;
        }
    }
}
