use super::geometry::{NEW_TRACK_STRIP, RowTrack, Rows};
use crate::bridge;
use crate::bridge::PlayerId;
use crate::controls::theme;
use crate::controls::theme::dim;
use eframe::egui;
use eframe::egui::{Align2, Rect, RichText, Sense, pos2, vec2};
use vidcut_commands::{
    AnyTrackRef, ClipRef, EditCommand, EditDetectSceneCuts, EditDissolve, EditRemoveTransition,
    EditTool, MarkersAdd, NewTrack, OneOrMany, Page, ProjectCommand, ProjectSet, Request, Resync,
    TimelineCommand, TimelineSet, TrackAdd, TrackSet, WindowCommand,
};
use vidcut_project::automation::Param;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    ADAPTIVE_MOST, ClipId, Project, TrackFormat, TrackId, TrackKind, TrackSlot, TrackView,
};
use vidcut_project::time::TimeSpec;
use vidcut_settings::shortcuts::Action;

use super::edit_points::ZOOM;
use super::widgets::{
    Toolbar, colored_header_button, every_track, format_label, header_button, held_header_button,
    icon, icon_toggle, kind_title, label_line, slot, spread, track_color_menu, track_title,
};
use super::{BOX_CONTROL, HEADER, geometry, tools, view};
use vidcut_project::lookup;

pub(crate) struct HeadersEnv<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) snap: &'a bridge::Snapshot,
    pub(crate) page: Page,
    pub(crate) clips_hidden: bool,
    pub(crate) bus_assign_open: bool,
    pub(crate) key_tray: bool,
    pub(crate) open_bin: Option<&'a str>,
    pub(crate) selected_strip_clips: &'a dyn Fn() -> Vec<ClipId>,
    pub(crate) current_strip_clip: &'a dyn Fn() -> Option<&'a vidcut_project::model::Clip>,
    pub(crate) meter_width: f32,
    pub(crate) subtitle_looks: &'a dyn Fn() -> Vec<vidcut_settings::looks::Look>,
}

impl HeadersEnv<'_> {
    fn tc(&self, frame: i64) -> String {
        match self.project {
            Some(p) => p.timecode(frame),
            None => vidcut_project::time::format_timecode(
                frame,
                vidcut_project::time::Rational::new(30, 1).expect("valid"),
                0,
                false,
            ),
        }
    }
}

#[derive(Default)]
pub(crate) struct HeadersOut {
    pub(crate) send: Vec<(Vec<Request>, Option<String>)>,
    pub(crate) open_speech: bool,
    pub(crate) open_track_dialog: Option<(usize, vidcut_project::model::SubtitleTrack)>,
    pub(crate) toggle_bus_assign: bool,
    pub(crate) toggle_automation: bool,
    pub(crate) toggle_dynamic: bool,
    pub(crate) split_at_playhead: bool,
    pub(crate) trim_start_end: Option<vidcut_project::model::Edge>,
    pub(crate) add_title: bool,
    pub(crate) add_subtitle: Option<Option<vidcut_project::model::SubtitleTrackId>>,
    pub(crate) export_subtitle: Option<vidcut_project::model::SubtitleTrackId>,
    pub(crate) time_words: Option<vidcut_project::model::SubtitleTrackId>,
    pub(crate) open_speed_dialog: bool,
    pub(crate) edit_function: Option<&'static str>,
    pub(crate) replace_clip: bool,
    pub(crate) hide_clips: Option<bool>,
    pub(crate) set_key_tray: Option<bool>,
    pub(crate) viewer_background: Option<vidcut_commands::ViewerBackground>,
}

impl HeadersOut {
    fn send_one(&mut self, req: Request) {
        self.send.push((vec![req], None));
    }

    fn send_many(&mut self, reqs: Vec<Request>, label: Option<String>) {
        self.send.push((reqs, label));
    }

    fn absorb_cues(&mut self, p: &Project, sheet_id: &SheetId, cout: super::cues::CuesOut) {
        self.send.extend(cout.send);
        if cout.add_subtitle.is_some() {
            self.add_subtitle = cout.add_subtitle;
        }
        if cout.export_subtitle.is_some() {
            self.export_subtitle = cout.export_subtitle;
        }
        if cout.time_words.is_some() {
            self.time_words = cout.time_words;
        }
        if let Some((ti, id)) = cout.open_track_dialog
            && let Some(t) = p.subtitle_by_id(sheet_id, id)
        {
            self.open_track_dialog = Some((ti, t.clone()));
        }
    }
}

pub(crate) struct ToolbarUi<'a> {
    pub(crate) offline_menu: &'a mut dyn FnMut(&mut egui::Ui),
    pub(crate) viewer_background: vidcut_commands::ViewerBackground,
    pub(crate) shown_project: Option<&'a Project>,
    pub(crate) shown_key: Option<vidcut_project::model::TimelineId>,
    pub(crate) render_range_menu: &'a mut dyn FnMut(&mut egui::Ui) -> egui::Response,
    pub(crate) monitor_menu: &'a mut dyn FnMut(&mut egui::Ui) -> egui::Response,
    pub(crate) recording_menu: &'a mut dyn FnMut(&mut egui::Ui) -> egui::Response,
}

pub(crate) enum AudioSlot<'a> {
    BusMenu(&'a mut egui::Ui, TrackView<'a>),
    Outputs(&'a mut egui::Ui, Rect, TrackView<'a>),
    AutomatedFader(&'a mut egui::Ui, Rect, f64, f64),
    FaderField(&'a mut egui::Ui, Rect, TrackView<'a>, f64),
    Meter(&'a egui::Painter, Rect, &'a str, TrackId),
    KeepLive(&'a egui::Context),
}

fn merge_headers_out(dst: &mut HeadersOut, src: HeadersOut) {
    dst.send.extend(src.send);
    dst.open_speech |= src.open_speech;
    if src.open_track_dialog.is_some() {
        dst.open_track_dialog = src.open_track_dialog;
    }
    dst.toggle_bus_assign |= src.toggle_bus_assign;
    dst.toggle_automation |= src.toggle_automation;
    dst.toggle_dynamic |= src.toggle_dynamic;
    dst.split_at_playhead |= src.split_at_playhead;
    if src.trim_start_end.is_some() {
        dst.trim_start_end = src.trim_start_end;
    }
    dst.add_title |= src.add_title;
    if src.add_subtitle.is_some() {
        dst.add_subtitle = src.add_subtitle;
    }
    if src.export_subtitle.is_some() {
        dst.export_subtitle = src.export_subtitle;
    }
    if src.time_words.is_some() {
        dst.time_words = src.time_words;
    }
    dst.open_speed_dialog |= src.open_speed_dialog;
    if src.edit_function.is_some() {
        dst.edit_function = src.edit_function;
    }
    dst.replace_clip |= src.replace_clip;
    if src.hide_clips.is_some() {
        dst.hide_clips = src.hide_clips;
    }
    if src.set_key_tray.is_some() {
        dst.set_key_tray = src.set_key_tray;
    }
    if src.viewer_background.is_some() {
        dst.viewer_background = src.viewer_background;
    }
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn timeline_toolbar(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        slots: &mut ToolbarUi<'_>,
    ) -> HeadersOut {
        let mut out = HeadersOut::default();
        profiling::function_scope!();
        use Toolbar as T;
        let page = env.page;
        let filter = p
            .timeline()
            .map(|t| t.clip_filter.clone())
            .unwrap_or_default();
        let row = crate::controls::row::Row {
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
            crate::controls::row::fit_row(self, ui, row, |tl, ui, t| match t {
                T::Title => ui.label(RichText::new("Timeline").strong()),
                T::ViewOptions => {
                    let glyph = RichText::new(icon::VIEW_OPTIONS).size(15.0);
                    let r = ui.menu_button(glyph, |ui| {
                        let bg = tl.view_options_menu(
                            slots.shown_project,
                            slots.shown_key,
                            sheet_id,
                            ui,
                            slots.viewer_background,
                            slots.offline_menu,
                        );
                        if bg != slots.viewer_background {
                            out.viewer_background = Some(bg);
                        }
                    });
                    r.response.on_hover_text("Timeline View Options")
                }
                T::Insert | T::Overwrite | T::Replace | T::Snap | T::Linked | T::PositionLock => {
                    tl.edit_tools(env, ui, p, t, &mut out)
                }
                T::Flag => {
                    let fenv = super::flags::FlagEnv {
                        project: env.snap.project(),
                        sheet_id,
                        viewer: env.snap.viewer,
                        source_media: None,
                        selected_clips: &env.snap.selection.clips,
                    };
                    let (resp, send) = tl.flag_tool(&fenv, &env.snap.bindings, ui);
                    if let Some(req) = send {
                        out.send_one(req);
                    }
                    resp
                }
                T::Render => (slots.render_range_menu)(ui),
                T::Clips => {
                    let r = ui.selectable_label(!env.clips_hidden, "Clips");
                    if r.clicked() {
                        out.hide_clips = Some(!env.clips_hidden);
                    }
                    if !filter.is_all() {
                        crate::controls::clip_filter::underline(ui, &r);
                    }
                    r
                }
                T::Filter => {
                    let mut to = None;
                    let r = ui.menu_button(icon::CLIP_FILTER, |ui| {
                        let ctx = crate::controls::clip_filter::Context {
                            project: p,
                            selected: (env.selected_strip_clips)(),
                            current: (env.current_strip_clip)(),
                            open_bin: env.open_bin,
                        };
                        to = crate::controls::clip_filter::menu(ui, &filter, &ctx);
                    });
                    if let Some(f) = to {
                        out.send_one(Request::Timeline(TimelineCommand::TimelineSet(
                            TimelineSet {
                                clip_filter: Some(f),
                                ..TimelineSet::default()
                            },
                        )));
                    }
                    r.response
                }
                T::Monitor => (slots.monitor_menu)(ui),
                T::BusAssign => {
                    let can = p.compound_path.is_empty();
                    let r = ui.add_enabled(
                        can,
                        egui::Button::selectable(env.bus_assign_open, "Bus Assign"),
                    );
                    if r.clicked() {
                        out.toggle_bus_assign = true;
                    }
                    r
                }
                T::Automation => {
                    let r = ui.selectable_label(p.automation_on(), "Automation");
                    if r.clicked() {
                        out.toggle_automation = true;
                    }
                    r
                }
                T::FollowsEdit => {
                    let on = p.settings.automation_follows_edit;
                    let r = ui.selectable_label(on, "Follows Edit");
                    if r.clicked() {
                        out.send_one(Request::Project(ProjectCommand::ProjectSet(ProjectSet {
                            automation_follows_edit: Some(!on),
                            ..ProjectSet::default()
                        })));
                    }
                    r
                }
                T::Pencil => {
                    let on = tl.automation.pencil;
                    let r = ui.selectable_label(on, "Pencil");
                    if r.clicked() {
                        tl.automation.pencil = !on;
                    }
                    r
                }
                T::Recording => (slots.recording_menu)(ui),
                T::Summary => ui.label(dim(format!(
                    "{} clips, {}",
                    p.tracks(sheet_id)
                        .iter()
                        .map(TrackView::clip_count)
                        .sum::<usize>(),
                    env.tc(p.end(sheet_id))
                ))),
                T::ZoomIn => {
                    let r = ui.small_button("+");
                    if r.clicked() {
                        let o = &mut tl.options;
                        o.ppf = (o.ppf * 1.5).min(*ZOOM.end());
                        super::save_options(o);
                    }
                    r
                }
                T::ZoomOut => {
                    let r = ui.small_button("−");
                    if r.clicked() {
                        let o = &mut tl.options;
                        o.ppf = (o.ppf / 1.5).max(*ZOOM.start());
                        super::save_options(o);
                    }
                    r
                }
                T::Marks => {
                    let marks = match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
                        (None, None) => "no In/Out".to_string(),
                        (a, b) => format!(
                            "In {}  Out {}",
                            a.map_or("-".into(), |f| env.tc(f)),
                            b.map_or("-".into(), |f| env.tc(f - 1)),
                        ),
                    };
                    ui.label(dim(marks))
                }
            });
        });
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn timeline_boxes(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        upper: Rect,
        lower: Rect,
        rows: &Rows,
        p: &Project,
        sheet_id: &SheetId,
    ) -> HeadersOut {
        let mut out = HeadersOut::default();
        profiling::function_scope!();
        if matches!(env.page, Page::Audio | Page::Edit) {
            let area = lower.shrink2(vec2(3.0, 0.0));
            let split = area.left() + area.width() * 3.0 / (3 + 6usize) as f32;
            let menus = Rect::from_min_max(area.min, pos2(split, area.bottom()));
            self.timeline_menus(env, ui, menus, p, sheet_id, &mut out);
            let tools = Rect::from_min_max(pos2(split, area.top()), area.max);
            self.timeline_tools(env, ui, tools, p, &mut out);
            return out;
        }
        let strip = upper.right() - geometry::HEADER_LABEL;
        label_line(ui, Rect::from_min_max(pos2(strip, upper.top()), upper.max));
        let menus = Rect::from_min_max(upper.min, pos2(strip, upper.bottom()));
        self.timeline_menus(env, ui, menus, p, sheet_id, &mut out);
        for row in &rows.rows {
            let r = row.rect.rect;
            let at = Rect::from_min_max(pos2(strip, r.top()), pos2(upper.right(), r.bottom()));
            self.track_label(env, ui, at, row.track, p, sheet_id, true, &mut out);
        }
        self.timeline_tools(env, ui, lower.shrink2(vec2(3.0, 0.0)), p, &mut out);
        out
    }

    fn timeline_menus(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        menus: Rect,
        p: &Project,
        sheet_id: &SheetId,
        out: &mut HeadersOut,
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
        let r = menu(ui).menu_button(glyph(icon::TIMELINE_OPTIONS), |ui| {
            self.options_menu(env, ui, p, out)
        });
        named(r.response, "Timeline Options");
        let r = menu(ui).menu_button(glyph(icon::TIMELINE_ACTIONS), |ui| {
            let sub = self.timeline_actions_menu(env, ui, p, sheet_id, true);
            merge_headers_out(out, sub);
        });
        named(r.response, "Timeline Actions");
        let r = menu(ui).menu_button(glyph(icon::EDIT_ACTIONS), |ui| {
            self.edit_actions_menu(env, sheet_id, ui, out)
        });
        named(r.response, "Edit Actions");
    }

    pub(crate) fn take_edit_only(&mut self, snap: &bridge::Snapshot, ui: &egui::Ui) {
        let id = egui::Id::unique("edit-only-rev");
        let seen = ui.data(|d| d.get_temp::<u64>(id).unwrap_or(0));
        if snap.edit_only_rev != seen {
            ui.data_mut(|d| d.insert_temp(id, snap.edit_only_rev));
            self.video_only = snap.video_only;
            self.audio_only = snap.audio_only;
        }
        let id = egui::Id::unique("source-controls-rev");
        let seen = ui.data(|d| d.get_temp::<u64>(id).unwrap_or(0));
        if snap.source_controls_rev != seen {
            ui.data_mut(|d| d.insert_temp(id, snap.source_controls_rev));
            self.source_controls = snap.source_controls.clone();
        }
    }

    fn source_shape(&self, env: &HeadersEnv<'_>, p: &Project) -> Option<(bool, Vec<TrackFormat>)> {
        if env.snap.open_generator().is_some() {
            return Some((true, Vec::new()));
        }
        if let Some(k) = env.snap.open_compound() {
            let sound = k.has_sound().then_some(TrackFormat::Stereo);
            return (!env.snap.decompose_on_edit).then(|| {
                (
                    k.has_picture() || !k.has_sound(),
                    sound.into_iter().collect(),
                )
            });
        }
        if let Some(t) = env.snap.open_source_timeline() {
            let k = p.played(t.id)?;
            let sound = k.has_sound().then_some(TrackFormat::Stereo);
            return (!env.snap.decompose_on_edit).then(|| {
                (
                    k.has_picture() || !k.has_sound(),
                    sound.into_iter().collect(),
                )
            });
        }
        if env.snap.viewer != vidcut_commands::ViewerMode::SourceClip {
            return None;
        }
        let m = p.media(env.snap.source_media?)?;
        let formats = m.info.sound_tracks().iter().map(|t| t.format).collect();
        Some((m.info.video.is_some(), formats))
    }

    fn source_rows(
        &self,
        env: &HeadersEnv<'_>,
        p: &Project,
        sheet_id: &SheetId,
    ) -> (Vec<TrackFormat>, Vec<(TrackSlot, TrackSlot)>) {
        let Some((picture, formats)) = self.source_shape(env, p) else {
            return (Vec::new(), Vec::new());
        };
        let target = self.target(p, sheet_id).map(TrackSlot::of);
        let rows = self
            .source_controls
            .rows_of(picture, formats.len(), self.audio_only, target);
        (formats, rows)
    }

    fn source_control(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        id: TrackSlot,
        rows: &[(TrackSlot, TrackSlot)],
        out: &mut HeadersOut,
    ) {
        let label = id.to_string();
        let on = !self.source_controls.off.contains(&label);
        let r = header_button(ui, at, &label, format_args!("Source {label}"), on);
        if r.clicked() {
            let mut off = self.source_controls.off.clone();
            if on {
                off.insert(label.clone());
            } else {
                off.remove(&label);
            }
            self.source_controls.off = off.clone();
            out.send_one(Request::Window(WindowCommand::GuiSourceTracks {
                off: Some(off),
                rows: None,
            }));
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
                    let next = self.source_controls.swapped(&label, &other_name);
                    out.send_one(Request::Window(WindowCommand::GuiSourceTracks {
                        off: None,
                        rows: Some(next.rows.clone()),
                    }));
                    self.source_controls = next;
                    ui.close();
                }
            }
        });
    }

    fn track_name_edit(&mut self, ui: &mut egui::Ui, t: TrackView<'_>, out: &mut HeadersOut) {
        let field = egui::Id::unique(("track-name", &t.id));
        let Some((_, text)) = self.track_naming.as_mut() else {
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
        self.track_naming = None;
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) && text != track_title(t) {
            out.send_one(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                name: Some(text),
                ..TrackSet::new(AnyTrackRef::from(t.id))
            })));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn source_only_rows(
        &mut self,
        ui: &mut egui::Ui,
        lower_rect: Rect,
        rows: &Rows,
        p: &Project,
        sheet_id: &SheetId,
        source: &(Vec<TrackFormat>, Vec<(TrackSlot, TrackSlot)>),
        out: &mut HeadersOut,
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
            self.source_control(&mut child, at, id, all, out);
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

    pub(crate) fn edit_only_toggles(&mut self, ui: &mut egui::Ui, size: f32) -> HeadersOut {
        let mut out = HeadersOut::default();
        let video = self.video_only;
        let r = ui.add(egui::Button::selectable(
            video,
            RichText::new(icon::VIDEO_ONLY).size(size),
        ));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, video, "Video Only"));
        if r.on_hover_text("Insert Video Only").clicked() {
            let on = !video;
            self.video_only = on;
            if on {
                self.audio_only = false;
            }
            out.send_one(Request::Window(WindowCommand::GuiOnly {
                video_only: Some(on),
                audio_only: None,
            }));
        }
        let audio = self.audio_only;
        let r = ui.add(egui::Button::selectable(
            audio,
            RichText::new(icon::AUDIO_ONLY).size(size),
        ));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, audio, "Audio Only"));
        if r.on_hover_text("Insert Audio Only").clicked() {
            let on = !audio;
            self.audio_only = on;
            if on {
                self.video_only = false;
            }
            out.send_one(Request::Window(WindowCommand::GuiOnly {
                video_only: None,
                audio_only: Some(on),
            }));
        }
        out
    }

    fn timeline_tools(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        area: Rect,
        p: &Project,
        out: &mut HeadersOut,
    ) {
        let mut slots = spread(area, 6usize).into_iter();
        let mut tool = |ui: &mut egui::Ui| {
            let mut child = slot(ui, slots.next().unwrap_or(area));
            child.spacing_mut().button_padding = vec2(2.0, 0.0);
            child.spacing_mut().interact_size.y = BOX_CONTROL;
            child
        };
        match (env.page == Page::Edit).then_some(self.tool) {
            Some(_) => {
                self.tool_button(
                    env,
                    &mut tool(ui),
                    (icon::SELECTION_TOOL, "Selection Mode"),
                    Action::SelectionTool,
                    EditTool::Selection,
                );
                self.tool_button(
                    env,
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
                    out.send_one(Request::Project(ProjectCommand::ProjectSet(ProjectSet {
                        ripple_on: Some(!ripple),
                        ..ProjectSet::default()
                    })));
                }
            }
        }
        let mode = match self.options.dynamic_mode {
            tools::DynamicMode::Slip => "Dynamic Trim Mode (Slip)",
            tools::DynamicMode::Slide => "Dynamic Trim Mode (Slide)",
        };
        let r = icon_toggle(
            &mut tool(ui),
            icon::DYNAMIC_TRIM,
            "Dynamic Trim",
            self.dynamic.is_some(),
        )
        .on_hover_text(mode);
        if r.clicked() {
            out.toggle_dynamic = true;
        }
        r.context_menu(|ui| {
            let o = &mut self.options;
            let before = o.dynamic_mode;
            ui.radio_value(&mut o.dynamic_mode, tools::DynamicMode::Slip, "Slip");
            ui.radio_value(&mut o.dynamic_mode, tools::DynamicMode::Slide, "Slide");
            if o.dynamic_mode != before {
                super::save_options(o);
                ui.close();
            }
        });
        match (env.page == Page::Edit).then_some(self.tool) {
            Some(_) => self.tool_button(
                env,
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
                    out.split_at_playhead = true;
                }
            }
        }
        if icon_toggle(&mut tool(ui), icon::MARKER, "Marker", false)
            .on_hover_text("Add Marker")
            .clicked()
        {
            out.send_one(Request::Timeline(TimelineCommand::MarkersAdd(
                MarkersAdd::new(TimeSpec::Frames(env.snap.timeline.position)),
            )));
        }
        if ((env.page == Page::Edit).then_some(self.tool)).is_none()
            && icon_toggle(&mut tool(ui), icon::SNAP, "Snap", self.snapping())
                .on_hover_text("Snap")
                .clicked()
        {
            self.toggle_snap();
        }
        if icon_toggle(&mut tool(ui), icon::KEYFRAMES, "Keyframes", env.key_tray)
            .on_hover_text("Keyframes")
            .clicked()
        {
            out.set_key_tray = Some(!env.key_tray);
        }
    }

    fn edit_tools(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        p: &Project,
        which: Toolbar,
        out: &mut HeadersOut,
    ) -> egui::Response {
        let named = |_tl: &Self, name: &str, action: Action| env.snap.bindings.named(name, action);
        match which {
            Toolbar::Insert => {
                let tip = named(self, "Insert Clip", Action::SmartInsert);
                let r = icon_toggle(ui, icon::INSERT_CLIP, "Insert Clip", false).on_hover_text(tip);
                if r.clicked() {
                    out.edit_function = Some("edit.insert");
                }
                r
            }
            Toolbar::Overwrite => {
                let tip = named(self, "Overwrite Clip", Action::Overwrite);
                let r = icon_toggle(ui, icon::OVERWRITE_CLIP, "Overwrite Clip", false)
                    .on_hover_text(tip);
                if r.clicked() {
                    out.edit_function = Some("edit.overwrite");
                }
                r
            }
            Toolbar::Replace => {
                let tip = named(self, "Replace Clip", Action::ReplaceClip);
                let r =
                    icon_toggle(ui, icon::REPLACE_CLIP, "Replace Clip", false).on_hover_text(tip);
                if r.clicked() {
                    out.replace_clip = true;
                }
                r
            }
            Toolbar::Snap => {
                let tip = named(self, "Snap", Action::Snapping);
                let r = icon_toggle(ui, icon::SNAP, "Snap", self.snapping()).on_hover_text(tip);
                if r.clicked() {
                    self.toggle_snap();
                }
                r
            }
            Toolbar::Linked => {
                let linked = self.options.linked_selection;
                let glyph = if linked { icon::LINKED } else { icon::UNLINKED };
                let tip = named(self, "Linked Selection", Action::LinkedSelection);
                let r = icon_toggle(ui, glyph, "Linked Selection", linked).on_hover_text(tip);
                if r.clicked() {
                    self.options.linked_selection = !linked;
                    super::save_options(&self.options);
                }
                r
            }
            _ => {
                let on = p.settings.position_lock;
                let r = icon_toggle(ui, icon::POSITION_LOCK, "Position Lock", on)
                    .on_hover_text("Position Lock");
                if r.clicked() {
                    out.send_one(Request::Project(ProjectCommand::ProjectSet(ProjectSet {
                        position_lock: Some(!on),
                        ..ProjectSet::default()
                    })));
                }
                r
            }
        }
    }

    fn tool_button(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        (glyph, name): (&str, &str),
        action: Action,
        which: EditTool,
    ) {
        let label = env.snap.bindings.named(name, action);
        if icon_toggle(ui, glyph, name, self.tool == which)
            .on_hover_text(label)
            .clicked()
        {
            self.tool = which;
        }
    }

    fn options_menu(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        p: &Project,
        out: &mut HeadersOut,
    ) {
        let mut ripple = p.settings.ripple_on;
        if ((env.page == Page::Edit).then_some(self.tool)).is_none()
            && ui.checkbox(&mut ripple, "Ripple On").changed()
        {
            out.send_one(Request::Project(ProjectCommand::ProjectSet(ProjectSet {
                ripple_on: Some(ripple),
                ..ProjectSet::default()
            })));
        }
        let snap = env.snap.bindings.named("Snap", Action::Snapping);
        let linked = env
            .snap
            .bindings
            .named("Linked Selection", Action::LinkedSelection);
        let cut = env.page == Page::Cut;
        let edit = env.page == Page::Edit;
        let o = &mut self.options;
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
            super::save_options(o);
        }
        if open_boring {
            self.boring_dialog = Some((self.options.boring_secs, self.options.jump_frames));
            ui.close();
        }
    }

    pub(crate) fn speech_item(ui: &mut egui::Ui) -> bool {
        if ui.button("Create Subtitles from Audio…").clicked() {
            ui.close();
            return true;
        }
        false
    }

    pub(crate) fn timeline_actions_menu(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        speech: bool,
    ) -> HeadersOut {
        let mut out = HeadersOut::default();
        let selected = env.snap.selection.clips.clone();
        let with = |want: fn(&vidcut_project::model::Clip) -> bool| {
            selected
                .iter()
                .any(|&id| p.clip(sheet_id, id).is_some_and(|c| want(&c)))
        };
        if speech && Self::speech_item(ui) {
            out.open_speech = true;
        }
        let video = with(|c| c.video);
        if ui
            .add_enabled(video, egui::Button::new("Detect Scene Cuts"))
            .clicked()
        {
            out.send_one(Request::Edit(EditCommand::EditDetectSceneCuts(
                EditDetectSceneCuts::new(OneOrMany::Many(
                    selected.iter().copied().map(ClipRef::Id).collect(),
                )),
            )));
            ui.close();
        }
        if !video {
            crate::controls::dialog::why(ui, "select clips with video");
        }
        ui.separator();
        if ui.button("Add Video Track").clicked() {
            out.send_one(Request::Timeline(TimelineCommand::TrackAdd(TrackAdd::new(
                NewTrack::Video,
            ))));
            ui.close();
        }
        if ui.button("Add Audio Track").clicked() {
            out.send_one(Request::Timeline(TimelineCommand::TrackAdd(TrackAdd::new(
                NewTrack::Audio,
            ))));
            ui.close();
        }
        if ui.button("Add Subtitle Track").clicked() {
            out.send_one(Request::Timeline(TimelineCommand::TrackAdd(TrackAdd::new(
                NewTrack::Subtitle,
            ))));
            ui.close();
        }
        ui.separator();
        let at = env.snap.timeline.position;
        let bindings = env.snap.bindings.clone();
        if ui
            .button(bindings.named("Split Clips", Action::Split))
            .clicked()
        {
            out.split_at_playhead = true;
            ui.close();
        }
        if ui.button("Join Match Edit Clips").clicked() {
            out.send_one(Request::Edit(EditCommand::EditJoin {
                at: Some(TimeSpec::Frames(at)),
                clips: env
                    .snap
                    .selection
                    .clips
                    .iter()
                    .copied()
                    .map(ClipRef::Id)
                    .collect(),
            }));
            ui.close();
        }
        if ui
            .button(bindings.named("Add Marker", Action::AddMarker))
            .clicked()
        {
            out.send_one(Request::Timeline(TimelineCommand::MarkersAdd(
                MarkersAdd::new(TimeSpec::Frames(at)),
            )));
            ui.close();
        }
        ui.separator();
        if ui.button("Clear Transition from All Edits").clicked() {
            out.send_one(Request::Edit(EditCommand::EditRemoveTransition(
                EditRemoveTransition {
                    all: true,
                    ..EditRemoveTransition::default()
                },
            )));
            ui.close();
        }
        if ui.button("Add Dissolve to All Edits").clicked() {
            out.send_one(Request::Edit(EditCommand::EditDissolve(EditDissolve {
                all: true,
                ..EditDissolve::default()
            })));
            ui.close();
        }
        ui.separator();
        if ui.button("Add Title").clicked() {
            out.add_title = true;
            ui.close();
        }
        if ui.button("Add Subtitle").clicked() {
            out.add_subtitle = Some(None);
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
            self.open_retime(p.subtitles(sheet_id)[t].id);
            ui.close();
        }
        if shown.is_none() {
            crate::controls::dialog::why(ui, "the shown subtitle track has no subtitles");
        }
        let sound = lookup::linked::sounds(p, sheet_id, &selected)
            .into_iter()
            .any(|id| p.clip(sheet_id, id).is_some_and(|c| c.audio.is_some()));
        if ui
            .add_enabled(sound, egui::Button::new("Ripple Delete Silence…"))
            .clicked()
        {
            self.open_silence(selected.to_vec());
            ui.close();
        }
        if !sound {
            crate::controls::dialog::why(ui, "select clips with sound");
        }
        out
    }

    fn edit_actions_menu(
        &mut self,
        env: &HeadersEnv<'_>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        out: &mut HeadersOut,
    ) {
        let at = env.snap.timeline.position;
        for (label, edge) in [
            ("Trim Start to Playhead", vidcut_project::model::Edge::Head),
            ("Trim End to Playhead", vidcut_project::model::Edge::Tail),
        ] {
            if ui.button(label).clicked() {
                if env.page == Page::Edit {
                    out.trim_start_end = Some(edge);
                } else {
                    out.send_one(vidcut_commands::Request::Edit(
                        vidcut_commands::EditCommand::EditTrimToPlayhead(
                            vidcut_commands::EditTrimToPlayhead {
                                clips: env
                                    .snap
                                    .selection
                                    .clips
                                    .iter()
                                    .copied()
                                    .map(vidcut_commands::ClipRef::Id)
                                    .collect(),
                                ..vidcut_commands::EditTrimToPlayhead::new(
                                    edge,
                                    vidcut_project::time::TimeSpec::Frames(at),
                                )
                            },
                        ),
                    ));
                }
                ui.close();
            }
        }
        let target = (env.project).and_then(|p| {
            bridge::ask().timecode_target(p, sheet_id, &env.snap.selection.clips, at)
        });
        if ui
            .add_enabled(target.is_some(), egui::Button::new("Resync Clip"))
            .on_disabled_hover_text("Select or put the playhead on a clip off its timecode")
            .clicked()
        {
            if let Some(id) = target {
                let gap = env.page == Page::Edit;
                out.send_one(Request::Edit(EditCommand::EditResync {
                    clip: Some(ClipRef::Id(id)),
                    how: Resync::Timecode,
                    at: None,
                    gap,
                }));
            }
            ui.close();
        }
        if ui
            .add_enabled(
                !env.snap.selection.clips.is_empty(),
                egui::Button::new(
                    env.snap
                        .bindings
                        .named("Change Clip Duration…", Action::ChangeDuration),
                ),
            )
            .clicked()
        {
            self.duration_dialog = Some(String::new());
            ui.close();
        }
        if ui
            .add_enabled(
                !env.snap.selection.clips.is_empty(),
                egui::Button::new(
                    env.snap
                        .bindings
                        .named("Change Clip Speed…", Action::ChangeSpeed),
                ),
            )
            .clicked()
        {
            out.open_speed_dialog = true;
            ui.close();
        }
        if env.snap.selection.clips.is_empty() {
            crate::controls::dialog::why(ui, "select clips first");
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn track_label(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        at: Rect,
        track: RowTrack,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        out: &mut HeadersOut,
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
        let auto = av.filter(|_| env.page == Page::Edit && !upper);
        let (on, text) = match (subtitle, auto, av) {
            (Some((ti, _)), _, _) => (false, format!("ST{}", ti + 1)),
            (None, Some(t), _) => (t.auto_select, t.place()),
            (None, None, Some(t)) => (self.is_target(p, sheet_id, t), t.place()),
            (None, None, None) => (false, String::new()),
        };
        r.widget_info(|| {
            let place = track.place(p, sheet_id).unwrap_or_default();
            match (subtitle, auto) {
                (Some(_), _) => egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    format!("Inspector {place}"),
                ),
                (None, Some(_)) => egui::WidgetInfo::selected(
                    egui::Role::Button,
                    true,
                    on,
                    format!("Auto Select {place}"),
                ),
                (None, None) => egui::WidgetInfo::selected(
                    egui::Role::Button,
                    true,
                    on,
                    format!("Target {place}"),
                ),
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
            .filter(|_| {
                (self.options.linked_selection || env.page == Page::Cut) && env.page != Page::Edit
            })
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
                (Some((ti, s)), _, _) => out.open_track_dialog = Some((ti, s.clone())),
                (None, Some(t), _) => {
                    let keys = ui.input(|i| i.modifiers);
                    self.auto_select_click(p, sheet_id, t, keys, out);
                }
                (None, None, Some(t)) => self.set_target(sheet_id, t),
                (None, None, None) => {}
            }
        }
        r
    }

    fn auto_select_click(
        &mut self,
        p: &Project,
        sheet_id: &SheetId,
        t: TrackView<'_>,
        keys: egui::Modifiers,
        out: &mut HeadersOut,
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
        let change: Vec<(TrackId, bool)> = change
            .into_iter()
            .filter(|&(id, on)| {
                p.tracks(sheet_id)
                    .by_id(id)
                    .is_some_and(|x| x.auto_select != on)
            })
            .collect();
        self.set_tracks(&change, |s, on| s.auto_select = Some(on), label, out);
    }

    fn set_tracks(
        &self,
        change: &[(TrackId, bool)],
        field: fn(&mut TrackSet, bool),
        label: String,
        out: &mut HeadersOut,
    ) {
        let commands = change
            .iter()
            .map(|&(id, on)| {
                let mut set = TrackSet::new(AnyTrackRef::from(id));
                field(&mut set, on);
                Request::Timeline(TimelineCommand::TrackSet(set))
            })
            .collect();
        out.send_many(commands, Some(label));
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn track_headers(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        lower_rect: Rect,
        rows: &Rows,
        p: &Project,
        sheet_id: &SheetId,
        solo_clicked: &mut dyn FnMut(&egui::Response, TrackView<'_>, bool),
    ) -> HeadersOut {
        let mut out = HeadersOut::default();
        profiling::function_scope!();
        let source = self.source_rows(env, p, sheet_id);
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
                    let cenv = super::cues::CuesEnv {
                        project: Some(p),
                        snap: env.snap,
                        drawn_playhead: self.drawn_playhead(env.snap.timeline.position),
                        subtitle_looks: env.subtitle_looks,
                    };
                    let cout = self.subtitle_header(&cenv, ui, rect, ti, p, sheet_id);
                    out.absorb_cues(p, sheet_id, cout);
                    let parts = geometry::header_parts(rect);
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    child.set_clip_rect(rect.intersect(child.clip_rect()));
                    child.spacing_mut().button_padding.x = 3.0;
                    self.track_label(
                        env,
                        &mut child,
                        parts.label,
                        RowTrack::Subtitle(p.subtitles(sheet_id)[ti].id),
                        p,
                        sheet_id,
                        false,
                        &mut out,
                    );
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
            let edit = env.page == Page::Edit;
            if let Some(color) = theme::clip_color(lookup::track_color(t)).filter(|_| edit) {
                let bar = Rect::from_min_max(
                    pos2(lower_rect.left(), r.top()),
                    pos2(lower_rect.left() + 2.0, r.bottom()),
                );
                ui.painter().rect_filled(bar, 0.0, color);
            }
            let (source_at, rect) = geometry::source_strip(rect);
            if let Some(&(id, _)) = source.1.iter().find(|(_, r)| *r == TrackSlot::of(t)) {
                self.source_control(&mut child, source_at, id, &source.1, &mut out);
            } else if edit {
                self.empty_source_slot(&mut child, source_at, sheet_id, t, &source.1);
            }
            let parts = geometry::header_parts(rect);
            label_line(&child, parts.label);
            let area = child.interact(
                parts.name,
                egui::Id::unique(("track-header", &t.id)),
                Sense::click(),
            );
            let naming = edit
                && (self.track_naming.as_ref()).is_some_and(|(id, _)| *id == RowTrack::Track(t.id));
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
                self.track_name_edit(&mut name, t, &mut out);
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
                        self.track_naming = Some((RowTrack::Track(t.id), track_title(t)));
                        child.memory_mut(|m| m.request_focus(field));
                    }
                    false => self.set_target(sheet_id, t),
                }
            }
            if t.has_sound() {
                format_label(&child, parts.name, t);
            }
            let pick = self.track_label(
                env,
                &mut child,
                parts.label,
                RowTrack::Track(t.id),
                p,
                sheet_id,
                false,
                &mut out,
            );
            let cut = env.page == Page::Cut;
            let sound_row = cut && t.kind == TrackKind::Audio;
            area.union(pick).context_menu(|ui| {
                if !sound_row && ui.button("Add Video Track").clicked() {
                    out.send_one(Request::Timeline(TimelineCommand::TrackAdd(TrackAdd::new(
                        NewTrack::Video,
                    ))));
                    ui.close();
                }
                if (!cut || sound_row) && ui.button("Add Audio Track").clicked() {
                    out.send_one(Request::Timeline(TimelineCommand::TrackAdd(TrackAdd::new(
                        NewTrack::Audio,
                    ))));
                    ui.close();
                }
                if !cut && ui.button("Add Subtitle Track").clicked() {
                    out.send_one(Request::Timeline(TimelineCommand::TrackAdd(TrackAdd::new(
                        NewTrack::Subtitle,
                    ))));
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
                    let commands: Vec<Request> = pair
                        .iter()
                        .map(|x| {
                            Request::Timeline(TimelineCommand::TrackRemove {
                                track: AnyTrackRef::from(x.id),
                                force: true,
                            })
                        })
                        .collect();
                    let label = format!("Delete Track {}", t.place());
                    out.send_one(Request::Project(ProjectCommand::Apply {
                        commands,
                        label: Some(label),
                    }));
                    if pair.iter().all(|x| !x.locked) {
                        for x in &pair {
                            self.forget_track(x.id);
                        }
                    }
                    ui.close();
                }
                if !cut && t.has_sound() {
                    self.track_type_menu(ui, t, &mut out);
                }
                if edit {
                    ui.menu_button("Change Track Color", |ui| {
                        if let Some(color) = track_color_menu(ui, t.color.as_deref()) {
                            out.send_one(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                                color: Some(color),
                                ..TrackSet::new(AnyTrackRef::from(t.id))
                            })));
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
                        out.send_one(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                            render_cache: Some(!excluded),
                            ..TrackSet::new(AnyTrackRef::from(t.id))
                        })));
                        ui.close();
                    }
                }
            });
            let (lock_at, second) = match edit {
                true => (parts.icons[0], parts.icons[1]),
                false => (parts.icons[1], parts.icons[0]),
            };
            if !edit {
                let enlarged = self.enlarged == Some(t.id);
                let glyph = if enlarged {
                    icon::SHRINK
                } else {
                    icon::ENLARGE
                };
                let name = format_args!("Enlarge {}", TrackSlot::of(t));
                if header_button(&mut child, second, glyph, name, enlarged)
                    .on_hover_text("Enlarge Track")
                    .clicked()
                {
                    self.enlarged = (!enlarged).then_some(t.id);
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
            let mut pressed = |what: &str, tip: &str, (lit, red), glyph: &str, at: Rect| {
                let name = format_args!("{what} {}", TrackSlot::of(t));
                colored_header_button(&mut child, at, glyph, name, (lit, red))
                    .on_hover_text(tip)
                    .clicked()
            };
            let tip = if held { "Position Lock" } else { "Lock Track" };
            if pressed("Lock", tip, (t.locked, held), lock, lock_at) {
                let locks = match (shift, t.locked) {
                    _ if command => Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                        position_lock: Some(true),
                        ..TrackSet::new(AnyTrackRef::from(t.id))
                    }))),
                    _ if edit && t.position_lock => {
                        Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                            position_lock: Some(false),
                            ..TrackSet::new(AnyTrackRef::from(t.id))
                        })))
                    }
                    (true, false) => every_track(
                        p,
                        sheet_id,
                        None,
                        |s, on| s.locked = Some(on),
                        true,
                        "Lock All Tracks",
                    ),
                    (true, true) => every_track(
                        p,
                        sheet_id,
                        None,
                        |s, on| s.locked = Some(on),
                        false,
                        "Unlock All Tracks",
                    ),
                    (false, _) => Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                        locked: Some(!t.locked),
                        ..TrackSet::new(AnyTrackRef::from(t.id))
                    }))),
                };
                if let Some(req) = locks {
                    out.send_one(req);
                }
            }
            if edit
                && pressed(
                    "Sync Lock",
                    "Sync Lock",
                    (t.sync_lock, false),
                    icon::SYNC_LOCK,
                    second,
                )
            {
                let syncs = match shift {
                    true => {
                        let label = format!("Sync Lock {}", kind_title(t.kind));
                        every_track(
                            p,
                            sheet_id,
                            Some(t.kind),
                            |s, on| s.sync_lock = Some(on),
                            !t.sync_lock,
                            &label,
                        )
                    }
                    false => Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                        sync_lock: Some(!t.sync_lock),
                        ..TrackSet::new(AnyTrackRef::from(t.id))
                    }))),
                };
                if let Some(req) = syncs {
                    out.send_one(req);
                }
            }
            if t.has_sound()
                || (self.options.linked_selection || env.page == Page::Cut)
                    && env.page != Page::Edit
            {
                let shown = if t.has_sound() {
                    Some(t.id)
                } else {
                    geometry::over(p, sheet_id, t)
                };
                let muted = shown
                    .and_then(|id| p.tracks(sheet_id).by_id(id))
                    .is_some_and(|a| a.muted);
                let sound = if muted {
                    icon::AUDIO_OFF
                } else {
                    icon::AUDIO_ON
                };
                let tip = if muted { "Unmute Track" } else { "Mute Track" };
                if pressed("Audio", tip, (muted, false), sound, parts.icons[3]) {
                    let heard_views = if t.has_sound() {
                        vec![t]
                    } else {
                        geometry::heard_on(p, sheet_id, t)
                    };
                    let commands: Vec<Request> = heard_views
                        .iter()
                        .map(|a| {
                            Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                                muted: Some(!muted),
                                ..TrackSet::new(AnyTrackRef::from(a.id))
                            }))
                        })
                        .collect();
                    let change = match commands.len() {
                        0 => None,
                        1 => commands.into_iter().next(),
                        _ => {
                            let names: Vec<String> =
                                heard_views.iter().map(|a| a.place()).collect();
                            Some(Request::Project(ProjectCommand::Apply {
                                commands,
                                label: Some(format!(
                                    "{} {}",
                                    if muted { "Unmute" } else { "Mute" },
                                    names.join(", ")
                                )),
                            }))
                        }
                    };
                    if let Some(req) = change {
                        out.send_one(req);
                    }
                }
            }
            if t.kind == TrackKind::Video {
                let picture = if t.video_enabled {
                    icon::VIDEO_ON
                } else {
                    icon::VIDEO_OFF
                };
                if pressed(
                    "Video",
                    "Disable Track",
                    (!t.video_enabled, false),
                    picture,
                    parts.icons[4],
                ) {
                    out.send_one(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                        video_enabled: Some(!t.video_enabled),
                        ..TrackSet::new(AnyTrackRef::from(t.id))
                    })));
                }
            }
            let paired = geometry::over(p, sheet_id, t)
                .filter(|_| {
                    (self.options.linked_selection || env.page == Page::Cut)
                        && env.page != Page::Edit
                })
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
                self.solo_button(&mut child, parts.icons[2], a, p, tip, solo_clicked);
            }
        }
        self.source_only_rows(ui, lower_rect, rows, p, sheet_id, &source, &mut out);
        out
    }

    fn solo_button(
        &self,
        ui: &mut egui::Ui,
        at: Rect,
        t: TrackView<'_>,
        p: &Project,
        tip: &str,
        solo_clicked: &mut dyn FnMut(&egui::Response, TrackView<'_>, bool),
    ) {
        let vca = p.vca_level(t.vca);
        let solo = ui.put(
            at,
            crate::controls::mixer::solo_look(t, vca, RichText::new("S").size(13.0)),
        );
        solo.widget_info(|| {
            let name = format_args!("Solo {}", TrackSlot::of(t));
            egui::WidgetInfo::selected(egui::Role::Button, true, t.solo, name)
        });
        let solo = solo.on_hover_text(tip);
        solo_clicked(&solo, t, self.options.exclusive_solo);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn audio_headers(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        lower_rect: Rect,
        rows: &Rows,
        p: &Project,
        sheet_id: &SheetId,
        solo_clicked: &mut dyn FnMut(&egui::Response, TrackView<'_>, bool),
        audio_ui: &mut dyn FnMut(AudioSlot<'_>),
    ) -> HeadersOut {
        let mut out = HeadersOut::default();
        let width = env.meter_width;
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
                self.set_target(sheet_id, t);
                self.automation.focus = None;
            }
            let pick = self.track_label(
                env,
                &mut child,
                parts.label,
                RowTrack::Track(t.id),
                p,
                sheet_id,
                false,
                &mut out,
            );
            area.union(pick).context_menu(|ui| {
                self.audio_header_menu(env, ui, p, sheet_id, t, audio_ui, &mut out)
            });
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
            let now = env.snap.player(PlayerId::Timeline).position as f64;
            let vca = p.vca_level_at(t.vca, now);
            let auto = |param: Param| {
                (!p.followed(t).points(param).is_empty())
                    .then(|| lookup::automation::Strip::from(t).value_at(param, now))
            };
            let muted = auto(Param::Mute).map_or(t.muted, |v| v == 1.0);
            type AudioButton<'a> = (
                &'a str,
                &'a str,
                &'a str,
                bool,
                bool,
                bool,
                fn(&mut TrackSet, bool),
                Rect,
            );
            let buttons: [AudioButton<'_>; 2] = [
                (
                    "Lock",
                    "Lock Track",
                    lock,
                    t.locked,
                    t.locked,
                    false,
                    |s, on| s.locked = Some(on),
                    lock_at,
                ),
                (
                    "Mute",
                    "Mute",
                    "M",
                    muted || vca.muted,
                    t.muted,
                    true,
                    |s, on| s.muted = Some(on),
                    mute_at,
                ),
            ];
            for (what, tip, glyph, lit, own, is_mute, field, at) in buttons {
                let name = format_args!("{what} {}", TrackSlot::of(t));
                if is_mute && auto(Param::Mute).is_some() {
                    held_header_button(&mut child, at, glyph, name, lit);
                    continue;
                }
                if header_button(&mut child, at, glyph, name, lit)
                    .on_hover_text(tip)
                    .clicked()
                {
                    let mut set = TrackSet::new(AnyTrackRef::from(t.id));
                    field(&mut set, !own);
                    out.send_one(Request::Timeline(TimelineCommand::TrackSet(set)));
                }
            }
            self.solo_button(&mut child, solo_at, t, p, "Solo", solo_clicked);
            match auto(Param::Fader) {
                Some(db) => audio_ui(AudioSlot::AutomatedFader(
                    &mut child,
                    parts.fader,
                    db,
                    vca.volume_db,
                )),
                None => {
                    audio_ui(AudioSlot::FaderField(
                        &mut child,
                        parts.fader,
                        t,
                        vca.volume_db,
                    ));
                }
            }
            if let Some(at) = parts.outputs {
                audio_ui(AudioSlot::Outputs(&mut child, at, t));
            }
            if let Some(line) = parts.automation {
                let mut at = child.new_child(egui::UiBuilder::new().max_rect(line));
                (self.automation).row_menu(&mut at, t.into(), line.width());
            }
            let place = t.place();
            audio_ui(AudioSlot::Meter(child.painter(), parts.meter, &place, t.id));
        }
        audio_ui(AudioSlot::KeepLive(ui.ctx()));
        out
    }

    fn track_type_menu(&self, ui: &mut egui::Ui, t: TrackView<'_>, out: &mut HeadersOut) {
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
            out.send_one(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                format: Some(f),
                ..TrackSet::new(AnyTrackRef::from(t.id))
            })));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn audio_header_menu(
        &mut self,
        env: &HeadersEnv<'_>,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        t: TrackView<'_>,
        audio_ui: &mut dyn FnMut(AudioSlot<'_>),
        out: &mut HeadersOut,
    ) {
        if ui.button("Add Audio Track").clicked() {
            out.send_one(Request::Timeline(TimelineCommand::TrackAdd(TrackAdd::new(
                NewTrack::Audio,
            ))));
            ui.close();
        }
        self.automation.clear_item(ui, t.into());
        audio_ui(AudioSlot::BusMenu(ui, t));
        self.track_type_menu(ui, t, out);
        let text = match t.clip_count() {
            0 => "Delete Track".to_string(),
            n => format!("Delete Track and Its {n} Clip(s)"),
        };
        if ui.button(text).clicked() {
            match (lookup::tracks::last_of_kind(p, sheet_id, t), t.has_clips()) {
                (true, _) => {}
                (false, true) => self.delete_track = Some(RowTrack::Track(t.id)),
                (false, false) => self.remove_track(env, sheet_id, RowTrack::Track(t.id), out),
            }
            ui.close();
        }
    }

    fn remove_track(
        &mut self,
        env: &HeadersEnv<'_>,
        sheet_id: &SheetId,
        id: RowTrack,
        out: &mut HeadersOut,
    ) {
        let track = match id {
            RowTrack::Track(tid) => {
                if env
                    .project
                    .and_then(|p| p.tracks(sheet_id).by_id(tid))
                    .is_none()
                {
                    return;
                }
                AnyTrackRef::from(tid)
            }
            RowTrack::Subtitle(sid) => {
                if env
                    .project
                    .and_then(|p| p.subtitle_by_id(sheet_id, sid))
                    .is_none()
                {
                    return;
                }
                AnyTrackRef::from(sid)
            }
        };
        out.send_one(Request::Timeline(TimelineCommand::TrackRemove {
            track,
            force: true,
        }));
        let locked = env.project.is_some_and(|p| match id {
            RowTrack::Track(tid) => p.tracks(sheet_id).by_id(tid).is_some_and(|t| t.locked),
            RowTrack::Subtitle(sid) => p.subtitle_by_id(sheet_id, sid).is_some_and(|t| t.locked),
        });
        if !locked && let RowTrack::Track(tid) = id {
            self.forget_track(tid);
        }
    }

    pub(crate) fn has_delete_track(&self) -> bool {
        self.delete_track.is_some()
    }

    pub(crate) fn delete_track_window(
        &mut self,
        env: &HeadersEnv<'_>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> HeadersOut {
        let mut out = HeadersOut::default();
        let Some(id) = self.delete_track.take() else {
            return out;
        };
        let (mut open, mut delete, mut cancel) = (true, false, false);
        crate::controls::dialog::window(ctx, "Delete Track?", &mut open, |ui| {
            ui.label("The selection has active data.");
            crate::controls::dialog::footer(ui, |ui| {
                delete = crate::controls::dialog::main_button(ui, "Delete", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if delete {
            self.remove_track(env, sheet_id, id, &mut out);
        } else if open && !cancel {
            self.delete_track = Some(id);
        }
        out
    }
}

impl crate::panels::timeline::TimelineView {
    pub(super) fn empty_source_slot(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        sheet_id: &SheetId,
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
        r.widget_info(|| {
            let name = format_args!("Source Slot {}", TrackSlot::of(t));
            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
        });
        r.context_menu(|ui| {
            if ui.button(want.to_string()).clicked() {
                self.set_target(sheet_id, t);
                ui.close();
            }
        });
    }

    pub(super) fn toggle_snap(&mut self) {
        self.options.snapping = !self.options.snapping;
        super::save_options(&self.options);
    }

    pub(crate) fn scroll_rows(&mut self, ui: &egui::Ui, band: Rect, rows: &Rows) {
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

    pub(crate) fn row_scrollbar(&mut self, ui: &egui::Ui, rows: &Rows) {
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
        self.targets.retain(|_, id| *id != removed);
        if self.enlarged == Some(removed) {
            self.enlarged = None;
        }
    }
}
