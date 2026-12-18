use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, vec2,
};
use vidcut_commands::{
    MediaCommand, OneOrMany, PoolMode, Request, TimelineCommand, TimelineFormat, TimelineNew,
    TimelineRef, TimelineSet, TimelineSource, ViewerLoad, WindowCommand,
};
use vidcut_project::Project;
use vidcut_project::model::SheetId;
use vidcut_project::model::{MediaId, TimelineId, TimelineSettings, TrackKind};
use vidcut_project::time::{TimeSpec, format_timecode};

use crate::dialogs::project::Format;
use crate::number::Number;
use crate::pool::PoolHover;
use crate::workspace::Workspace;
use crate::{dialog, theme};
use vidcut_project::lookup;
use vidcut_project::lookup::{AUDIO_TRACKS, VIDEO_TRACKS};

const STRIP_HEADER: f32 = 20.0;
const STRIP_BODY: f32 = 54.0;

#[derive(Clone, Copy)]
pub(crate) enum Clicked {
    Timeline(TimelineId),
    Compound(TimelineId),
    Media(MediaId),
}

impl Clicked {
    fn source(self) -> TimelineSource {
        match self {
            Clicked::Timeline(id) => TimelineSource {
                timeline: Some(TimelineRef::Id(id)),
                ..TimelineSource::default()
            },
            Clicked::Compound(id) => TimelineSource {
                compound: Some(TimelineRef::Id(id)),
                ..TimelineSource::default()
            },
            Clicked::Media(id) => TimelineSource {
                media: Some(id),
                ..TimelineSource::default()
            },
        }
    }
}

struct NewTimeline {
    name: String,
    bin: String,
    video: u32,
    audio: u32,
    use_project: bool,
    format: Format,
    clips: Vec<TimelineSource>,
    use_marks: bool,
}

struct EditTimeline {
    id: TimelineId,
    use_project: bool,
    format: Format,
    offline_ref: Option<MediaId>,
    was: (bool, Format, Option<MediaId>),
}

#[derive(Default)]
pub(super) struct TimelinesUi {
    new: Option<NewTimeline>,
    settings: Option<EditTimeline>,
    rename: Option<(TimelineId, String)>,
    delete: Option<TimelineId>,
}

impl TimelinesUi {
    pub(super) fn start_rename(&mut self, id: TimelineId, name: String) {
        self.rename = Some((id, name));
    }
}

fn length_frames(p: &Project, id: TimelineId) -> i64 {
    p.timeline_contents()
        .find(|(t, _)| t.id == id)
        .map_or(0, |(_, s)| s.end())
}

fn length(p: &Project, id: TimelineId) -> String {
    let Some((t, s)) = p.timeline_contents().find(|(t, _)| t.id == id) else {
        return String::new();
    };
    let f = t.format(&p.settings);
    let frames = s.end();
    format_timecode(frames, f.fps, 0, f.counts_drop_frame())
}

fn name_of(p: &Project, id: TimelineId) -> Option<String> {
    let t = p.timelines.iter().find(|t| t.id == id)?;
    Some(t.name.clone())
}

pub(crate) fn timeline_title(p: &Project) -> String {
    p.open_compound()
        .map(|c| c.name.clone())
        .or_else(|| p.open_id().and_then(|id| name_of(p, id)))
        .unwrap_or_else(|| "No Timeline".into())
}

impl Workspace {
    pub(crate) fn open_new_timeline(&mut self, sheet_id: &SheetId) {
        self.open_new_timeline_with(sheet_id, Vec::new());
    }

    pub(super) fn open_new_timeline_with(
        &mut self,
        sheet_id: &SheetId,
        clips: Vec<TimelineSource>,
    ) {
        let Some(p) = self.project() else { return };
        let own = TimelineSettings::of(&p.settings);
        self.pool.timelines.new = Some(NewTimeline {
            name: p.next_timeline_name(),
            bin: self.snap.pool.bin.clone(),
            video: 1,
            audio: 1,
            use_project: true,
            format: Format::of_timeline(p, sheet_id, own, None),
            clips,
            use_marks: true,
        });
    }

    pub(super) fn selected_timeline_sources(
        &self,
        clicked: Option<Clicked>,
    ) -> Vec<TimelineSource> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        let in_selection = match clicked {
            Some(Clicked::Timeline(id)) => self.pool.bins.selected_timelines.contains(&id),
            Some(Clicked::Compound(id)) => self.pool.bins.selected_compounds.contains(&id),
            Some(Clicked::Media(id)) => self.snap.selection.media.contains(&id),
            None => true,
        };
        if !in_selection && let Some(c) = clicked {
            return vec![c.source()];
        }
        let needle = self.pool.search.to_lowercase();
        let bin = self.snap.pool.bin.as_str();
        let mut out = Vec::new();
        for t in p.timelines.iter().filter(|t| match needle.is_empty() {
            true => t.bin == bin,
            false => t.name.to_lowercase().contains(&needle),
        }) {
            if self.pool.bins.selected_timelines.contains(&t.id) {
                out.push(Clicked::Timeline(t.id).source());
            }
        }
        for k in p.pool_compounds().filter(|k| match needle.is_empty() {
            true => k.bin == bin,
            false => k.name.to_lowercase().contains(&needle),
        }) {
            if self.pool.bins.selected_compounds.contains(&k.id) {
                out.push(Clicked::Compound(k.id).source());
            }
        }
        for id in self.snap.pool.media(p) {
            let Some(m) = p.media(id) else {
                continue;
            };
            let shown = match needle.is_empty() {
                true => m.bin == bin,
                false => m.name.to_lowercase().contains(&needle),
            };
            if shown
                && m.subtitles.is_none()
                && !m.is_font()
                && m.matte.is_none()
                && self.snap.selection.media.contains(&m.id)
            {
                out.push(Clicked::Media(m.id).source());
            }
        }
        if out.is_empty()
            && let Some(c) = clicked
        {
            out.push(c.source());
        }
        out
    }

    pub(super) fn open_timeline_settings(&mut self, id: TimelineId) {
        let Some(p) = self.project() else { return };
        let Some(t) = p.timelines.iter().find(|t| t.id == id) else {
            return;
        };
        let own = t.format(&p.settings);
        let sheet_id = &SheetId::Timeline(id);
        let format = Format::of_timeline(p, sheet_id, own, Some(t.sheet.start_tc));
        let use_project = t.own.is_none();
        let offline_ref = t.offline_ref.as_ref().map(|r| r.media);
        self.pool.timelines.settings = Some(EditTimeline {
            id,
            use_project,
            format: format.clone(),
            offline_ref,
            was: (use_project, format, offline_ref),
        });
    }

    pub(super) fn timeline_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, id: TimelineId) {
        let Some(name) = self.project().and_then(|p| name_of(p, id)) else {
            return;
        };
        if ui.button("Open").clicked() {
            self.open_timeline_from_ui(id);
            ui.close();
        }
        if ui.button("Load Timeline to Source Viewer").clicked() {
            self.send_request(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                timeline: Some(TimelineRef::Id(id)),
                ..ViewerLoad::default()
            })));
            ui.close();
        }
        if ui.button("Open in Timeline with Source Viewer").clicked() {
            self.open_timeline_with_source_viewer(id);
            ui.close();
        }
        if ui.button("Create Timeline Using Selected Clips…").clicked() {
            let clips = self.selected_timeline_sources(Some(Clicked::Timeline(id)));
            self.open_new_timeline_with(sheet_id, clips);
            ui.close();
        }
        let marked = self.project().is_some_and(|p| {
            p.timeline_contents()
                .find(|(t, _)| t.id == id)
                .is_some_and(|(_, s)| !s.marks.is_empty())
        });
        if ui
            .add_enabled(marked, egui::Button::new("Clear In and Out"))
            .clicked()
        {
            self.send_request(Request::Media(MediaCommand::MediaMarksClear {
                media: None,
                compound: None,
                timeline: Some(TimelineRef::Id(id)),
                part: None,
            }));
            ui.close();
        }
        self.link_offline_menu_for(ui, id);
        if ui.button("Duplicate Timeline").clicked() {
            self.send_request(Request::Timeline(TimelineCommand::TimelineDuplicate {
                timeline: Some(TimelineRef::Id(id)),
            }));
            ui.close();
        }
        if ui.button("Rename…").clicked() {
            self.pool.timelines.rename = Some((id, name));
            ui.close();
        }
        if ui.button("Timeline Settings…").clicked() {
            self.open_timeline_settings(id);
            ui.close();
        }
        ui.separator();
        if ui.button("Delete Timeline…").clicked() {
            self.pool.timelines.delete = Some(id);
            ui.close();
        }
    }

    pub(super) fn pooled_timelines(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        bin: &str,
    ) -> bool {
        let needle = self.pool.search.to_lowercase();
        let shown: Vec<(TimelineId, String)> = (p.timelines.iter())
            .filter(|t| match needle.is_empty() {
                true => t.bin == bin,
                false => t.name.to_lowercase().contains(&needle),
            })
            .map(|t| (t.id, t.name.clone()))
            .collect();
        if shown.is_empty() {
            return false;
        }
        let open = p.open_id();
        let highlighted = self.timeline.stacked().highlighted_timeline;
        let stacked = self.stacked_active();
        let active_tab = self.timeline.stacked().active_timeline();
        if self.snap.pool.view == PoolMode::Filmstrip {
            for (id, name) in shown {
                let on = open == Some(id)
                    && p.compound_path.is_empty()
                    && (!stacked || active_tab == Some(id));
                let lit = highlighted == Some(id);
                self.timeline_filmstrip(ui, p, sheet_id, id, &name, on, lit);
            }
            ui.separator();
            return true;
        }
        ui.horizontal_wrapped(|ui| {
            for (id, name) in shown {
                let on = open == Some(id)
                    && p.compound_path.is_empty()
                    && (!stacked || active_tab == Some(id));
                let lit = highlighted == Some(id);
                let picked = self.pool.bins.selected_timelines.contains(&id);
                let text = format!(
                    "{}  {name}  {}",
                    egui_phosphor::regular::FILM_STRIP,
                    length(p, id)
                );
                let label = if lit {
                    RichText::new(text)
                        .color(crate::timeline::stacked::ACTIVE_ORANGE)
                        .strong()
                } else {
                    RichText::new(text)
                };
                let r = ui
                    .selectable_label(on || lit || picked, label)
                    .interact(Sense::click_and_drag());
                if r.clicked() {
                    if lit {
                        self.timeline.unhighlight();
                    }
                    self.pool.click_pool_timeline(ui, id);
                }
                if r.double_clicked() && !on {
                    self.timeline.unhighlight();
                    self.open_timeline_from_ui(id);
                }
                if r.drag_started()
                    && let Some(press) = r.ctx.input(|i| i.pointer.press_origin())
                {
                    let len = lookup::nested::placeable(p, id)
                        .unwrap_or_else(|_| length_frames(p, id).max(1));
                    self.timeline
                        .start_compound_drag((id, true), &name, len, press);
                }
                r.context_menu(|ui| self.timeline_menu(sheet_id, ui, id));
            }
        });
        ui.separator();
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn timeline_filmstrip(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        id: TimelineId,
        name: &str,
        on: bool,
        lit: bool,
    ) {
        let Some((tl, sheet)) = p.timeline_contents().find(|(t, _)| t.id == id) else {
            return;
        };
        let fmt = tl.format(&p.settings);
        let frames = sheet.end();
        let size = vec2(ui.available_width(), STRIP_BODY + STRIP_HEADER);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let header = Rect::from_min_size(rect.min, vec2(rect.width(), STRIP_HEADER - 2.0));
        let film = Rect::from_min_max(Pos2::new(rect.left(), header.bottom() + 2.0), rect.max);
        let hovered_frame = resp.hover_pos().filter(|_| frames > 0).map(|pos| {
            let frac = ((pos.x - film.left()) / film.width().max(1.0)).clamp(0.0, 1.0);
            ((frac as f64) * frames as f64)
                .floor()
                .clamp(0.0, (frames - 1).max(0) as f64) as i64
        });
        if let Some(f) = hovered_frame {
            self.pool.hover = Some(PoolHover::Timeline(id, f));
        }
        let painter = ui.painter_at(rect);
        let c = theme::colors();
        let font = egui::FontId::proportional(12.0);
        let tc = match hovered_frame {
            Some(f) => format_timecode(f, fmt.fps, 0, fmt.counts_drop_frame()),
            None => format_timecode(frames, fmt.fps, 0, fmt.counts_drop_frame()),
        };
        let time_g = painter.layout_no_wrap(tc, font.clone(), c.text_dim);
        let title = format!("{}  {name}", egui_phosphor::regular::FILM_STRIP);
        let name_color = match lit {
            true => crate::timeline::stacked::ACTIVE_ORANGE,
            false => c.text,
        };
        let name_g = painter.layout_no_wrap(title, font, name_color);
        let y = header.center().y;
        painter.galley(
            Pos2::new(header.left() + 4.0, y - name_g.size().y / 2.0),
            name_g,
            name_color,
        );
        painter.galley(
            Pos2::new(
                header.right() - time_g.size().x - 4.0,
                y - time_g.size().y / 2.0,
            ),
            time_g,
            c.text_dim,
        );
        painter.rect_filled(film, CornerRadius::same(3), c.track);
        if frames > 0 {
            let x = |f: i64| film.left() + film.width() * (f as f32 / frames as f32);
            let mid = film.center().y;
            for t in sheet.tracks {
                let (top, bot, fill) = match t.kind {
                    TrackKind::Video => (film.top() + 4.0, mid - 2.0, c.clip),
                    TrackKind::Audio => (mid + 2.0, film.bottom() - 6.0, c.audio),
                };
                for clip in &t.clips {
                    let a = x(clip.start);
                    let b = x(clip.end()).max(a + 1.0);
                    painter.rect_filled(
                        Rect::from_min_max(Pos2::new(a, top), Pos2::new(b, bot)),
                        CornerRadius::same(1),
                        fill.gamma_multiply(0.75),
                    );
                }
            }
            if !sheet.marks.is_empty() {
                let a = x(sheet.marks.mark_in.unwrap_or(0).clamp(0, frames));
                let b = x(sheet.marks.mark_out.unwrap_or(frames).clamp(0, frames));
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(a, film.bottom() - 4.0),
                        Pos2::new(b, film.bottom()),
                    ),
                    CornerRadius::ZERO,
                    Color32::WHITE,
                );
            }
            if let Some(f) = hovered_frame {
                painter.line_segment(
                    [Pos2::new(x(f), film.top()), Pos2::new(x(f), film.bottom())],
                    Stroke::new(1.0, c.playhead),
                );
            }
        }
        let picked = self.pool.bins.selected_timelines.contains(&id);
        if on || lit || picked {
            let color = match lit {
                true => crate::timeline::stacked::ACTIVE_ORANGE,
                false => c.accent,
            };
            painter.rect_stroke(
                film,
                CornerRadius::same(3),
                Stroke::new(1.5, color),
                StrokeKind::Inside,
            );
        }
        if resp.clicked() {
            if lit {
                self.timeline.unhighlight();
            }
            self.pool.click_pool_timeline(ui, id);
        }
        if resp.double_clicked() && !on {
            self.timeline.unhighlight();
            self.open_timeline_from_ui(id);
        }
        if resp.drag_started()
            && let Some(press) = resp.ctx.input(|i| i.pointer.press_origin())
        {
            let len = lookup::nested::placeable(p, id).unwrap_or_else(|_| frames.max(1));
            self.timeline
                .start_compound_drag((id, true), name, len, press);
        }
        resp.context_menu(|ui| self.timeline_menu(sheet_id, ui, id));
    }

    pub(crate) fn timeline_selection(&mut self, ui: &mut egui::Ui, lit: bool) -> egui::Response {
        let shown = |text: String| match lit {
            true => RichText::new(text).strong().color(theme::colors().accent),
            false => RichText::new(text).strong(),
        };
        let Some(p) = self.project() else {
            return ui.label(shown("Timeline".into()));
        };
        let open = p.open_id();
        let recent: Vec<(TimelineId, String)> = (p.recent.iter())
            .take(lookup::timelines::RECENT_SHOWN)
            .filter_map(|&id| Some((id, name_of(p, id)?)))
            .collect();
        let title = timeline_title(p);
        let stacked = self.stacked_active();
        let active_tab = self.timeline.stacked().active_timeline();
        let compound_empty = p.compound_path.is_empty();
        ui.menu_button(shown(title), |ui| {
            for (id, name) in recent {
                let on = open == Some(id) && compound_empty && (!stacked || active_tab == Some(id));
                if ui.selectable_label(on, name).clicked() {
                    if !on {
                        self.open_timeline_from_ui(id);
                    }
                    ui.close();
                }
            }
        })
        .response
    }

    pub(crate) fn timeline_windows(&mut self, ctx: &egui::Context) {
        self.new_timeline_window(ctx);
        self.timeline_settings_window(ctx);
        self.rename_timeline_window(ctx);
        self.delete_timeline_window(ctx);
    }

    fn new_timeline_window(&mut self, ctx: &egui::Context) {
        let Some(mut n) = self.pool.timelines.new.take() else {
            return;
        };
        let (mut open, mut create, mut cancel) = (true, false, false);
        dialog::window(ctx, "New Timeline", &mut open, |ui| {
            n.format.edit_start(ui);
            dialog::form(ui, "new-timeline", |ui| {
                dialog::row(ui, "Timeline Name", |ui| {
                    ui.text_edit_singleline(&mut n.name);
                });
                dialog::row(ui, "Video Tracks", |ui| {
                    ui.add(Number::new(&mut n.video).range(1..=VIDEO_TRACKS));
                });
                dialog::row(ui, "Audio Tracks", |ui| {
                    ui.add(Number::new(&mut n.audio).range(0..=AUDIO_TRACKS));
                });
            });
            if !n.clips.is_empty() {
                ui.checkbox(&mut n.use_marks, "Use Selected Mark In/Out");
            }
            ui.checkbox(&mut n.use_project, "Use Project Settings");
            ui.add_enabled_ui(!n.use_project, |ui| {
                n.format.edit(ui);
                n.format.edit_scaling(ui);
                n.format.edit_colors(ui);
            });
            let ok = n.format.start().is_some()
                && !n.name.trim().is_empty()
                && (n.use_project || n.format.fps().is_some());
            dialog::footer(ui, |ui| {
                create = dialog::main_button(ui, "Create", ok);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if create {
            let mut new = TimelineNew {
                name: Some(n.name.trim().to_string()),
                bin: Some(n.bin),
                start_tc: n.format.start().and_then(|s| TimeSpec::parse(s).ok()),
                video_tracks: Some(n.video),
                audio_tracks: Some(n.audio),
                ..TimelineNew::default()
            };
            if !n.clips.is_empty() {
                new.clips = Some(n.clips);
                new.use_marks = Some(n.use_marks);
            }
            if !n.use_project {
                new.own = n
                    .format
                    .own()
                    .and_then(|v| serde_json::from_value::<TimelineFormat>(v).ok());
            }
            self.send_request(Request::Timeline(TimelineCommand::TimelineNew(new)));
        } else if open && !cancel {
            self.pool.timelines.new = Some(n);
        }
    }

    fn timeline_settings_window(&mut self, ctx: &egui::Context) {
        let Some(mut e) = self.pool.timelines.settings.take() else {
            return;
        };
        let Some(p) = self.project() else { return };
        let Some(name) = name_of(p, e.id) else {
            return;
        };
        let (mut open, mut apply, mut cancel) = (true, None, false);
        dialog::window(ctx, "Timeline Settings", &mut open, |ui| {
            ui.label(RichText::new(&name).strong());
            e.format.edit_start(ui);
            if ui
                .checkbox(&mut e.use_project, "Use Project Settings")
                .changed()
            {
                let project = TimelineSettings::of(&p.settings);
                let sheet_id = &SheetId::Timeline(e.id);
                e.format = Format::of_timeline(p, sheet_id, project, None).with_start_of(&e.format);
            }
            ui.add_enabled_ui(!e.use_project, |ui| {
                e.format.edit(ui);
                e.format.edit_scaling(ui);
                e.format.edit_colors(ui);
            });
            let choices: Vec<(MediaId, String)> =
                crate::viewer::offline_ref::eligible_offline_media(p)
                    .into_iter()
                    .map(|m| (m.id, m.name.clone()))
                    .collect();
            let selected = e
                .offline_ref
                .and_then(|id| choices.iter().find(|(cid, _)| *cid == id))
                .map_or("None", |(_, n)| n.as_str());
            dialog::form(ui, "timeline-offline-ref", |ui| {
                dialog::row(ui, "Offline Reference", |ui| {
                    egui::ComboBox::from_id_salt("timeline-settings-offline-ref")
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut e.offline_ref, None, "None");
                            for (id, label) in &choices {
                                ui.selectable_value(&mut e.offline_ref, Some(*id), label);
                            }
                        });
                });
            });
            let changes = changes(&e);
            let ok = e.format.start().is_some() && e.format.fps().is_some() && changes.is_some();
            dialog::footer(ui, |ui| {
                if dialog::main_button(ui, "Apply", ok) {
                    apply = changes;
                }
                cancel = ui.button("Cancel").clicked();
            });
        });
        if let Some(changes) = apply {
            self.send_request(Request::Timeline(TimelineCommand::TimelineSet(changes)));
        } else if open && !cancel {
            self.pool.timelines.settings = Some(e);
        }
    }

    fn rename_timeline_window(&mut self, ctx: &egui::Context) {
        let Some((id, mut name)) = self.pool.timelines.rename.take() else {
            return;
        };
        let (mut open, mut done, mut cancel) = (true, false, false);
        dialog::window(ctx, "Rename Timeline", &mut open, |ui| {
            dialog::form(ui, "rename-timeline", |ui| {
                dialog::row(ui, "Timeline Name", |ui| {
                    let r = ui.text_edit_singleline(&mut name);
                    done = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
            });
            dialog::footer(ui, |ui| {
                done |= dialog::main_button(ui, "Rename", !name.trim().is_empty());
                cancel = ui.button("Cancel").clicked();
            });
        });
        if done && !name.trim().is_empty() {
            self.send_request(Request::Timeline(TimelineCommand::TimelineRename {
                timeline: TimelineRef::Id(id),
                name: name.trim().to_string(),
            }));
        } else if open && !cancel {
            self.pool.timelines.rename = Some((id, name));
        }
    }

    fn delete_timeline_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.pool.timelines.delete.take() else {
            return;
        };
        let Some(name) = self.project().and_then(|p| name_of(p, id)) else {
            return;
        };
        let (mut open, mut delete, mut cancel) = (true, false, false);
        dialog::window(ctx, "Delete Timeline", &mut open, |ui| {
            ui.label(format!("Delete {name}?"));
            dialog::footer(ui, |ui| {
                delete = dialog::main_button(ui, "Delete", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if delete {
            self.send_request(Request::Timeline(TimelineCommand::TimelineDelete {
                timeline: OneOrMany::One(TimelineRef::Id(id)),
            }));
        } else if open && !cancel {
            self.pool.timelines.delete = Some(id);
        }
    }
}

fn changes(e: &EditTimeline) -> Option<TimelineSet> {
    let mut set = TimelineSet {
        timeline: Some(TimelineRef::Id(e.id)),
        ..TimelineSet::default()
    };
    let mut changed = false;
    let (was_project, was, was_offline) = &e.was;
    if !e.format.same_start(was)
        && let Some(start) = e.format.start().and_then(|s| TimeSpec::parse(s).ok())
    {
        set.start_tc = Some(start);
        changed = true;
    }
    if e.use_project != *was_project {
        set.use_project = Some(e.use_project);
        changed = true;
    }
    if !e.use_project
        && let Ok(own) = serde_json::from_value::<TimelineFormat>(e.format.own_changes(was))
        && own != TimelineFormat::default()
    {
        set.own = Some(own);
        changed = true;
    }
    if e.offline_ref != *was_offline {
        set.offline_ref = Some(e.offline_ref);
        changed = true;
    }
    changed.then_some(set)
}

impl crate::pool::PoolUi {
    fn click_pool_timeline(&mut self, ui: &egui::Ui, id: TimelineId) {
        if ui.input(|i| i.modifiers.command) {
            if let Some(i) = self.bins.selected_timelines.iter().position(|&x| x == id) {
                self.bins.selected_timelines.remove(i);
            } else {
                self.bins.selected_timelines.push(id);
            }
        } else {
            self.bins.selected_compounds.clear();
            self.bins.selected_timelines = vec![id];
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bridge;
    use serde_json::json;
    use vidcut_project::Project;
    use vidcut_project::model::Settings;
    use vidcut_project::time::Rational;

    #[test]
    fn media_pool_timeline_length_includes_trailing_subtitle_cues() {
        let mut p = Project::new(Settings {
            fps: Rational::new(24, 1).unwrap(),
            ..Settings::default()
        });
        let t1 = p.new_timeline("Timeline 1".into(), String::new());
        let id1 = t1.id;
        p.add_timeline(t1);
        bridge::given(
            &mut p,
            json!([
                { "method": "subtitles.add", "params": { "text": "Hidden", "at": "168f", "end": "240f" } },
            ]),
        );
        p.subtitles_mut(&p.open_sheet()).unwrap()[0].shown = false;
        let t2 = p.new_timeline("Timeline 2".into(), String::new());
        let id2 = t2.id;
        p.add_timeline(t2);
        bridge::given(
            &mut p,
            json!([
                { "method": "subtitles.add", "params": { "text": "Shown", "at": "48f", "end": "120f" } },
            ]),
        );
        assert_eq!(super::length(&p, id1), "00:00:10:00");
        assert_eq!(super::length(&p, id2), "00:00:05:00");
    }
}
