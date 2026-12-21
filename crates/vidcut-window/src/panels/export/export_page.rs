use std::path::{Path, PathBuf};
use vidcut_project::model::SheetId;

use eframe::egui::{self, RichText};
use egui_phosphor::regular::PENCIL_SIMPLE;
use vidcut_commands::{
    ExportCommand, JobId, OneOrMany, PresetsSave, ProjectCommand, ProjectOpen, Request,
    TimelineCommand, TimelineRef, TimelineSet, ViewerMode, ViewerSet, WindowCommand,
};
use vidcut_project::model::{
    ClipFilter, RenderJob, RenderJobId, RenderRange, RenderStatus, SubtitleTrackRef, TimelineId,
    TrackKind,
};
use vidcut_project::time::{Keyword, RangeEnd, TimeSpec};

use super::{
    Ask, Picked, PresetTransfer, Render, SavePreset, Tab, Update, audio_tab, file_tab, more_tab,
    plan_and_command, subtitle_settings, video_tab,
};
use crate::bridge::JobInfo;
use crate::controls::dialog::escape_cancels;
use crate::controls::theme::dim;
use crate::controls::theme::{self, Deco};
use crate::frame::workspace::{BOTTOM_SHARE, Workspace};
use vidcut_project::lookup;

impl Workspace {
    pub(crate) fn hold_timeline_viewer(&mut self) {
        if self.snap.viewer != ViewerMode::Timeline {
            self.export.viewer_before = Some(self.snap.viewer);
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                mode: Some(ViewerMode::Timeline),
                ..Default::default()
            })));
        }
    }

    pub(crate) fn free_viewer(&mut self) {
        if let Some(mode) = self.export.viewer_before.take() {
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                mode: Some(mode),
                ..Default::default()
            })));
        }
    }

    pub(crate) fn export_page_ui(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.export.render.is_none() {
            self.want_render_settings(&ctx);
        } else if let Some(id) = self.export.edit_wanted.take() {
            self.try_edit(id);
        }
        let panel = theme::colors().panel;
        let rs_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::left("render-settings"),
                "render-settings",
                false,
                420.0,
            )
            .min_size(320.0)
            .frame(theme::card(panel));
        let rs_rect = rs_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| {
                    self.render_settings_panel(sheet_id, ui)
                })
            })
            .response
            .rect;
        self.pages.panel_note(ui, "render-settings", false, rs_rect);
        let frame = theme::card(panel);
        let spacing = ctx.global_style().spacing.clone();
        let chrome =
            frame.total_margin().sum().y + spacing.interact_size.y + spacing.item_spacing.y;
        let wanted = self.timeline_wanted().unwrap_or(300.0) + chrome;
        let least = self
            .timeline_least(sheet_id, &spacing)
            .map_or(140.0, |h| h + chrome);
        let room = ui.available_rect_before_wrap().height();
        let bottom = (ctx.content_rect().height() * BOTTOM_SHARE).min(room);
        let tl_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::bottom("export-timeline"),
                "export-timeline",
                true,
                wanted.min(bottom).max(least),
            )
            .min_size(least)
            .frame(frame);
        let tl_rect = tl_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.timeline_panel(sheet_id, ui))
            })
            .response
            .rect;
        self.pages.panel_note(ui, "export-timeline", true, tl_rect);
        if !self.export.hide_clips {
            egui::Panel::bottom("export-clips")
                .resizable(false)
                .exact_size(super::thumbnail_timeline::CLIPS_HEIGHT)
                .frame(theme::card(panel))
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.thumbnail_timeline(sheet_id, ui))
                });
        }
        let rq_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::right("render-queue"),
                "render-queue",
                false,
                320.0,
            )
            .min_size(240.0)
            .frame(theme::card(panel));
        let rq_rect = rq_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.render_queue_panel(sheet_id, ui))
            })
            .response
            .rect;
        self.pages.panel_note(ui, "render-queue", false, rq_rect);
        egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel_dark))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.viewer_panel(sheet_id, ui))
            });
        self.settle_picture_wheel(sheet_id, &ctx);
    }

    pub(crate) fn render_mode(&self) -> RenderRange {
        (self.project().and_then(|p| p.timeline())).map_or(RenderRange::Entire, |t| t.render)
    }

    pub(crate) fn render_whole(&self) -> bool {
        self.render_mode() == RenderRange::Entire
    }

    fn clip_filter(&self) -> Option<ClipFilter> {
        let t = self.project().and_then(|p| p.timeline())?;
        (!t.clip_filter.is_all()).then(|| t.clip_filter.clone())
    }

    pub(crate) fn render_span(&self, sheet_id: &SheetId) -> (i64, i64) {
        let Some(p) = self.project() else {
            return (0, 0);
        };
        let end = p.end(sheet_id);
        if self.render_whole() {
            return (0, end);
        }
        (
            p.marks(sheet_id).mark_in.unwrap_or(0),
            p.marks(sheet_id).mark_out.unwrap_or(end),
        )
    }

    fn render_range_spec(&self, sheet_id: &SheetId) -> String {
        let marks = self
            .project()
            .map(|p| p.marks(sheet_id).clone())
            .unwrap_or_default();
        let whole = self.render_whole();
        let from = match marks.mark_in {
            Some(_) if !whole => "in",
            _ => "start",
        };
        let to = match marks.mark_out {
            Some(_) if !whole => "out",
            _ => "end",
        };
        format!("{from}..{to}")
    }

    pub(crate) fn export_mark(&self, is_in: bool) {
        let frame = self.snap.timeline.position;
        let per_clip = self.export.render.as_ref().is_some_and(|d| d.per_clip);
        let (mark_in, value) = match (per_clip, is_in) {
            (false, true) => (true, frame),
            (false, false) => (false, frame + 1),
            (true, _) => {
                let Some((a, b)) = self.clip_under(frame) else {
                    return;
                };
                if is_in { (true, a) } else { (false, b) }
            }
        };
        self.mark_in_out_frame(mark_in, value);
    }

    fn clip_under(&self, frame: i64) -> Option<(i64, i64)> {
        let p = self.project()?;
        let video = (p.tracks(&p.open_sheet()).iter().rev()).filter(|t| t.kind == TrackKind::Video);
        let audio = (p.tracks(&p.open_sheet()).iter()).filter(|t| t.kind == TrackKind::Audio);
        video.chain(audio).find_map(|t| {
            (t.clips.under(frame).filter(|c| !c.is_block())).map(|c| (c.start, c.end()))
        })
    }

    pub(crate) fn mark_in_out_frame(&self, is_in: bool, value: i64) {
        let mark = Some(TimeSpec::Frames(value));
        self.set_marks_request(TimelineCommand::MarksSet {
            part: None,
            mark_in: if is_in { mark.clone() } else { None },
            out: if is_in { None } else { mark },
            duration: None,
        });
    }

    pub(crate) fn set_marks_request(&self, marks: TimelineCommand) {
        if self.render_mode() == RenderRange::InOut {
            self.send_request(Request::Timeline(marks));
            return;
        }
        self.send_requests(
            vec![
                Request::Timeline(marks),
                Request::Timeline(TimelineCommand::TimelineSet(TimelineSet {
                    render: Some(RenderRange::InOut),
                    ..Default::default()
                })),
            ],
            None,
        );
    }

    pub(crate) fn export_clear_marks(&self, sheet_id: &SheetId) {
        let Some(p) = self.project() else { return };
        if self.render_whole()
            && p.marks(sheet_id).mark_in.is_none()
            && p.marks(sheet_id).mark_out.is_none()
        {
            return;
        }
        self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
            TimelineSet {
                render: Some(RenderRange::Entire),
                ..Default::default()
            },
        )));
    }

    pub(crate) fn render_range_menu(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let text = |r: RenderRange| match r {
            RenderRange::Entire => "Entire Timeline",
            RenderRange::InOut => "In/Out Range",
            RenderRange::Filtered => "All Filtered Clips",
        };
        let now = self.render_mode();
        let items = match self.clip_filter().is_some() {
            true => [RenderRange::InOut, RenderRange::Filtered],
            false => [RenderRange::Entire, RenderRange::InOut],
        };
        let mut picked = None;
        let response = ui
            .horizontal(|ui| {
                ui.label(dim("Render"));
                egui::ComboBox::from_id_salt("export-render-range")
                    .selected_text(text(now))
                    .show_ui(ui, |ui| {
                        for r in items {
                            let again = r == RenderRange::Filtered;
                            let clicked = ui.selectable_label(now == r, text(r)).clicked();
                            if clicked && (now != r || again) {
                                picked = Some(r);
                            }
                        }
                    });
            })
            .response;
        if let Some(r) = picked {
            self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
                TimelineSet {
                    render: Some(r),
                    ..Default::default()
                },
            )));
            if r == RenderRange::Filtered
                && let Some(d) = self.export.render.as_mut()
            {
                d.per_clip = true;
            }
        }
        response
    }

    pub(crate) fn render_range_row(&self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let (a, b) = self.render_span(sheet_id);
        ui.horizontal(|ui| {
            ui.label(dim("IN"));
            ui.monospace(self.tc(a));
            ui.add_space(12.0);
            ui.label(dim("OUT"));
            ui.monospace(self.tc((b - 1).max(a)));
            ui.add_space(12.0);
            ui.label(dim("DURATION"));
            ui.monospace(self.src_tc((b - a).max(0)));
        });
    }

    fn render_settings_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(mut d) = self.export.render.take() else {
            ui.label(RichText::new("Render Settings").strong());
            ui.separator();
            crate::controls::dialog::note(ui, "Loading presets…");
            return;
        };
        d.range = self.render_range_spec(sheet_id);
        d.filter = self.clip_filter();
        let (span_a, span_b) = self.render_span(sheet_id);
        d.timeline = self
            .project()
            .map(|p| {
                p.open_compound()
                    .map(|k| k.name.clone())
                    .or_else(|| p.timeline().map(|t| t.name.clone()))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        d.sample_source = self.project().and_then(|p| {
            p.tracks(sheet_id)
                .iter()
                .flat_map(|t| t.clips.within(span_a, span_b))
                .filter(|c| !c.is_block())
                .find_map(|c| p.clip_media(&c).map(|m| m.path.clone()))
                .or_else(|| p.media.iter().next().map(|m| m.path.clone()))
        });
        d.output_tab = d.output_tab.min(d.more.len());
        if self.queue_rendering() {
            ui.disable();
        }
        let focus_name = std::mem::take(&mut self.export.focus_name);
        if let Some(p) = &d.picking
            && let Some(choice) = p.take()
        {
            d.picking = None;
            if let Some(path) = choice {
                d.folder = path.display().to_string();
            }
        }
        let presets = self.export.presets.clone();
        let active_preset = presets.iter().find(|p| p.name == d.preset);
        let title = active_preset.map_or(d.preset.clone(), |p| p.title.clone());
        let user = active_preset.is_some_and(|p| p.user);
        let can_update = user && d.changed();
        ui.horizontal(|ui| {
            ui.add(
                egui::Label::new(RichText::new(format!("Render Settings - {title}")).strong())
                    .truncate(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("⋯", |ui| {
                    if ui.button("Save As New Preset…").clicked() {
                        d.save = Some(SavePreset::default());
                        ui.close();
                    }
                    if ui
                        .add_enabled(can_update, egui::Button::new("Update Current Preset"))
                        .clicked()
                    {
                        let (desc, quick) = active_preset
                            .map(|p| (p.description.clone(), p.quick_export))
                            .unwrap_or_default();
                        let mut save = PresetsSave::new(&d.preset);
                        save.title = Some(title.clone());
                        save.description = Some(desc);
                        save.quick_export = quick;
                        save.settings = Some(d.settings.clone());
                        save.overwrite = true;
                        d.preset_io = Some(PresetTransfer::Updating(Ask::send_request(
                            &self.live,
                            &ctx,
                            Request::Project(ProjectCommand::PresetsSave(save)),
                        )));
                        ui.close();
                    }
                    if ui.button("Import Preset…").clicked() {
                        let (dialogs, folder) = (self.desk.pickers.clone(), self.export_folder());
                        d.preset_io = Some(PresetTransfer::PickImport(Picked::ask(
                            &ctx,
                            dialogs.pick_file("Import Preset", &folder, &["toml"]),
                        )));
                        ui.close();
                    }
                    if ui.button("Export Preset…").clicked() {
                        let (dialogs, folder) = (self.desk.pickers.clone(), self.export_folder());
                        let file = format!("{}.toml", d.preset);
                        let name = d.preset.clone();
                        d.preset_io = Some(PresetTransfer::PickExport(
                            Picked::ask(
                                &ctx,
                                dialogs.save_file("Export Preset", &folder, &file, &["toml"]),
                            ),
                            name,
                        ));
                        ui.close();
                    }
                    if ui
                        .add_enabled(user, egui::Button::new("Delete Preset"))
                        .clicked()
                    {
                        self.send_request(Request::Project(ProjectCommand::PresetsDelete {
                            name: d.preset.clone(),
                        }));
                        self.refresh_presets(&ctx);
                        ui.close();
                    }
                    ui.separator();
                    let video = !d.settings.container.audio_only();
                    let create = egui::Button::new("Create Additional Video Output");
                    if ui.add_enabled(video, create).clicked() {
                        d.add_output();
                        ui.close();
                    }
                });
            });
        });
        ui.separator();
        let ready = self.plan_ready(&d);
        let busy = self.export.busy();
        let editing = self.export.editing;
        let estimated = self.estimated_file_size(&d, (span_a, span_b));
        let faststart = matches!(d.settings.container.muxer(), "mp4" | "mov" | "ipod");
        let disk_check = self
            .export
            .free_bytes_at(Path::new(&d.folder))
            .map(|free| super::preflight_disk(estimated, free, faststart));
        let proxy_warning = d.settings.video.as_ref().is_some_and(|v| v.use_proxy_media);
        let mut add = false;
        let mut update = false;
        let mut cancel = false;
        egui::Panel::bottom("render-settings-footer")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if let Some(e) = &d.error {
                    crate::controls::dialog::warn(ui, e.clone());
                }
                if proxy_warning {
                    ui.label(RichText::new("Using Proxy Media").color(ui.visuals().warn_fg_color));
                }
                if let Some(super::DiskCheck::Low { needed, free }) = disk_check {
                    ui.label(
                        RichText::new(format!(
                            "Low Disk Space: Need {}, {} Free",
                            vidcut_project::export::format_file_size(needed),
                            vidcut_project::export::format_file_size(free),
                        ))
                        .color(ui.visuals().warn_fg_color),
                    );
                }
                ui.horizontal(|ui| {
                    ui.label(dim("Estimated File Size"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(vidcut_project::export::format_file_size(estimated));
                    });
                });
                crate::controls::dialog::footer(ui, |ui| {
                    match editing.is_some() {
                        true => {
                            add = ui
                                .add_enabled(ready, egui::Button::new("Add New Job"))
                                .clicked();
                            update = crate::controls::dialog::main_button(ui, "Update Job", ready);
                            cancel = ui.button("Cancel").clicked();
                        }
                        false => {
                            add = crate::controls::dialog::main_button(
                                ui,
                                "Add to Render Queue",
                                ready,
                            )
                        }
                    }
                    match &d.plan_result {
                        _ if ready || busy => {}
                        Some(Err(_)) => {
                            crate::controls::dialog::why(ui, "These settings can't render")
                        }
                        _ => crate::controls::dialog::why(ui, "Checking the settings…"),
                    }
                });
            });
        let project = self.snap.project.as_ref().map(|p| p.path.clone());
        let size = self
            .project()
            .map_or((1920, 1080), |p| (p.width(), p.height()));
        let audio = self.project().map_or_else(
            || (48_000, vec![vidcut_project::model::Bus::first()]),
            |p| (p.settings.sample_rate, p.buses().into_owned()),
        );
        let subtitle_sheet = self
            .export
            .editing
            .and_then(|id| self.project()?.queue.iter().find(|j| j.id == id))
            .filter(|j| {
                self.project()
                    .is_some_and(|p| p.timelines.iter().any(|t| t.id == j.timeline))
            })
            .map(|j| SheetId::Timeline(j.timeline));
        let subtitle_sheet = subtitle_sheet.as_ref().unwrap_or(sheet_id);
        let has_nested_subtitles = self
            .project()
            .is_some_and(|p| !lookup::nested::nested_subtitles(p, subtitle_sheet).is_empty());
        let tracks: Vec<(SubtitleTrackRef, String, bool)> =
            self.project().map_or_else(Vec::new, |p| {
                (p.subtitles(subtitle_sheet).iter().enumerate())
                    .map(|(at, t)| (SubtitleTrackRef::Id(t.id), t.display_name(at), t.shown))
                    .collect()
            });
        let can = self.export.encodable.clone();
        let mut browse = false;
        let mut single_asked = false;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.save_preset_form(ui, &ctx, &mut d);
                crate::controls::dialog::form(ui, "render-settings-form", |ui| {
                    crate::controls::dialog::row(ui, "Preset", |ui| {
                        let shown = match d.changed() {
                            true => format!("{title} (changed)"),
                            false => title.clone(),
                        };
                        egui::ComboBox::from_id_salt("export-preset")
                            .selected_text(shown)
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for p in &presets {
                                    let mark = match (p.unavailable.is_some(), p.user) {
                                        (true, _) => " (not available here)",
                                        (false, true) => " (yours)",
                                        (false, false) => "",
                                    };
                                    let video = d.more.is_empty() || p.settings.video.is_some();
                                    let r = ui
                                        .add_enabled_ui(p.unavailable.is_none() && video, |ui| {
                                            ui.selectable_label(
                                                p.name == d.preset,
                                                format!("{}{mark}", p.title),
                                            )
                                        })
                                        .inner;
                                    if r.clicked() {
                                        d.use_preset(&p.on(size));
                                    }
                                }
                            });
                    });
                    crate::controls::dialog::row(ui, "File Name", |ui| {
                        match (d.per_clip, d.source_names, d.timeline_name) {
                            (true, true, _) => {
                                ui.weak("Source Name");
                            }
                            (true, false, _) => {
                                let edit = egui::TextEdit::singleline(&mut d.template);
                                let field = ui.add(edit.desired_width(220.0));
                                if focus_name {
                                    field.request_focus();
                                }
                            }
                            (false, _, true) => {
                                ui.weak("Timeline Name");
                            }
                            (false, _, false) => {
                                let edit = egui::TextEdit::singleline(&mut d.name);
                                let field = ui.add(edit.desired_width(220.0));
                                if focus_name {
                                    field.request_focus();
                                }
                            }
                        }
                    });
                    if d.per_clip && !d.source_names {
                        crate::controls::dialog::row(ui, "", |ui| {
                            crate::controls::dialog::why(
                                ui,
                                "{source}, {index}, {index:03}, {name}, {clip}, {media}",
                            )
                        });
                    }
                    crate::controls::dialog::row(ui, "Location", |ui| {
                        ui.add(egui::TextEdit::singleline(&mut d.folder).desired_width(220.0));
                        if ui
                            .add_enabled(d.picking.is_none(), egui::Button::new("Browse"))
                            .clicked()
                        {
                            browse = true;
                        }
                    });
                    if !d.more.is_empty() {
                        crate::controls::dialog::row(ui, "Output", |ui| {
                            crate::controls::dialog::switch(ui, |ui| {
                                for i in 0..=d.more.len() {
                                    ui.selectable_value(&mut d.output_tab, i, (i + 1).to_string());
                                }
                            })
                        });
                    }
                    if d.output_tab == 0 {
                        crate::controls::dialog::row(ui, "Render", |ui| {
                            crate::controls::dialog::switch(ui, |ui| {
                                let single = ui.selectable_label(!d.per_clip, "Single Clip");
                                if single.clicked() && d.per_clip {
                                    match d.filter.is_some() {
                                        true => single_asked = true,
                                        false => d.per_clip = false,
                                    }
                                }
                                ui.selectable_value(&mut d.per_clip, true, "Individual Clips");
                            })
                        });
                    }
                });
                ui.add_space(6.0);
                if d.output_tab > 0 {
                    more_tab(ui, &mut d, &can);
                } else {
                    ui.horizontal(|ui| {
                        crate::controls::dialog::switch(ui, |ui| {
                            ui.selectable_value(&mut d.tab, Tab::Video, "Video");
                            ui.selectable_value(&mut d.tab, Tab::Audio, "Audio");
                            ui.selectable_value(&mut d.tab, Tab::File, "File");
                        })
                    });
                    ui.add_space(6.0);
                    match d.tab {
                        Tab::Video => {
                            let fps = self.project().map_or(24.0, |p| p.fps().as_f64());
                            video_tab(ui, &mut d, &can, size, fps);
                            subtitle_settings(ui, &mut d, &tracks, has_nested_subtitles);
                        }
                        Tab::Audio => audio_tab(ui, &mut d, &can, (audio.0, &audio.1)),
                        Tab::File => file_tab(ui, &mut d),
                    }
                }
                ui.separator();
                plan_and_command(ui, &mut d, project.as_deref());
            });
        if browse {
            let (dialogs, folder) = (self.desk.pickers.clone(), self.export_folder());
            d.picking = Some(Picked::ask(
                &ctx,
                dialogs.pick_folder("Render Location", &folder),
            ));
        }
        if single_asked {
            self.export.filter_prompt = Some(FilterPrompt::SingleClip);
        }
        self.filter_prompts(&ctx, &mut d);
        self.preset_transfer(&ctx, &mut d, size);
        self.refresh_plan(&ctx, &mut d);
        if add {
            self.start_render(sheet_id, &ctx, &mut d, None);
        }
        if update && let Some(job) = editing {
            self.start_render(sheet_id, &ctx, &mut d, Some(Update { job, next: None }));
        }
        if cancel {
            self.export.editing = None;
            self.export.leave_edit = None;
        }
        self.export.render = Some(d);
    }

    fn estimated_file_size(&self, d: &Render, (a, b): (i64, i64)) -> u64 {
        if d.per_clip
            && d.filter.is_some()
            && self
                .export
                .strip
                .as_ref()
                .is_some_and(super::thumbnail_timeline::Strip::is_empty)
        {
            return 0;
        }
        if let Some(bytes) = plan_estimated_bytes(self.plan_fresh(d), d.plan_result.as_ref()) {
            return bytes;
        }
        let frames = (b - a).max(0);
        if frames == 0 {
            return 0;
        }
        let Some(p) = self.project() else {
            return 0;
        };
        let mut total = estimate_settings_bytes(p, &d.settings, frames);
        for m in &d.more {
            let ms = m.settings(&d.settings);
            total = total.saturating_add(estimate_settings_bytes(p, &ms, frames));
        }
        total
    }

    pub(crate) fn edit_job(&mut self, id: RenderJobId) -> Result<(), String> {
        let Some(p) = self.project() else {
            return Err("Open a project first".into());
        };
        let Some(mut job) = p.queue.iter().find(|j| j.id == id).cloned() else {
            return Err(format!("no render job {id}"));
        };
        if self.queue_rendering() {
            return Err(RENDERING.into());
        }
        let opened = p.open_id() == Some(job.timeline);
        let source = lookup::render::source(p, &job).map_err(|e| e.message)?;
        let name = (job.export.preset.as_deref())
            .unwrap_or(vidcut_settings::presets::usual_preset(&job.export))
            .to_string();
        let Some(preset) = self.export.presets.iter().find(|p| p.name == name) else {
            return Err(format!("no preset {name}"));
        };
        let subs = source.subtitles(&source.open_sheet());
        if let Some(list) = job.export.subtitles.as_mut() {
            for r in list {
                if let SubtitleTrackRef::Slot(slot) = r
                    && let Some(t) = subs.get(slot.index())
                {
                    *r = SubtitleTrackRef::Id(t.id);
                }
            }
        }
        let shown = subs
            .iter()
            .find(|t| t.shown)
            .map(|t| SubtitleTrackRef::Id(t.id));
        let Some(d) = self.export.render.as_mut() else {
            return Err("The render settings are not ready yet".into());
        };
        d.load_job(
            &preset.on((source.width(), source.height())),
            &job.export,
            shown,
        )?;
        let end = source.end(&source.open_sheet());
        let (a, b) = match &job.export.range {
            Some(r) => match (&r.start, &r.end) {
                (TimeSpec::Frames(a), RangeEnd::At(TimeSpec::Frames(b))) => (*a, *b),
                _ => (0, end),
            },
            None => (0, end),
        };
        let mut commands = Vec::new();
        if !opened {
            commands.push(Request::Timeline(TimelineCommand::TimelineOpen {
                timeline: TimelineRef::Id(job.timeline),
            }));
        }
        let entire = (source.timeline()).is_none_or(|t| t.render == RenderRange::Entire);
        let marks = source.marks(&source.open_sheet());
        if a == 0 && b == end {
            if !entire || marks.mark_in.is_some() || marks.mark_out.is_some() {
                commands.push(Request::Timeline(TimelineCommand::TimelineSet(
                    TimelineSet {
                        render: Some(RenderRange::Entire),
                        ..Default::default()
                    },
                )));
            }
        } else {
            if marks.mark_in != Some(a) || marks.mark_out != Some(b) {
                commands.push(Request::Timeline(TimelineCommand::MarksSet {
                    part: None,
                    mark_in: Some(TimeSpec::Frames(a)),
                    out: Some(TimeSpec::Frames(b)),
                    duration: None,
                }));
            }
            if entire {
                commands.push(Request::Timeline(TimelineCommand::TimelineSet(
                    TimelineSet {
                        render: Some(RenderRange::InOut),
                        ..Default::default()
                    },
                )));
            }
        }
        if !commands.is_empty() {
            self.send_requests(commands, None);
        }
        self.export.editing = Some(job.id);
        self.export.selected = vec![job.id];
        Ok(())
    }

    fn job_renders(&self, id: RenderJobId) -> bool {
        (self.snap.jobs.iter()).any(|k| k.render == Some(id) && k.unfinished())
    }

    fn try_edit(&mut self, id: RenderJobId) {
        if let Err(e) = self.edit_job(id)
            && let Some(d) = &mut self.export.render
        {
            d.error = Some(e);
        }
    }

    fn pencil(&mut self, job: RenderJobId) {
        match self.export.editing {
            None => self.try_edit(job),
            Some(now) if now == job => self.export.focus_name = true,
            Some(_) => {
                self.export.leave_edit = Some(LeaveEdit { next: job });
            }
        }
    }

    pub(crate) fn set_edit_job(&mut self, job: Option<RenderJobId>) -> Result<(), String> {
        self.export.leave_edit = None;
        self.export.edit_wanted = None;
        let Some(id) = job else {
            self.export.editing = None;
            return Ok(());
        };
        if self.export.render.is_some() {
            return self.edit_job(id);
        }
        let Some(p) = self.project() else {
            return Err("Open a project first".into());
        };
        if !p.queue.iter().any(|j| j.id == id) {
            return Err(format!("no render job {id}"));
        }
        if self.queue_rendering() {
            return Err(RENDERING.into());
        }
        self.export.edit_wanted = Some(id);
        Ok(())
    }

    fn filter_prompts(&mut self, ctx: &egui::Context, d: &mut super::Render) {
        let key =
            (self.project().and_then(|p| p.timeline())).map(|t| (t.id, t.clip_filter.clone()));
        if self.export.filter_prompt.is_none()
            && !d.per_clip
            && d.filter.is_some()
            && self.export.filter_asked != key
            && !self.queue_rendering()
        {
            self.export.filter_prompt = Some(FilterPrompt::Apply);
        }
        let Some(prompt) = self.export.filter_prompt else {
            return;
        };
        let answer = match prompt {
            FilterPrompt::Apply => ask_apply_filter(ctx),
            FilterPrompt::SingleClip => ask_clear_filter(ctx),
        };
        let Some(yes) = answer else {
            return;
        };
        self.export.filter_prompt = None;
        match (prompt, yes) {
            (FilterPrompt::Apply, true) => d.per_clip = true,
            (FilterPrompt::Apply, false) => self.export.filter_asked = key,
            (FilterPrompt::SingleClip, true) => {
                self.export.filter_asked = key;
                d.per_clip = false;
            }
            (FilterPrompt::SingleClip, false) => {}
        }
    }

    fn leave_edit_prompt(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(leave) = self.export.leave_edit.take() else {
            return;
        };
        let Some(job) = self.export.editing else {
            return;
        };
        let queue = self
            .project()
            .map(|p| p.queue.as_slice())
            .unwrap_or_default();
        let name = (queue.iter().enumerate())
            .find(|(_, j)| j.id == job)
            .map_or_else(|| job.to_string(), |(i, j)| job_name(i, j));
        match ask_update_job(ctx, &name) {
            None => self.export.leave_edit = Some(leave),
            Some(SaveJob::Cancel) => {}
            Some(SaveJob::Discard) => {
                self.export.editing = None;
                self.try_edit(leave.next);
            }
            Some(SaveJob::Update) => {
                if let Some(mut d) = self.export.render.take() {
                    let update = Update {
                        job,
                        next: Some(leave.next),
                    };
                    self.start_render(sheet_id, ctx, &mut d, Some(update));
                    self.export.render = Some(d);
                }
            }
        }
    }

    pub(crate) fn select_queue_jobs(&mut self, jobs: Vec<RenderJobId>) -> Result<(), String> {
        let queue = self.project().map(|p| p.queue.clone()).unwrap_or_default();
        if let Some(j) = jobs.iter().find(|j| !queue.iter().any(|q| q.id == **j)) {
            return Err(format!("no render job {j}"));
        }
        self.export.selected = jobs;
        Ok(())
    }

    pub(crate) fn own_render_job(&self, j: &crate::bridge::JobInfo) -> bool {
        j.render.is_some() && j.for_project(self.snap.project.as_ref().map(|p| p.path.as_path()))
    }

    pub(crate) fn can_rewind_job(&self, j: &crate::bridge::JobInfo) -> bool {
        j.rewindable
            && matches!(
                j.state,
                crate::bridge::JobState::Running | crate::bridge::JobState::Paused
            )
            && j.for_project(self.snap.project.as_ref().map(|p| p.path.as_path()))
            && self.project().is_some_and(|p| {
                p.compound_path.is_empty() && j.timeline.is_some() && j.timeline == p.open_id()
            })
    }

    pub(crate) fn queue_rendering(&self) -> bool {
        self.snap
            .jobs
            .iter()
            .any(|j| self.own_render_job(j) && j.unfinished())
    }

    fn render_queue_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let queue = self.project().map(|p| p.queue.clone()).unwrap_or_default();
        self.export
            .selected
            .retain(|id| queue.iter().any(|j| j.id == *id));
        let gone = |id: RenderJobId| !queue.iter().any(|j| j.id == id) || self.job_renders(id);
        if self.export.editing.is_some_and(gone) {
            self.export.editing = None;
            self.export.leave_edit = None;
        }
        let rendering = self.queue_rendering();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Render Queue").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("⋯", |ui| {
                    if ui
                        .checkbox(&mut self.export.show_all_projects, "Show All Projects")
                        .changed()
                    {
                        self.refresh_render_queue(&ctx);
                    }
                    if ui.button("Refresh").clicked() {
                        self.refresh_render_queue(&ctx);
                        ui.close();
                    }
                    ui.checkbox(&mut self.export.job_details, "Show Job Details");
                    ui.checkbox(
                        &mut self.export.review_before_upload,
                        "Review Before Upload",
                    );
                    ui.separator();
                    if ui.button("Clear Rendered").clicked() {
                        self.send_request(Request::Export(ExportCommand::RenderClear {
                            all: false,
                        }));
                        ui.close();
                    }
                    if ui
                        .add_enabled(!rendering, egui::Button::new("Clear All"))
                        .clicked()
                    {
                        self.send_request(Request::Export(ExportCommand::RenderClear {
                            all: true,
                        }));
                        ui.close();
                    }
                });
            });
        });
        ui.separator();
        let mut render = false;
        let mut stop = false;
        let active_job = self
            .snap
            .jobs
            .iter()
            .rev()
            .find(|j| {
                self.own_render_job(j)
                    && matches!(
                        j.state,
                        crate::bridge::JobState::Running | crate::bridge::JobState::Paused
                    )
            })
            .or_else(|| {
                self.snap
                    .jobs
                    .iter()
                    .rev()
                    .find(|j| self.own_render_job(j) && j.unfinished())
            })
            .cloned();
        let queue_low_disk = if active_job.is_none()
            && let Some(p) = self.project().cloned()
        {
            let mut by_dir: Vec<(PathBuf, u64, u64)> = Vec::new();
            let mut add_dir = |dir: PathBuf, bytes: u64, fast: bool| {
                let fast_bytes = if fast { bytes } else { 0 };
                if let Some(entry) = by_dir.iter_mut().find(|(d, _, _)| d == &dir) {
                    entry.1 = entry.1.saturating_add(bytes);
                    entry.2 = entry.2.max(fast_bytes);
                } else {
                    by_dir.push((dir, bytes, fast_bytes));
                }
            };
            for qj in &queue {
                if matches!(qj.status, Some(RenderStatus::Completed { .. })) {
                    continue;
                }
                let src = lookup::render::source(&p, qj).ok();
                let tp = src.as_ref().unwrap_or(&p);
                let name = qj
                    .export
                    .preset
                    .as_deref()
                    .unwrap_or(vidcut_settings::presets::usual_preset(&qj.export));
                let preset = self
                    .export
                    .presets
                    .iter()
                    .find(|pr| pr.name == name)
                    .map(|pr| pr.on((tp.width(), tp.height())).settings);
                let Some(settings) = qj.export.settings.clone().or(preset) else {
                    continue;
                };
                let frames = match &qj.export.range {
                    Some(r) => tp
                        .time_context(&tp.open_sheet(), None)
                        .range(r)
                        .map_or(0, |(a, b)| (b - a).max(0)),
                    None => tp.contents(&tp.open_sheet()).end(),
                };
                let base_dir = qj
                    .export
                    .output
                    .parent()
                    .filter(|d| !d.as_os_str().is_empty())
                    .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
                let bytes = estimate_settings_bytes(tp, &settings, frames);
                let fast = matches!(settings.container.muxer(), "mp4" | "mov" | "ipod");
                add_dir(base_dir.clone(), bytes, fast);
                for more in &qj.export.more_outputs {
                    let asked = more.settings(&settings);
                    let m_bytes = estimate_settings_bytes(tp, &asked, frames);
                    let m_fast = matches!(asked.container.muxer(), "mp4" | "mov" | "ipod");
                    let m_dir = match more.folder() {
                        Some(f) => base_dir.join(f),
                        None => base_dir.clone(),
                    };
                    add_dir(m_dir, m_bytes, m_fast);
                }
            }
            by_dir
                .into_iter()
                .find_map(|(dir, raw_sum, max_faststart)| {
                    self.export.free_bytes_at(&dir).and_then(|free| {
                        match super::preflight_queue_disk(raw_sum, max_faststart, free) {
                            super::DiskCheck::Low { needed, free } => Some((needed, free)),
                            super::DiskCheck::Ok => None,
                        }
                    })
                })
        } else {
            None
        };
        let mut pause_resume: Option<ExportCommand> = None;
        let mut rewind_id: Option<JobId> = None;
        egui::Panel::bottom("render-queue-footer")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if let Some(QueueStep::Error(e)) = &self.export.queue {
                    crate::controls::dialog::warn(ui, e.clone());
                }
                if let Some((needed, free)) = queue_low_disk {
                    ui.label(
                        RichText::new(format!(
                            "Low Disk Space: Need {}, {} Free",
                            vidcut_project::export::format_file_size(needed),
                            vidcut_project::export::format_file_size(free),
                        ))
                        .color(ui.visuals().warn_fg_color),
                    );
                }
                match self.queue_progress() {
                    Some((k, n, share)) => {
                        let paused = active_job
                            .as_ref()
                            .is_some_and(|j| j.state == crate::bridge::JobState::Paused);
                        ui.label(dim(if paused {
                            "Rendering Paused"
                        } else {
                            "Rendering in Progress"
                        }));
                        ui.label(dim(format!("{k} of {n}")));
                        ui.add(egui::ProgressBar::new(share).show_percentage());
                        crate::controls::dialog::footer(ui, |ui| {
                            if let Some(j) = &active_job {
                                match j.state {
                                    crate::bridge::JobState::Running
                                        if ui.button("Pause").clicked() =>
                                    {
                                        pause_resume = Some(ExportCommand::JobsPause { job: j.id });
                                    }
                                    crate::bridge::JobState::Paused
                                        if ui.button("Resume").clicked() =>
                                    {
                                        pause_resume =
                                            Some(ExportCommand::JobsResume { job: j.id });
                                    }
                                    _ => {}
                                }
                                if ui
                                    .add_enabled(
                                        self.can_rewind_job(j),
                                        egui::Button::new("Rewind"),
                                    )
                                    .clicked()
                                {
                                    rewind_id = Some(j.id);
                                }
                            }
                            stop = ui.button("Stop").clicked();
                        });
                    }
                    None => crate::controls::dialog::footer(ui, |ui| {
                        let n = self.export.selected.len();
                        let label = match n == 0 || n == queue.len() {
                            true => "Render All".to_string(),
                            false => format!("Render {n}"),
                        };
                        let busy = matches!(self.export.queue, Some(QueueStep::Checking { .. }));
                        render = crate::controls::dialog::main_button(
                            ui,
                            &label,
                            !queue.is_empty() && !rendering && !busy,
                        );
                    }),
                }
            });
        if let Some(cmd) = pause_resume {
            self.send_request(Request::Export(cmd));
        }
        if let Some(id) = rewind_id {
            self.send_request(Request::Export(ExportCommand::JobsRewind {
                job: id,
                to: TimeSpec::Keyword(Keyword::Playhead),
            }));
        }
        let has_others = self.export.show_all_projects && !self.export.other_queues.is_empty();
        if queue.is_empty() && !has_others {
            ui.centered_and_justified(|ui| ui.label(dim("No jobs in queue")));
        } else {
            self.queue_rows(ui, &queue);
        }
        if stop {
            for j in self.snap.jobs.iter().filter(|j| self.own_render_job(j)) {
                if j.unfinished() {
                    self.send_request(Request::Export(ExportCommand::JobsCancel { job: j.id }));
                }
            }
        }
        if render {
            let jobs = match self.export.selected.is_empty() {
                true => None,
                false => Some(self.export.selected.clone()),
            };
            let completed = queue.iter().any(|j| {
                jobs.as_ref().is_none_or(|ids| ids.contains(&j.id))
                    && matches!(j.status, Some(RenderStatus::Completed { .. }))
            });
            self.export.queue = match completed {
                true => Some(QueueStep::ReRender { jobs }),
                false => Some(self.check_queue(&ctx, jobs, None)),
            };
        }
        self.queue_prompts(&ctx);
        self.leave_edit_prompt(sheet_id, &ctx);
        if self.export.duplicate_paths && ask_duplicate_paths(&ctx) {
            self.export.duplicate_paths = false;
        }
    }

    fn queue_progress(&self) -> Option<(usize, usize, f32)> {
        let share = |j: &JobInfo| j.progress.clamp(0.0, 1.0) as f32;
        if let Some(QueueStep::Rendering { started }) = &self.export.queue {
            let jobs: Vec<&JobInfo> = (started.iter())
                .filter_map(|id| self.snap.jobs.iter().find(|j| &j.id == id))
                .collect();
            if let Some(at) = jobs.iter().position(|j| j.unfinished()) {
                return Some((at + 1, jobs.len(), share(jobs[at])));
            }
        }
        let left: Vec<&JobInfo> = (self.snap.jobs.iter())
            .filter(|j| self.own_render_job(j) && j.unfinished())
            .collect();
        let first = left.first()?;
        Some((1, left.len(), share(first)))
    }

    fn queue_rows(&mut self, ui: &mut egui::Ui, queue: &[RenderJob]) {
        let project = self.project_stem();
        let names: Vec<(TimelineId, String)> = self.project().map_or_else(Vec::new, |p| {
            (p.timelines.iter())
                .map(|t| (t.id, t.name.clone()))
                .collect()
        });
        let colors = theme::colors();
        let editing = self.export.editing;
        let rendering = self.queue_rendering();
        let mut picked: Option<(usize, egui::Modifiers)> = None;
        let mut moved: Option<(RenderJobId, usize)> = None;
        let mut menu: Option<(RenderJobId, QueueAction)> = None;
        let mut renamed: Option<(RenderJobId, String)> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, j) in queue.iter().enumerate() {
                    let selected = self.export.selected.contains(&j.id);
                    let fill = match selected {
                        true => colors.selection,
                        false => egui::Color32::TRANSPARENT,
                    };
                    let live = (self.snap.jobs.iter())
                        .rev()
                        .find(|k| {
                            self.own_render_job(k) && k.render == Some(j.id) && k.unfinished()
                        })
                        .cloned();
                    let place = egui::UiBuilder::new()
                        .id_salt(("render-job", &j.id))
                        .sense(egui::Sense::click());
                    let row = ui.scope_builder(place, |ui| {
                        egui::Frame::group(ui.style()).fill(fill).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let handle = ui.add(
                                    egui::Label::new(dim("⠿"))
                                        .sense(egui::Sense::drag())
                                        .selectable(false),
                                );
                                handle.dnd_set_drag_payload(j.id);
                                let name = job_name(i, j);
                                match &mut self.export.renaming {
                                    Some(edit) if edit.job == j.id => {
                                        let field = ui.add(
                                            egui::TextEdit::singleline(&mut edit.text)
                                                .desired_width(160.0),
                                        );
                                        if edit.fresh {
                                            field.request_focus();
                                            edit.fresh = false;
                                        }
                                        if field.lost_focus() {
                                            let keep =
                                                !ui.input(|x| x.key_pressed(egui::Key::Escape));
                                            let text = edit.text.trim().to_string();
                                            if keep && !text.is_empty() && text != name {
                                                renamed = Some((j.id, text));
                                            }
                                            self.export.renaming = None;
                                        }
                                    }
                                    _ => {
                                        let label = ui.add(
                                            egui::Label::new(RichText::new(&name).strong())
                                                .sense(egui::Sense::click())
                                                .selectable(false),
                                        );
                                        if label.double_clicked() {
                                            self.export.renaming = Some(Renaming {
                                                job: j.id,
                                                text: name.clone(),
                                                fresh: true,
                                            });
                                        } else if label.clicked() {
                                            picked = Some((i, ui.input(|x| x.modifiers)));
                                        }
                                    }
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add_enabled(live.is_none(), egui::Button::new("✕"))
                                            .clicked()
                                        {
                                            menu = Some((j.id, QueueAction::Remove));
                                        }
                                        let edited = editing == Some(j.id);
                                        let pencil =
                                            egui::Button::selectable(edited, PENCIL_SIMPLE);
                                        if ui.add_enabled(!rendering, pencil).clicked() {
                                            menu = Some((j.id, QueueAction::Edit));
                                        }
                                    },
                                );
                            });
                            let timeline = (names.iter())
                                .find(|(id, _)| *id == j.timeline)
                                .map_or_else(|| j.timeline.to_string(), |(_, n)| n.clone());
                            ui.add(
                                egui::Label::new(dim(format!("{project} | {timeline}"))).truncate(),
                            );
                            ui.add(
                                egui::Label::new(dim(j.export.output.display().to_string()))
                                    .truncate(),
                            );
                            if self.export.job_details {
                                for line in self.job_details(j) {
                                    ui.label(dim(line));
                                }
                            }
                            match (&live, &j.status) {
                                (Some(k), _) => {
                                    let can_rewind = self.can_rewind_job(k);
                                    super::job_view(ui, k, can_rewind, &self.live, |request| {
                                        self.send_request(request)
                                    });
                                }
                                (None, Some(RenderStatus::Completed { seconds })) => {
                                    ui.label(
                                        RichText::new(format!("Completed in {}", hms(*seconds)))
                                            .color(colors.ok),
                                    );
                                    if self.export.pending_review.iter().any(|r| r.job == j.id) {
                                        ui.label(
                                            RichText::new("Ready for Review")
                                                .color(ui.visuals().warn_fg_color),
                                        );
                                    }
                                }
                                (None, Some(RenderStatus::Cancelled)) => {
                                    ui.label(RichText::new("Job Cancelled").color(colors.error));
                                }
                                (None, Some(RenderStatus::Failed { error })) => {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("Failed: {error}"))
                                                .color(colors.error),
                                        )
                                        .wrap(),
                                    );
                                }
                                (None, None) => {}
                            }
                        });
                    });
                    let r = row.response;
                    if r.clicked() {
                        picked = Some((i, ui.input(|x| x.modifiers)));
                    }
                    if let Some(from) = r.dnd_release_payload::<RenderJobId>() {
                        moved = Some((*from, i + 1));
                    }
                    r.context_menu(|ui| {
                        if ui.button("Reveal in Media Storage").clicked() {
                            menu = Some((j.id, QueueAction::Reveal));
                            ui.close();
                        }
                        if ui.button("Open File Location").clicked() {
                            menu = Some((j.id, QueueAction::Show));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Clear Render Status").clicked() {
                            menu = Some((j.id, QueueAction::ClearStatus));
                            ui.close();
                        }
                    });
                }
                let mut open_project: Option<std::path::PathBuf> = None;
                let mut other_reveal: Option<(std::path::PathBuf, bool)> = None;
                let mut other_show: Option<(std::path::PathBuf, bool)> = None;
                if self.export.show_all_projects {
                    let others = self.export.other_queues.clone();
                    for other in &others {
                        for (oi, j) in other.jobs.iter().enumerate() {
                            let place = egui::UiBuilder::new()
                                .id_salt(("render-job-other", &other.project, &j.id))
                                .sense(egui::Sense::click());
                            let row = ui.scope_builder(place, |ui| {
                                egui::Frame::group(ui.style()).show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(job_name(oi, j)).strong());
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.small_button("Open Project").clicked() {
                                                    open_project = Some(other.project.clone());
                                                }
                                            },
                                        );
                                    });
                                    let tl = other
                                        .timelines
                                        .get(&j.timeline)
                                        .map_or_else(|| j.timeline.to_string(), String::clone);
                                    ui.add(
                                        egui::Label::new(dim(format!("{} | {tl}", other.name)))
                                            .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(dim(j
                                            .export
                                            .output
                                            .display()
                                            .to_string()))
                                        .truncate(),
                                    );
                                    match &j.status {
                                        Some(RenderStatus::Completed { seconds }) => {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Completed in {}",
                                                    hms(*seconds)
                                                ))
                                                .color(colors.ok),
                                            );
                                        }
                                        Some(RenderStatus::Cancelled) => {
                                            ui.label(
                                                RichText::new("Job Cancelled").color(colors.error),
                                            );
                                        }
                                        Some(RenderStatus::Failed { error }) => {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!("Failed: {error}"))
                                                        .color(colors.error),
                                                )
                                                .wrap(),
                                            );
                                        }
                                        None => {}
                                    }
                                });
                            });
                            row.response.context_menu(|ui| {
                                if ui.button("Reveal in Media Storage").clicked() {
                                    other_reveal = Some(super::foreign_job_target(other, j));
                                    ui.close();
                                }
                                if ui.button("Open File Location").clicked() {
                                    other_show = Some(super::foreign_job_target(other, j));
                                    ui.close();
                                }
                            });
                        }
                    }
                }
                let rest = ui.allocate_response(ui.available_size(), egui::Sense::click());
                if rest.clicked() {
                    self.export.selected.clear();
                }
                if let Some(path) = open_project {
                    self.send_request(Request::Project(ProjectCommand::ProjectOpen(
                        ProjectOpen::new(path),
                    )));
                }
                if let Some((path, is_dir)) = other_reveal {
                    self.reveal_target(&path, is_dir);
                }
                if let Some((path, is_dir)) = other_show {
                    super::show_location(&self.live, &path, is_dir);
                }
            });
        if let Some((i, keys)) = picked {
            self.export.pick_queue_job(queue, i, keys);
        }
        if let Some((job, to)) = moved {
            self.send_request(Request::Export(ExportCommand::RenderMove { job, to }));
        }
        if let Some((job, name)) = renamed {
            self.send_request(Request::Export(ExportCommand::RenderRename { job, name }));
        }
        match menu {
            Some((job, QueueAction::Remove)) => {
                self.send_request(Request::Export(ExportCommand::RenderRemove {
                    jobs: OneOrMany::Many(vec![job]),
                }))
            }
            Some((job, QueueAction::Edit)) => self.pencil(job),
            Some((job, QueueAction::Reveal)) => {
                if let Some(j) = queue.iter().find(|j| j.id == job) {
                    let (path, is_dir) = self.queue_job_target(j);
                    self.reveal_target(&path, is_dir);
                }
            }
            Some((job, QueueAction::Show)) => {
                if let Some(j) = queue.iter().find(|j| j.id == job) {
                    let (path, is_dir) = self.queue_job_target(j);
                    super::show_location(&self.live, &path, is_dir);
                }
            }
            Some((job, QueueAction::ClearStatus)) => {
                let jobs = match self.export.selected.contains(&job) {
                    true => self.export.selected.clone(),
                    false => vec![job],
                };
                self.send_request(Request::Export(ExportCommand::RenderClearStatus {
                    jobs: Some(OneOrMany::Many(jobs)),
                }));
            }
            None => {}
        }
    }

    fn job_details(&self, j: &RenderJob) -> Vec<String> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        let t = p.timelines.iter().find(|t| t.id == j.timeline);
        let f = t.map_or_else(
            || vidcut_project::model::TimelineSettings::of(&p.settings),
            |t| t.format(&p.settings),
        );
        let name = (j.export.preset.as_deref())
            .unwrap_or(vidcut_settings::presets::usual_preset(&j.export));
        let preset = (self.export.presets.iter())
            .find(|p| p.name == name)
            .map(|p| p.on((f.width, f.height)).settings);
        let Some(mut settings) = j.export.settings.clone().or(preset) else {
            return Vec::new();
        };
        if vidcut_project::export::apply_overrides(&mut settings, &j.export.set).is_err() {
            return Vec::new();
        }
        if j.export.audio_only {
            settings.video = None;
        }
        let video = match &settings.video {
            Some(v) => format!(
                "{}x{}, {}, {}",
                v.width.unwrap_or(f.width),
                v.height.unwrap_or(f.height),
                v.codec.title(),
                fps_text(f.fps.num(), f.fps.den())
            ),
            None => "No video".to_string(),
        };
        let length = match &j.export.range {
            Some(r) => match (&r.start, &r.end) {
                (TimeSpec::Frames(a), RangeEnd::At(TimeSpec::Frames(b))) => b - a,
                _ => 0,
            },
            None => 0,
        };
        let buses = (t.and_then(|t| t.buses.clone()))
            .unwrap_or_else(|| vec![vidcut_project::model::Bus::first()]);
        let channels = |o: &vidcut_project::export::OutputTrack| {
            let bus = vidcut_project::model::Bus::position(&buses, o.bus).map(|i| &buses[i]);
            let all = bus.map_or(0, |b| b.format.channels());
            o.channels.map_or(all, usize::from).to_string()
        };
        let audio = match &settings.audio {
            Some(a) => format!(
                "Audio {}, {} {} Hz",
                a.tracks()
                    .iter()
                    .map(channels)
                    .collect::<Vec<_>>()
                    .join(" + "),
                super::name(&a.codec),
                a.rate(p.settings.sample_rate)
            ),
            None => "Audio 0".to_string(),
        };
        vec![
            video,
            format!(
                "{audio}, {}",
                vidcut_project::time::format_timecode(length, f.fps, 0, f.counts_drop_frame())
            ),
        ]
    }

    fn check_queue(
        &self,
        ctx: &egui::Context,
        jobs: Option<Vec<RenderJobId>>,
        again: Option<bool>,
    ) -> QueueStep {
        let ask = Ask::send_request_dry(
            &self.live,
            ctx,
            Request::Export(ExportCommand::RenderStart {
                jobs: jobs.clone().map(OneOrMany::Many),
                again,
                replace: false,
            }),
        );
        QueueStep::Checking { jobs, again, ask }
    }

    fn start_queue(
        &self,
        ctx: &egui::Context,
        jobs: Option<Vec<RenderJobId>>,
        again: Option<bool>,
        replace: bool,
    ) -> QueueStep {
        QueueStep::Starting(Ask::send_request(
            &self.live,
            ctx,
            Request::Export(ExportCommand::RenderStart {
                jobs: jobs.map(OneOrMany::Many),
                again,
                replace,
            }),
        ))
    }

    fn queue_prompts(&mut self, ctx: &egui::Context) {
        let Some(step) = self.export.queue.take() else {
            return;
        };
        self.export.queue = match step {
            QueueStep::ReRender { jobs } => match ask_rerender(ctx) {
                Some(again) => Some(self.check_queue(ctx, jobs, Some(again))),
                None if escaped(ctx) => {
                    focus_reset(ctx, "render-again-focus");
                    None
                }
                None => Some(QueueStep::ReRender { jobs }),
            },
            QueueStep::Checking { jobs, again, ask } => match ask.take() {
                None => Some(QueueStep::Checking { jobs, again, ask }),
                Some(Err(e)) => Some(QueueStep::Error(e.message)),
                Some(Ok(r)) => {
                    let existing: Vec<String> = match &r.result {
                        vidcut_commands::Answer::Export(
                            vidcut_commands::ExportAnswer::RenderStart(
                                vidcut_commands::RenderStartAnswer::DryRun { existing, .. },
                            ),
                        ) => existing
                            .iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect(),
                        _ => Vec::new(),
                    };
                    match existing.is_empty() {
                        true => Some(self.start_queue(ctx, jobs, again, false)),
                        false => Some(QueueStep::Replace {
                            jobs,
                            again,
                            existing,
                        }),
                    }
                }
            },
            QueueStep::Replace {
                jobs,
                again,
                existing,
            } => match ask_replace(ctx, &existing) {
                Some(true) => Some(self.start_queue(ctx, jobs, again, true)),
                Some(false) => None,
                None => Some(QueueStep::Replace {
                    jobs,
                    again,
                    existing,
                }),
            },
            QueueStep::Starting(ask) => match ask.take() {
                None => Some(QueueStep::Starting(ask)),
                Some(Err(e)) => Some(QueueStep::Error(e.message)),
                Some(Ok(r)) => {
                    if let Some(d) = &mut self.export.render {
                        d.output_tab = 0;
                    }
                    Some(QueueStep::Rendering {
                        started: match &r.result {
                            vidcut_commands::Answer::Export(
                                vidcut_commands::ExportAnswer::RenderStart(
                                    vidcut_commands::RenderStartAnswer::Started { started, .. },
                                ),
                            ) => started.iter().map(|s| s.id).collect(),
                            _ => Vec::new(),
                        },
                    })
                }
            },
            QueueStep::Rendering { started } => Some(QueueStep::Rendering { started }),
            QueueStep::Error(e) => Some(QueueStep::Error(e)),
        };
    }
}

pub(crate) struct Renaming {
    job: RenderJobId,
    text: String,
    fresh: bool,
}

pub(crate) enum QueueStep {
    ReRender {
        jobs: Option<Vec<RenderJobId>>,
    },
    Checking {
        jobs: Option<Vec<RenderJobId>>,
        again: Option<bool>,
        ask: Ask,
    },
    Replace {
        jobs: Option<Vec<RenderJobId>>,
        again: Option<bool>,
        existing: Vec<String>,
    },
    Starting(Ask),
    Rendering {
        started: Vec<JobId>,
    },
    Error(String),
}

enum QueueAction {
    Remove,
    Edit,
    Reveal,
    Show,
    ClearStatus,
}

const RENDERING: &str = "Jobs render now; stop the render first";

fn job_name(i: usize, j: &RenderJob) -> String {
    j.name.clone().unwrap_or_else(|| format!("Job {}", i + 1))
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum FilterPrompt {
    Apply,
    SingleClip,
}

pub(crate) struct LeaveEdit {
    next: RenderJobId,
}

enum SaveJob {
    Update,
    Discard,
    Cancel,
}

fn ask_update_job(ctx: &egui::Context, name: &str) -> Option<SaveJob> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("render-update-job")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Update Render Job?");
        ui.label(format!("{name} is being edited and has unsaved changes."));
        crate::controls::dialog::footer(ui, |ui| {
            let update = crate::controls::dialog::main_button_ui(ui, "Update Job", true);
            focus_once(ui.ctx(), "render-update-focus", &update);
            if update.clicked() {
                answer = Some(SaveJob::Update);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(SaveJob::Cancel);
            }
            if ui.button("Discard Changes").clicked() {
                answer = Some(SaveJob::Discard);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(SaveJob::Cancel);
    }
    if answer.is_some() {
        focus_reset(ctx, "render-update-focus");
    }
    answer
}

fn ask_duplicate_paths(ctx: &egui::Context) -> bool {
    let mut done = false;
    let modal = egui::Modal::new(egui::Id::unique("render-duplicate-paths")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Duplicate Render Paths");
        ui.label("Enter unique sub-folder names for each additional output in the render settings");
        crate::controls::dialog::footer(ui, |ui| {
            let ok = crate::controls::dialog::main_button_ui(ui, "OK", true);
            focus_once(ui.ctx(), "render-duplicate-focus", &ok);
            done = ok.clicked();
        });
    });
    if escape_cancels(ctx, &modal) {
        done = true;
    }
    if done {
        focus_reset(ctx, "render-duplicate-focus");
    }
    done
}

fn fps_text(num: i64, den: i64) -> String {
    match den {
        1 => num.to_string(),
        _ => {
            let text = format!("{:.3}", num as f64 / den as f64);
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    }
}

fn hms(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn escaped(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

fn ask_apply_filter(ctx: &egui::Context) -> Option<bool> {
    ask_filter(
        ctx,
        "Unable to Apply Filter",
        "Clip filters need Individual Clips. Apply the filter and switch?",
        "Apply Filter",
    )
}

fn ask_clear_filter(ctx: &egui::Context) -> Option<bool> {
    ask_filter(
        ctx,
        "Cannot Render Single Clip",
        "To render a single clip, clear the clip filter.",
        "Clear Filter",
    )
}

fn ask_filter(ctx: &egui::Context, title: &str, text: &str, main: &str) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("render-filter")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading(title);
        ui.label(text);
        crate::controls::dialog::footer(ui, |ui| {
            if crate::controls::dialog::main_button(ui, main, true) {
                answer = Some(true);
            }
            let cancel = ui.button("Cancel");
            focus_once(ui.ctx(), "render-filter-focus", &cancel);
            if cancel.clicked() {
                answer = Some(false);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(false);
    }
    if answer.is_some() {
        focus_reset(ctx, "render-filter-focus");
    }
    answer
}

fn ask_rerender(ctx: &egui::Context) -> Option<bool> {
    let mut answer = None;
    egui::Modal::new(egui::Id::unique("render-again")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Re-Render Jobs?");
        ui.label("These jobs were rendered already. Render them again?");
        crate::controls::dialog::footer(ui, |ui| {
            let render = crate::controls::dialog::main_button_ui(ui, "Render", true);
            focus_once(ui.ctx(), "render-again-focus", &render);
            if render.clicked() {
                answer = Some(true);
            }
            if ui.button("Don't Render").clicked() {
                answer = Some(false);
            }
        });
    });
    if answer.is_some() {
        focus_reset(ctx, "render-again-focus");
    }
    answer
}

pub(crate) enum AddChoice {
    Replace,
    Rename,
    Cancel,
}

pub(crate) fn ask_add_replace(
    ctx: &egui::Context,
    existing: &[String],
    rename: bool,
) -> Option<AddChoice> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("render-add-replace")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Replace Existing File?");
        ui.label("This render replaces a file with the same name.");
        for f in existing.iter().take(3) {
            ui.add(egui::Label::new(dim(f)).truncate());
        }
        crate::controls::dialog::footer(ui, |ui| {
            if crate::controls::dialog::main_button(ui, "Replace", true) {
                answer = Some(AddChoice::Replace);
            }
            if rename && ui.button("Rename").clicked() {
                answer = Some(AddChoice::Rename);
            }
            let cancel = ui.button("Cancel");
            focus_once(ui.ctx(), "render-add-focus", &cancel);
            if cancel.clicked() {
                answer = Some(AddChoice::Cancel);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(AddChoice::Cancel);
    }
    if answer.is_some() {
        focus_reset(ctx, "render-add-focus");
    }
    answer
}

fn focus_once(ctx: &egui::Context, key: &str, button: &egui::Response) {
    let id = egui::Id::unique(key);
    if !ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
        button.request_focus();
        ctx.data_mut(|d| d.insert_temp(id, true));
    }
}

fn focus_reset(ctx: &egui::Context, key: &str) {
    ctx.data_mut(|d| d.remove::<bool>(egui::Id::unique(key)));
}

fn ask_replace(ctx: &egui::Context, existing: &[String]) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("render-replace")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Replace Existing File?");
        ui.label("This render replaces a file with the same name.");
        for f in existing.iter().take(3) {
            ui.add(egui::Label::new(dim(f)).truncate());
        }
        crate::controls::dialog::footer(ui, |ui| {
            if crate::controls::dialog::main_button(ui, "Replace", true) {
                answer = Some(true);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(false);
    }
    answer
}

fn estimate_settings_bytes(
    p: &vidcut_project::Project,
    settings: &vidcut_project::export::ExportSettings,
    frames: i64,
) -> u64 {
    let buses = p.buses();
    let channels: Vec<u16> = match &settings.audio {
        Some(a) => a
            .tracks()
            .iter()
            .map(|t| {
                t.channels.unwrap_or_else(|| {
                    vidcut_project::model::Bus::position(&buses, t.bus)
                        .and_then(|i| u16::try_from(buses[i].format.channels()).ok())
                        .unwrap_or(2)
                })
            })
            .collect(),
        None => Vec::new(),
    };
    vidcut_project::export::estimated_size_bytes(
        settings,
        (p.width(), p.height()),
        p.fps(),
        frames,
        p.settings.sample_rate,
        &channels,
    )
}

fn plan_estimated_bytes(
    fresh: bool,
    plan_result: Option<&std::result::Result<serde_json::Value, String>>,
) -> Option<u64> {
    if !fresh {
        return None;
    }
    match plan_result {
        Some(Ok(plan)) => plan["estimated_bytes"].as_u64(),
        Some(Err(msg)) if msg.contains("no clip") || msg.contains("nothing to export") => Some(0),
        _ => None,
    }
}

impl super::ExportUi {
    fn pick_queue_job(&mut self, queue: &[RenderJob], i: usize, keys: egui::Modifiers) {
        let id = queue[i].id;
        let sel = &mut self.selected;
        if keys.command {
            match sel.iter().position(|s| *s == id) {
                Some(at) => {
                    sel.remove(at);
                }
                None => sel.push(id),
            }
        } else if keys.shift
            && let Some(last) = sel.last()
            && let Some(from) = queue.iter().position(|j| j.id == *last)
        {
            let (a, b) = (from.min(i), from.max(i));
            for j in &queue[a..=b] {
                if !sel.contains(&j.id) {
                    sel.push(j.id);
                }
            }
        } else {
            *sel = vec![id];
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::plan_estimated_bytes;

    #[test]
    fn plan_estimated_bytes_ignores_stale_plan_and_handles_singular_no_clip() {
        let ok = Ok(json!({ "estimated_bytes": 12_345 }));
        assert_eq!(plan_estimated_bytes(false, Some(&ok)), None);
        assert_eq!(plan_estimated_bytes(true, Some(&ok)), Some(12_345));

        let filtered: std::result::Result<serde_json::Value, String> =
            Err("no clip in the range meets the clip filter".into());
        assert_eq!(plan_estimated_bytes(false, Some(&filtered)), None);
        assert_eq!(plan_estimated_bytes(true, Some(&filtered)), Some(0));

        let empty_range: std::result::Result<serde_json::Value, String> =
            Err("nothing to export in 0..0".into());
        assert_eq!(plan_estimated_bytes(true, Some(&empty_range)), Some(0));

        let other: std::result::Result<serde_json::Value, String> = Err("Choose a location".into());
        assert_eq!(plan_estimated_bytes(true, Some(&other)), None);
    }
}
