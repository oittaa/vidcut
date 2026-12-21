use super::geometry::{Rows, Scale};
use crate::bridge;
use crate::controls::number::Number;
use crate::frame::shortcuts::Fired;
use crate::frame::workspace::Workspace;
use eframe::egui;
use eframe::egui::{Color32, Key, Rect};
use std::collections::BTreeMap;
use std::time::Duration;
use vidcut_commands::{
    ClipRef, EditChangeDuration, EditCommand, EditTool, EditTrim, EditTrimToPlayhead, MarkersSet,
    OneOrMany, Page, ProjectCommand, Request, SelectionSet, TimelineCommand, ViewerMode,
    WindowCommand,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    ClipId, ClipRetime, Edge, MarkerId, Project, TrackId, TrackKind, TrackView,
};
use vidcut_project::time::{Keyword, TimeSpec};
use vidcut_settings::shortcuts::Action;

use super::edit_points::{
    BORING_SECS, EditSel, JUMP_FRAMES, Side, ZOOM, audio_points, closest_cut, linked_edits,
    nearest_edit, nearest_edit_on, repaint_in,
};
use super::widgets::{marker_colors, marker_field};
use super::{
    EDGE_GLOW, MarkerDialog, RING, SectionSpeed, SpeedDialog, edits, geometry, paint, tools,
};
use vidcut_project::lookup;

impl Workspace {
    pub(crate) fn timeline_keys(&mut self, sheet_id: &SheetId, fired: &Fired) {
        let Some(p) = self.project_shared() else {
            return;
        };
        if fired.pressed(Action::Snapping) && self.timeline.drag.is_none() {
            self.timeline.options.snapping = !self.timeline.options.snapping;
            super::save_options(&self.timeline.options);
        }
        let cut = self.desk.page == Page::Cut;
        if fired.pressed(Action::LinkedSelection) && self.timeline.drag.is_none() && !cut {
            self.timeline.options.linked_selection = !self.timeline.options.linked_selection;
            super::save_options(&self.timeline.options);
        }
        if fired.pressed(Action::LinkClips)
            && !cut
            && let Some((unlink, ids)) = self.link_action(&p, sheet_id, &self.snap.selection.clips)
        {
            let clips = OneOrMany::Many(ids.into_iter().map(ClipRef::Id).collect());
            let cmd = if unlink {
                EditCommand::ClipUnlink { clips }
            } else {
                EditCommand::ClipLink { clips }
            };
            self.send_request(Request::Edit(cmd));
        }
        if fired.pressed(Action::NearestCut) {
            let now = self.snap.timeline.position;
            let edit = self.desk.page == Page::Edit;
            if let Some((at, sel)) = nearest_edit_on(&p, sheet_id, now, edit) {
                self.timeline.set_edit(Some(sel));
                self.timeline.transition = None;
                self.send_request(Request::Window(WindowCommand::PlayerSeek {
                    at: TimeSpec::Frames(at),
                    viewer: None,
                    fast: false,
                }));
            }
        }
        if fired.pressed(Action::CutSide) {
            for e in self
                .timeline
                .edits
                .iter_mut()
                .chain(&mut self.timeline.edit)
            {
                e.side = match e.side {
                    Side::Both => Side::In,
                    Side::In => Side::Out,
                    Side::Out => Side::Both,
                    Side::Audio => Side::Audio,
                };
            }
        }
        if fired.pressed(Action::SelectNothing) {
            self.timeline.set_edit(None);
        }
        let fast = self.fast_nudge();
        let nudge = [
            (Action::TrimLeft, -1),
            (Action::TrimRight, 1),
            (Action::TrimMultiLeft, -fast),
            (Action::TrimMultiRight, fast),
        ]
        .into_iter()
        .find_map(|(action, by)| fired.pressed(action).then_some(by))
        .unwrap_or(0);
        if nudge != 0 && self.timeline.lead_edit().is_some() {
            if self
                .timeline
                .dynamic
                .as_ref()
                .is_some_and(tools::Dynamic::running)
            {
                self.dynamic_stop(sheet_id);
            }
            let all = self.timeline.selected_edits();
            self.trim_edits(sheet_id, &all, nudge);
        } else if nudge != 0 && self.nudge_automation(sheet_id, nudge) {
        } else if nudge != 0 && matches!(self.desk.page, Page::Cut | Page::Edit) {
            self.nudge_clips(nudge);
        }
        if self.desk.page == Page::Edit {
            if fired.pressed(Action::ExtendEdit) {
                self.extend_edit(sheet_id);
            }
            for (action, edge, ripple) in [
                (Action::TrimStart, Edge::Head, None),
                (Action::TrimEnd, Edge::Tail, None),
                (Action::RippleStart, Edge::Head, Some(true)),
                (Action::RippleEnd, Edge::Tail, Some(true)),
            ] {
                if fired.pressed(action) {
                    self.trim_start_end(edge, ripple);
                }
            }
        }
        if fired.pressed(Action::ChangeDuration) {
            if !self.snap.selection.clips.is_empty() {
                self.timeline.duration_dialog = Some(String::new());
            } else if self.selected_transition(sheet_id).is_some() {
                self.open_fade_dialog(sheet_id);
            }
        }
        if fired.pressed(Action::DynamicTrim) {
            self.toggle_dynamic(sheet_id);
        }
        if self.timeline.silence.is_none() {
            if fired.pressed(Action::PreviousKeyframe) {
                self.step_keys(sheet_id, -1);
            }
            if fired.pressed(Action::NextKeyframe) {
                self.step_keys(sheet_id, 1);
            }
        }
        self.track_shortcut_keys(fired, &p, sheet_id);
        self.silence_keys(fired);
    }

    fn track_shortcut_keys(&mut self, fired: &Fired, p: &Project, sheet_id: &SheetId) {
        if self.active_tab_empty() {
            return;
        }
        let page = self.desk.page;
        if page == Page::Edit {
            let video = Action::AUTO_SELECT_VIDEO
                .into_iter()
                .enumerate()
                .map(|(i, a)| (a, TrackKind::Video, Some(i + 1)))
                .chain(std::iter::once((
                    Action::AutoSelectAllVideo,
                    TrackKind::Video,
                    None,
                )));
            let audio = Action::AUTO_SELECT_AUDIO
                .into_iter()
                .enumerate()
                .map(|(i, a)| (a, TrackKind::Audio, Some(i + 1)))
                .chain(std::iter::once((
                    Action::AutoSelectAllAudio,
                    TrackKind::Audio,
                    None,
                )));
            for (action, kind, track) in video.chain(audio) {
                if fired.pressed(action) {
                    let (change, label) = track_toggle_plan(p, sheet_id, kind, track, true);
                    self.set_tracks(&change, |s, on| s.auto_select = Some(on), label);
                }
            }
        }
        if matches!(page, Page::Edit | Page::Cut | Page::Audio | Page::Color) {
            let video = Action::LOCK_VIDEO
                .into_iter()
                .enumerate()
                .map(|(i, a)| (a, TrackKind::Video, Some(i + 1)))
                .chain(std::iter::once((
                    Action::LockAllVideo,
                    TrackKind::Video,
                    None,
                )));
            let audio = Action::LOCK_AUDIO
                .into_iter()
                .enumerate()
                .map(|(i, a)| (a, TrackKind::Audio, Some(i + 1)))
                .chain(std::iter::once((
                    Action::LockAllAudio,
                    TrackKind::Audio,
                    None,
                )));
            for (action, kind, track) in video.chain(audio) {
                if fired.pressed(action) {
                    let (change, label) = track_toggle_plan(p, sheet_id, kind, track, false);
                    self.set_tracks(&change, |s, on| s.locked = Some(on), label);
                }
            }
        }
    }

    pub(super) fn trim_start_end(&self, edge: Edge, ripple: Option<bool>) {
        let ripple = ripple.unwrap_or(self.edit_tool() == Some(EditTool::Trim));
        let at = self.snap.timeline.position;
        self.send_request(Request::Edit(EditCommand::EditTrimToPlayhead(
            EditTrimToPlayhead {
                ripple: Some(ripple),
                across: true,
                ..EditTrimToPlayhead::new(edge, TimeSpec::Frames(at))
            },
        )));
    }

    pub(super) fn marquee_edits(
        &mut self,
        sheet_id: &SheetId,
        found: Vec<EditSel>,
        additive: bool,
    ) {
        if !additive {
            self.timeline.set_edit(None);
        }
        self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
            SelectionSet {
                clips: Some(OneOrMany::Many(Vec::new())),
                cues: Some(OneOrMany::Many(Vec::new())),
                ..SelectionSet::default()
            },
        )));
        let found = match self.shown_project() {
            Some(p) if self.linked_selection() => linked_edits(&p, sheet_id, found),
            _ => found,
        };
        for e in found {
            if !self.timeline.selected_edits().iter().any(|x| x.same(&e)) {
                self.timeline.toggle_edit(e);
            }
        }
        self.timeline.transition = None;
    }

    pub(super) fn extend_edit(&mut self, sheet_id: &SheetId) {
        let Some(p) = self.shown_project() else {
            return;
        };
        let at = self.snap.timeline.position;
        let all = self.timeline.selected_edits();
        let Some(&lead) = all.last() else {
            if let &[id] = &self.snap.selection.clips[..]
                && let Some(c) = p.clip(sheet_id, id)
                && c.start < at
                && at < c.end()
            {
                self.send_request(Request::Edit(EditCommand::EditSlip {
                    clip: ClipRef::Id(id),
                    by: TimeSpec::Frames(at - c.start),
                    alone: false,
                }));
            }
            return;
        };
        let ripple = self.trim_ripple();
        let alone = !self.linked_selection();
        let Ok(plan) = edits::Plan::new(&p, sheet_id, &all, lead, alone) else {
            return;
        };
        let trims: Vec<edits::Trim> = (plan.each(1).into_iter())
            .map(|(e, c, _)| (e, c, at - e.at))
            .collect();
        let Some(r) = self.extend_request(&p, sheet_id, &trims, ripple) else {
            return;
        };
        let linked = self.linked_request(r);
        let tried = bridge::ask().outcome(&p, &linked).ok();
        self.send_request(linked);
        let Some(q) = tried else {
            return;
        };
        let moved = edits::moved(&trims, &q, sheet_id);
        self.trim_sent(q);
        let place = |x: &EditSel| {
            moved
                .iter()
                .find(|(old, _)| old.same(x))
                .map_or(*x, |(_, new)| *new)
        };
        let tv = &mut self.timeline;
        tv.edit = tv.edit.map(|x| place(&x));
        tv.edits = tv.edits.iter().map(place).collect();
    }

    pub(super) fn extend_request(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        trims: &[edits::Trim],
        ripple: edits::Ripple,
    ) -> Option<Request> {
        let mut frames: Vec<i64> = trims.iter().map(|(e, ..)| e.at).collect();
        frames.sort_unstable();
        frames.dedup();
        if ripple != edits::Ripple::Across || frames.len() < 2 || trims.iter().any(|t| t.1.rolls())
        {
            return edits::request(trims, ripple);
        }
        let order = |e: &EditSel| {
            let t = p.tracks(sheet_id).by_id(e.track);
            (
                t.is_some_and(|t| t.kind == TrackKind::Audio),
                !t.is_some_and(|t| t.auto_select),
                t.map_or(usize::MAX, |t| t.number()),
            )
        };
        let lead = trims.iter().min_by_key(|(e, ..)| order(e))?.0.at;
        let moving = trims.iter().filter(|(.., by)| *by != 0).cloned();
        let (group, rest): (Vec<edits::Trim>, Vec<edits::Trim>) =
            moving.partition(|(e, ..)| e.at == lead);
        let to = self.snap.timeline.position;
        let commands: Vec<Request> = edits::request(&group, ripple)
            .into_iter()
            .chain(rest.iter().map(|(_, c, _)| {
                let edge = if matches!(c, edits::Cut::Head(_)) {
                    Edge::Head
                } else {
                    Edge::Tail
                };
                Request::Edit(EditCommand::EditTrim(EditTrim {
                    to: Some(TimeSpec::Frames(to)),
                    ripple: Some(false),
                    ..EditTrim::new(ClipRef::Id(c.clip()), edge)
                }))
            }))
            .collect();
        Some(Request::Project(ProjectCommand::Apply {
            commands,
            label: Some("Extend Edit".to_owned()),
        }))
    }

    pub(super) fn nudge_clips(&self, by: i64) {
        let clips = &self.snap.selection.clips;
        if clips.is_empty() {
            return;
        }
        let attached = self.desk.page == Page::Cut;
        self.send_request(Request::Edit(EditCommand::EditNudge {
            clips: OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect()),
            by: TimeSpec::Frames(by),
            attached,
            alone: false,
        }));
    }

    pub(crate) fn nudge_edit(&mut self, sheet_id: &SheetId, side: Side, by: i64) {
        if let Some(e) = self.timeline.edit {
            self.trim_edits(sheet_id, &[EditSel { side, ..e }], by);
        }
    }

    pub(super) fn nudge_edits(&mut self, sheet_id: &SheetId, by: i64) {
        let all = self.timeline.selected_edits();
        self.trim_edits(sheet_id, &all, by);
    }

    pub(super) fn trim_edits(&mut self, sheet_id: &SheetId, all: &[EditSel], by: i64) {
        let (Some(&lead), Some(p)) = (all.last(), self.shown_project()) else {
            return;
        };
        let ripple = self.trim_ripple();
        let alone = !self.linked_selection();
        let Ok(plan) = edits::Plan::new(&p, sheet_id, all, lead, alone) else {
            return;
        };
        let trims = plan.each(by);
        let Some(r) = edits::request(&trims, ripple) else {
            return;
        };
        let tried = edits::applied(&p, &trims, alone, ripple);
        self.send_request(r);
        let Ok(q) = tried else {
            return;
        };
        let moved = edits::moved(&trims, &q, sheet_id);
        self.trim_sent(q);
        let place = |x: &EditSel| {
            moved
                .iter()
                .find(|(old, _)| old.same(x))
                .map_or(*x, |(_, new)| *new)
        };
        let tv = &mut self.timeline;
        let carried = tv.edit.filter(|m| tv.transition == Some((m.track, m.at)));
        tv.edit = tv.edit.map(|x| place(&x));
        tv.edits = tv.edits.iter().map(place).collect();
        if let (Some(_), Some(m)) = (carried, tv.edit) {
            tv.transition = Some((m.track, m.at));
        }
    }

    pub(super) fn marker_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.marker_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut done = false;
        let field = marker_field();
        let width = crate::controls::dialog::form_width(field + RING);
        crate::controls::dialog::window_of(ctx, "Marker", &mut open, width, |ui| {
            crate::controls::dialog::form(ui, "marker-form", |ui| {
                crate::controls::dialog::row(ui, "Name", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(field));
                });
                crate::controls::dialog::tall_row(ui, "Notes", |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut d.note)
                            .desired_rows(3)
                            .desired_width(field),
                    );
                });
                crate::controls::dialog::row(ui, "Keywords", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.keywords).desired_width(field));
                });
                crate::controls::dialog::tall_row(ui, "Color", |ui| {
                    marker_colors(ui, &mut d.color)
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                if crate::controls::dialog::main_button(ui, "Done", true) {
                    let keywords: Vec<String> = d
                        .keywords
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    self.send_request(Request::Timeline(TimelineCommand::MarkersSet(MarkersSet {
                        name: Some(d.name.clone()),
                        note: Some(d.note.clone()),
                        keywords: Some(keywords),
                        color: Some(d.color.clone()),
                        ..MarkersSet::new(d.id)
                    })));
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
                if ui.button("Remove Marker").clicked() {
                    self.send_request(Request::Timeline(TimelineCommand::MarkersRemove {
                        marker: d.id,
                    }));
                    done = true;
                }
            });
        });
        if open && !done {
            self.timeline.marker_dialog = Some(d);
        }
    }

    pub(super) fn duration_window(&mut self, ctx: &egui::Context) {
        let Some(mut text) = self.timeline.duration_dialog.take() else {
            return;
        };
        let clips = self.snap.selection.clips.clone();
        let mut open = !clips.is_empty();
        let mut done = false;
        let mut extend = self.timeline.options.extend_beyond;
        let tool = self.edit_tool();
        crate::controls::dialog::window(ctx, "Change Clip Duration", &mut open, |ui| {
            let set = |duration: TimeSpec, extend: bool| {
                let mut cmd = EditChangeDuration {
                    extend,
                    ..EditChangeDuration::new(
                        OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect()),
                        duration,
                    )
                };
                if let Some(tool) = tool {
                    let ripple = tool == EditTool::Trim;
                    cmd.ripple = Some(ripple);
                    cmd.across = ripple;
                }
                self.send_request(Request::Edit(EditCommand::EditChangeDuration(cmd)));
            };
            let typed = crate::controls::timecode::timecode_input(
                &text,
                "",
                self.dropped(),
                self.frame_digits(),
            )
            .and_then(|s| TimeSpec::parse(&s).ok());
            let mut enter = false;
            crate::controls::dialog::form(ui, "duration-form", |ui| {
                crate::controls::dialog::row(ui, "Clips", |ui| ui.label(clips.len().to_string()));
                crate::controls::dialog::row(ui, "Duration", |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .hint_text("90f, 3s or a timecode")
                            .desired_width(200.0),
                    );
                    r.request_focus();
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });
                crate::controls::dialog::row(ui, "Or", |ui| {
                    for s in [1, 5, 15] {
                        if ui.button(format!("{s} s")).clicked() {
                            set(TimeSpec::Seconds(f64::from(s)), extend);
                            done = true;
                        }
                    }
                    if ui.button("To the End").clicked() {
                        set(TimeSpec::Keyword(Keyword::End), extend);
                        done = true;
                    }
                });
                crate::controls::dialog::row(ui, "", |ui| {
                    ui.checkbox(&mut extend, "Extend Beyond Clip Length");
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                let invalid = typed.is_none() && !text.trim().is_empty();
                let change = crate::controls::dialog::main_button(ui, "Change", typed.is_some());
                if (change || enter)
                    && let Some(spec) = typed
                {
                    set(spec, extend);
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
                if invalid {
                    crate::controls::dialog::why(ui, "not a duration");
                }
            });
        });
        if extend != self.timeline.options.extend_beyond {
            self.timeline.options.extend_beyond = extend;
            super::save_options(&self.timeline.options);
        }
        if open && !done {
            self.timeline.duration_dialog = Some(text);
        }
    }

    pub(crate) fn open_speed_dialog(&mut self, sheet_id: &SheetId) {
        let Some(p) = self.project() else {
            return;
        };
        let speed = lookup::speed::changes(p, sheet_id, &self.snap.selection.clips)
            .first()
            .and_then(|&id| p.clip(sheet_id, id))
            .map_or(1.0, |c| c.speed_at(c.start));
        let retime = self
            .pictured(sheet_id, &self.snap.selection.clips)
            .first()
            .and_then(|&id| p.clip(sheet_id, id))
            .map_or(ClipRetime::Project, |c| c.retime);
        let ripple = match self.desk.page {
            Page::Edit => self.timeline.speed_ripple,
            _ => p.settings.ripple_on,
        };
        self.timeline.speed_dialog = Some(SpeedDialog {
            retime,
            ..SpeedDialog::of(speed, ripple)
        });
    }

    pub(super) fn section_list(&mut self, sheet_id: &SheetId, ui: &egui::Ui) {
        let Some(s) = self.timeline.section_list.clone() else {
            return;
        };
        let mut open = true;
        let mut chosen = None;
        egui::Popup::new(
            egui::Id::unique("section-speeds"),
            ui.ctx().clone(),
            s.anchor,
            ui.layer_id(),
        )
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .open_bool(&mut open)
        .show(|ui| {
            for percent in [20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 100.0] {
                if ui.button(format!("{percent}%")).clicked() {
                    chosen = Some(Some(percent));
                }
            }
            ui.separator();
            if ui.button("Set…").clicked() {
                chosen = Some(None);
            }
        });
        match chosen {
            Some(Some(percent)) => self.set_section(sheet_id, &s, percent),
            Some(None) => self.timeline.section_dialog = Some(s),
            None => {}
        }
        if !open || chosen.is_some() {
            self.timeline.section_list = None;
        }
    }

    pub(super) fn set_section(&mut self, sheet_id: &SheetId, s: &SectionSpeed, percent: f64) {
        let mut params = vidcut_commands::SpeedSet {
            at: Some(vidcut_project::time::TimeSpec::Frames(s.at)),
            ..vidcut_commands::SpeedSet::new(
                vidcut_commands::OneOrMany::One(vidcut_commands::ClipRef::Id(s.clip)),
                percent / 100.0,
            )
        };
        self.retime_fit(&mut params);
        self.send_asking_request(
            sheet_id,
            vidcut_commands::Request::Edit(vidcut_commands::EditCommand::SpeedSet(params)),
        );
    }

    pub(crate) fn retime_fit(&self, params: &mut vidcut_commands::SpeedSet) {
        match self.edit_tool() {
            Some(EditTool::Trim) => {
                params.ripple = Some(true);
                params.across = true;
            }
            Some(_) => params.overwrite = true,
            None => {}
        }
    }

    pub(super) fn section_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut s) = self.timeline.section_dialog.take() else {
            return;
        };
        let asking = self.desk.asked;
        let mut open = true;
        let mut done = false;
        crate::controls::dialog::window(ctx, "Set Speed Change", &mut open, |ui| {
            crate::controls::dialog::form(ui, "section-speed-form", |ui| {
                crate::controls::dialog::row(ui, "Speed", |ui| {
                    ui.add(
                        Number::new(&mut s.percent)
                            .range(SpeedDialog::PERCENT)
                            .speed(1.0)
                            .suffix(" %"),
                    )
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                let set = crate::controls::dialog::main_button(ui, "Set", true)
                    || (!asking && ui.input(|i| i.key_pressed(Key::Enter)));
                if set {
                    self.set_section(sheet_id, &s, s.percent);
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
        if open && !done {
            self.timeline.section_dialog = Some(s);
        }
    }

    pub(super) fn pictured(&self, sheet_id: &SheetId, clips: &[ClipId]) -> Vec<ClipId> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        clips
            .iter()
            .copied()
            .filter(|&id| {
                p.clip(sheet_id, id)
                    .is_some_and(|c| c.video && c.media().is_some())
            })
            .collect()
    }

    pub(super) fn speed_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.speed_dialog.take() else {
            return;
        };
        let asking = self.desk.asked;
        let clips = self.snap.selection.clips.clone();
        let pictured = self.pictured(sheet_id, &clips);
        let mut open = !clips.is_empty();
        let mut done = false;
        crate::controls::dialog::window(ctx, "Change Clip Speed", &mut open, |ui| {
            crate::controls::dialog::form(ui, "speed-form", |ui| {
                crate::controls::dialog::row(ui, "Clips", |ui| ui.label(clips.len().to_string()));
                crate::controls::dialog::row(ui, "Speed", |ui| {
                    ui.add_enabled(
                        !d.freeze,
                        Number::new(&mut d.percent)
                            .range(SpeedDialog::PERCENT)
                            .speed(1.0)
                            .suffix(" %"),
                    );
                    ui.add_enabled(!d.freeze, egui::Checkbox::new(&mut d.reverse, "Reverse"));
                    if d.freeze {
                        crate::controls::dialog::why(ui, "a freeze frame holds one picture");
                    }
                });
                crate::controls::dialog::row(ui, "Freeze Frame", |ui| {
                    ui.checkbox(&mut d.freeze, "")
                });
                if !pictured.is_empty() {
                    let project = self.project().and_then(|p| {
                        let c = p.clip(sheet_id, pictured[0])?;
                        let m = p.clip_media(&c)?;
                        let chosen = ClipRetime::Project;
                        Some(vidcut_project::pace::retime_at(
                            chosen,
                            d.speed(),
                            m,
                            &p.settings,
                        ))
                    });
                    let project = project.unwrap_or(vidcut_project::model::Retime::Nearest);
                    let text = |r| crate::panels::timeline::retime_process::clip_text(r, project);
                    crate::controls::dialog::row(ui, "Retime Process", |ui| {
                        ui.add_enabled_ui(!d.freeze, |ui| {
                            crate::controls::dialog::pick(
                                ui,
                                "speed-retime",
                                &mut d.retime,
                                crate::panels::timeline::retime_process::PROCESSES,
                                text,
                            );
                        });
                    });
                }
                crate::controls::dialog::row(ui, "Keyframes", |ui| {
                    ui.add_enabled_ui(!d.freeze, |ui| {
                        crate::controls::dialog::switch(ui, |ui| {
                            ui.selectable_value(&mut d.stretch, false, "Maintain Timing");
                            ui.selectable_value(&mut d.stretch, true, "Stretch to Fit");
                        });
                    });
                });
                crate::controls::dialog::row(ui, "Ripple Timeline", |ui| {
                    ui.checkbox(&mut d.ripple, "")
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                let change = crate::controls::dialog::main_button(ui, "Change", true)
                    || (!asking && ui.input(|i| i.key_pressed(Key::Enter)));
                if change {
                    if self.desk.page == Page::Edit {
                        self.timeline.speed_ripple = d.ripple;
                    }
                    let retimed: Vec<ClipId> = self.project().map_or(Vec::new(), |p| {
                        pictured
                            .iter()
                            .copied()
                            .filter(|&id| {
                                p.clip(sheet_id, id).is_some_and(|c| c.retime != d.retime)
                            })
                            .collect()
                    });
                    let across = self.desk.page == Page::Edit;
                    let change = d.params(&clips, across);
                    if d.freeze || retimed.is_empty() {
                        self.send_asking_request(
                            sheet_id,
                            vidcut_commands::Request::Edit(
                                vidcut_commands::EditCommand::EditChangeSpeed(change),
                            ),
                        );
                    } else {
                        let set = vidcut_commands::ClipSet {
                            retime: Some(d.retime),
                            ..vidcut_commands::ClipSet::new(vidcut_commands::OneOrMany::Many(
                                retimed
                                    .into_iter()
                                    .map(vidcut_commands::ClipRef::Id)
                                    .collect(),
                            ))
                        };
                        let commands = vec![
                            vidcut_commands::Request::Edit(
                                vidcut_commands::EditCommand::EditChangeSpeed(change),
                            ),
                            vidcut_commands::Request::Edit(vidcut_commands::EditCommand::ClipSet(
                                set,
                            )),
                        ];
                        self.send_asking_request(
                            sheet_id,
                            vidcut_commands::Request::Project(
                                vidcut_commands::ProjectCommand::Apply {
                                    commands,
                                    label: None,
                                },
                            ),
                        );
                    }
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
        if open && !done {
            self.timeline.speed_dialog = Some(d);
        }
    }

    pub(super) fn open_trim_editor(&mut self, at: i64, track: TrackId) {
        self.timeline.set_edit(Some(EditSel {
            at,
            side: Side::Both,
            track,
        }));
        self.timeline.trim_open = true;
        self.timeline.transition = None;
        self.show_timeline();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_edit_selection(
        &self,
        (sheet_id, drawn_sheet): (&SheetId, &SheetId),
        ctx: &egui::Context,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        (p, drawn): (&Project, &Project),
        reach: f32,
    ) {
        profiling::function_scope!();
        let edits = self.timeline.selected_edits();
        if edits.is_empty() {
            return;
        }
        let stopped = self.dynamic_stopped(sheet_id).is_some();
        let glow = paint::pulse(ctx.input(|i| i.time));
        for e in edits {
            let at = edits::Cut::of(p, drawn_sheet, &e)
                .and_then(|c| c.at(drawn, drawn_sheet))
                .unwrap_or(e.at);
            self.paint_edit(
                painter,
                rows,
                scale,
                drawn,
                drawn_sheet,
                (e, at),
                (stopped, glow, reach),
            );
        }
        repaint_in(ctx, paint::PULSE_STEP);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_edit(
        &self,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
        sheet_id: &SheetId,
        (e, at): (EditSel, i64),
        (stopped, glow, reach): (bool, f32, f32),
    ) {
        let Some(row) = rows.get_track(e.track) else {
            return;
        };
        let x = scale.xf(at);
        let y = if e.side == Side::Audio {
            egui::Rangef::new(row.rect.audio_top, row.rect.rect.bottom())
        } else {
            row.rect.rect.y_range()
        };
        let (out_ok, in_ok) = match (e.side, p.tracks(sheet_id).by_id(e.track)) {
            (Side::Audio, _) | (_, None) => (true, true),
            (_, Some(t)) => lookup::filmstrip::extends(p, t, at),
        };
        let tint = |ok: bool| match stopped || !ok {
            true => Color32::from_rgb(240, 70, 70),
            false => Color32::from_rgb(60, 230, 60),
        };
        let span = |a: f32, b: f32| a.min(b)..=a.max(b);
        let shade = |side: f32, color: Color32| {
            let steps = reach.round().max(1.0) as usize;
            for i in 0..steps {
                let fade = 1.0 - i as f32 / steps as f32;
                let a = x + side * (2.0 + i as f32);
                painter.rect_filled(
                    Rect::from_x_y_ranges(span(a, a + side), y),
                    0.0,
                    color.gamma_multiply(EDGE_GLOW * glow * fade),
                );
            }
        };
        let k = (reach / 12.0).clamp(0.5, 1.0);
        let (bar, serif, thick) = (3.0 * k, 9.5 * k, 3.0 * k);
        let bracket = |side: f32| {
            let near = x + side * 0.5;
            let inner = |len: f32| span(near, near + side * len);
            let outer = |len: f32| span(near - side, near + side * (len + 1.0));
            let top = |grow: f32| y.min..=y.min + thick + grow;
            let bottom = |grow: f32| y.max - thick - grow..=y.max;
            [
                (
                    Rect::from_x_y_ranges(inner(bar), y),
                    Rect::from_x_y_ranges(outer(bar), y),
                ),
                (
                    Rect::from_x_y_ranges(inner(serif), top(0.0)),
                    Rect::from_x_y_ranges(outer(serif), top(1.0)),
                ),
                (
                    Rect::from_x_y_ranges(inner(serif), bottom(0.0)),
                    Rect::from_x_y_ranges(outer(serif), bottom(1.0)),
                ),
            ]
        };
        let (out_side, in_side) = match e.side {
            Side::Out => (true, false),
            Side::In => (false, true),
            Side::Both | Side::Audio => (true, true),
        };
        let sides: Vec<(f32, Color32)> = [(out_side, -1.0, out_ok), (in_side, 1.0, in_ok)]
            .into_iter()
            .filter(|(on, ..)| *on)
            .map(|(_, side, ok)| (side, tint(ok)))
            .collect();
        for &(side, color) in &sides {
            shade(side, color);
        }
        for &(side, _) in &sides {
            for (_, outline) in bracket(side) {
                painter.rect_filled(outline, 0.0, Color32::from_black_alpha(150));
            }
        }
        for &(side, color) in &sides {
            for (fill, _) in bracket(side) {
                painter.rect_filled(fill, 0.0, color);
            }
        }
    }

    pub(super) fn select_transition(&mut self, track: TrackId, at: i64) {
        self.open_trim_editor(at, track);
        self.timeline.transition = Some((track, at));
        if !self.snap.selection.clips.is_empty() {
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::Many(Vec::new())),
                    ..SelectionSet::default()
                },
            )));
        }
    }

    pub(super) fn trim_transition(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        e: EditSel,
    ) -> Option<vidcut_project::model::Transition> {
        geometry::track_transition(p, p.tracks(sheet_id).by_id(e.track)?, e.at).cloned()
    }

    pub(crate) fn drawn_playhead(&self) -> i64 {
        let position = self.snap.timeline.position;
        self.timeline
            .landing
            .and_then(|(at, since, from)| tools::landing(at, since.elapsed(), from, position))
            .unwrap_or(position)
    }

    pub(crate) fn glided_playhead(&self, at: i64) -> f64 {
        let s = &self.snap.timeline;
        match s.glide {
            Some(g) if s.playing && at == s.position => {
                let ahead = g.fraction + g.at.elapsed().as_secs_f64() * g.rate;
                at as f64 + ahead.clamp(0.0, 1.0)
            }
            _ => at as f64,
        }
    }

    pub(super) fn glide_repaint(&self, ctx: &egui::Context, ppf: f64) {
        let s = &self.snap.timeline;
        let Some(g) = s.glide.filter(|_| s.playing) else {
            return;
        };
        let shown = ctx.input(|i| {
            let v = i.viewport();
            v.minimized != Some(true) && v.occluded != Some(true)
        });
        let pixels_per_second = ppf * g.rate.abs() * f64::from(ctx.pixels_per_point());
        if shown && pixels_per_second > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(1.0 / pixels_per_second));
        }
    }

    pub(super) fn landed_playhead(&mut self) -> i64 {
        let drawn = self.drawn_playhead();
        if drawn == self.snap.timeline.position {
            self.timeline.landing = None;
        }
        drawn
    }

    pub(crate) fn trim_editor_edit(&self) -> Option<EditSel> {
        let e = self.timeline.edit.filter(|e| {
            e.side != Side::Audio
                && self
                    .project()
                    .and_then(|p| p.tracks(&self.shown_sheet()).by_id(e.track))
                    .is_some_and(|t| t.kind == TrackKind::Video)
        })?;
        let running = self
            .timeline
            .dynamic
            .as_ref()
            .is_some_and(tools::Dynamic::running);
        let stopped = !self.snap.timeline.playing && !running;
        let shown = self.desk.page != Page::Edit || self.timeline.trim_open;
        (stopped && shown && self.snap.viewer == ViewerMode::Timeline).then_some(e)
    }

    pub(crate) fn trim_editor_request(&mut self, sheet_id: &SheetId, r: crate::bridge::TrimEditor) {
        let crate::bridge::TrimEditor::Open {
            at,
            track,
            by,
            side,
            transition,
        } = r
        else {
            self.timeline.set_edit(None);
            return;
        };
        let Some(p) = self.shown_project() else {
            return;
        };
        let nearest = |at: i64| {
            p.tracks(sheet_id).by_id(track).and_then(|tr| {
                tr.clips
                    .iter()
                    .flat_map(|c| {
                        transition
                            .then_some(c.start)
                            .into_iter()
                            .chain(Some(c.end()))
                    })
                    .min_by_key(|&e| ((e - at).abs(), e))
            })
        };
        let shown = self
            .timeline
            .edit
            .filter(|e| e.side != Side::Audio && e.track == track);
        let edit = match (at, shown) {
            (Some(at), _) => nearest(at),
            (None, Some(e)) => Some(e.at),
            (None, None) => nearest(self.snap.timeline.position),
        };
        let Some(edit) = edit else { return };
        if shown.map(|e| e.at) == Some(edit) {
            self.timeline.trim_open = true;
            self.show_timeline();
        } else {
            self.open_trim_editor(edit, track);
        }
        self.timeline.transition = transition.then_some((track, edit));
        if let Some(by) = by {
            self.timeline.set_edit(Some(EditSel {
                at: edit,
                side: Side::Both,
                track,
            }));
            if self.set_edit_side(side.into()).is_ok() {
                self.nudge_edit(sheet_id, side.into(), by);
            }
        }
    }

    pub(crate) fn select_edit(
        &mut self,
        near: i64,
        track: TrackId,
        side: Side,
        add: bool,
    ) -> Result<(), String> {
        let p = self.shown_project().ok_or("No project is open")?;
        let sheet = p.open_sheet();
        let tr = p
            .tracks(&sheet)
            .by_id(track)
            .ok_or_else(|| "Track is no longer on the timeline".to_string())?;
        let place = tr.place();
        let at = match side {
            Side::Audio => closest_cut(audio_points(&p, &sheet, tr), near),
            _ => nearest_edit(tr, near, side),
        };
        let at = at.ok_or_else(|| match side {
            Side::Audio => format!("{place} has no clip with sound"),
            _ => format!("{place} has no clips"),
        })?;
        let e = EditSel { at, side, track };
        if add {
            self.timeline.toggle_edit(e);
        } else {
            self.timeline.set_edit(Some(e));
        }
        self.timeline.transition = None;
        Ok(())
    }

    pub(crate) fn set_edit_side(&mut self, side: Side) -> Result<(), String> {
        if self.timeline.lead_edit().is_none() {
            return Err("No edit is selected".into());
        }
        let p = self.shown_project().ok_or("No project is open")?;
        let sheet = p.open_sheet();
        let sided = |e: &EditSel| -> Result<EditSel, String> {
            let t = p
                .tracks(&sheet)
                .by_id(e.track)
                .ok_or_else(|| "Selected edit track is no longer on the timeline".to_string())?;
            let at = match (e.side, side) {
                (Side::Audio, Side::Audio) => e.at,
                (Side::Audio, _) => audio_points(&p, &sheet, t)
                    .into_iter()
                    .find(|&(_, at)| at == e.at)
                    .map_or(e.at, |(cut, _)| cut),
                (_, Side::Audio) => audio_points(&p, &sheet, t)
                    .into_iter()
                    .find(|&(cut, _)| cut == e.at)
                    .map(|(_, at)| at)
                    .ok_or("No audio edit here: no clip has sound")?,
                _ => e.at,
            };
            Ok(EditSel { at, side, ..*e })
        };
        let edit = self.timeline.edit.as_ref().map(sided).transpose()?;
        let edits = self
            .timeline
            .edits
            .iter()
            .map(sided)
            .collect::<Result<_, _>>()?;
        self.timeline.edit = edit;
        self.timeline.edits = edits;
        Ok(())
    }

    pub(crate) fn set_timeline_options(
        &mut self,
        sheet_id: &SheetId,
        set: &vidcut_commands::TimelineOptions,
        track_heights: &BTreeMap<TrackId, f32>,
    ) -> Result<(), String> {
        if set.zoom.is_some_and(|z| !ZOOM.contains(&z)) {
            return Err("The zoom goes from 0.01 to 40 pixels a frame".into());
        }
        if set.boring_secs.is_some_and(|s| !BORING_SECS.contains(&s)) {
            return Err("Boring Clips goes from 1 to 300 seconds".into());
        }
        if set.jump_frames.is_some_and(|f| !JUMP_FRAMES.contains(&f)) {
            return Err("Jump Cuts goes from 1 to 120 frames".into());
        }
        self.check_view(sheet_id, set, track_heights)?;
        let mut colors = (set.flag_color.iter()).chain(set.hidden_flags.iter().flatten());
        if let Some(c) = colors.find(|c| !lookup::MARKER_COLORS.contains(&c.as_str())) {
            return Err(format!(
                "unknown flag color {c:?}; use one of {}",
                lookup::MARKER_COLORS.join(", ")
            ));
        }
        let o = &mut self.timeline.options;
        let before = o.clone();
        o.ppf = set.zoom.unwrap_or(o.ppf);
        o.fixed_playhead = set.fixed_playhead.unwrap_or(o.fixed_playhead);
        o.snapping = set.snap.unwrap_or(o.snapping);
        o.trim_to_audio = set.trim_to_audio.unwrap_or(o.trim_to_audio);
        o.linked_selection = set.linked_selection.unwrap_or(o.linked_selection);
        o.safe_edit = set.safe_edit.unwrap_or(o.safe_edit);
        o.names = set.names.unwrap_or(o.names);
        o.durations = set.durations.unwrap_or(o.durations);
        o.status = set.status.unwrap_or(o.status);
        o.speed_keyframes = set.speed_keyframes.unwrap_or(o.speed_keyframes);
        o.clip_view = set.clip_view.unwrap_or(o.clip_view);
        o.waveforms = set.waveforms.unwrap_or(o.waveforms);
        o.boring = set.boring.unwrap_or(o.boring);
        o.boring_secs = set.boring_secs.unwrap_or(o.boring_secs);
        o.jump_frames = set.jump_frames.unwrap_or(o.jump_frames);
        o.minimize_subtitles = set.minimize_subtitles.unwrap_or(o.minimize_subtitles);
        o.exclusive_solo = set.exclusive_solo.unwrap_or(o.exclusive_solo);
        o.multiview = set.multiview.unwrap_or(o.multiview);
        o.layers = set.layers.unwrap_or(o.layers);
        o.layered = set.layered.unwrap_or(o.layered);
        o.preview_marks = set.preview_marks.unwrap_or(o.preview_marks);
        if let Some(follow) = set.selection_follows_playhead {
            if follow != o.selection_follows_playhead {
                self.timeline.follow_key = None;
            }
            self.timeline.options.selection_follows_playhead = follow;
        }
        let o = &mut self.timeline.options;
        if let Some(c) = &set.flag_color {
            o.flag_color.clone_from(c);
        }
        if let Some(hidden) = &set.hidden_flags {
            o.hidden_flags = (lookup::MARKER_COLORS.iter())
                .filter(|c| hidden.iter().any(|h| h == *c))
                .map(|c| c.to_string())
                .collect();
        }
        if *o != before {
            super::save_options(o);
        }
        self.set_view_options(sheet_id, set, track_heights);
        Ok(())
    }

    pub(crate) fn timeline_state(&self, sheet_id: &SheetId) -> crate::bridge::TimelineState {
        let o = &self.timeline.options;
        let track_heights = match (self.shown_heights(), self.project()) {
            (Some(h), Some(p)) => h
                .tracks()
                .iter()
                .filter_map(|(&k, &v)| Some((p.tracks(sheet_id).place_of(k)?, v)))
                .collect(),
            _ => BTreeMap::new(),
        };
        crate::bridge::TimelineState {
            zoom: o.ppf,
            fixed_playhead: o.fixed_playhead,
            snap: o.snapping,
            trim_to_audio: o.trim_to_audio,
            linked_selection: o.linked_selection,
            safe_edit: o.safe_edit,
            names: o.names,
            durations: o.durations,
            status: o.status,
            speed_keyframes: o.speed_keyframes,
            clip_view: o.clip_view,
            waveforms: o.waveforms,
            subtitle_tracks: o.subtitle_tracks,
            stacked_timelines: o.stacked_timelines,
            video_height: self.kind_row(TrackKind::Video),
            audio_height: self.kind_row(TrackKind::Audio),
            track_heights,
            fixed_at: o.fixed_at,
            non_rectified: o.non_rectified,
            full_waveforms: o.full_waveforms,
            waveform_borders: o.waveform_borders,
            waveform_style: o.waveform_style,
            waveform_zoom: o.waveform_zoom,
            boring: o.boring,
            boring_secs: o.boring_secs,
            jump_frames: o.jump_frames,
            minimize_subtitles: o.minimize_subtitles,
            exclusive_solo: o.exclusive_solo,
            multiview: o.multiview,
            layers: o.layers,
            layered: o.layered,
            preview_marks: o.preview_marks,
            selection_follows_playhead: o.selection_follows_playhead,
            flag_color: o.flag_color.clone(),
            hidden_flags: o.hidden_flags.clone(),
            scrollbar_mode: o.scrollbar_mode,
            offline_compare: self.viewer.offline_compare(),
        }
    }
}

pub(super) fn track_toggle_plan(
    p: &Project,
    sheet_id: &SheetId,
    kind: TrackKind,
    track: Option<usize>,
    auto_select: bool,
) -> (Vec<(TrackId, bool)>, String) {
    let kind_name = match kind {
        TrackKind::Video => "Video",
        _ => "Audio",
    };
    let current = |t: TrackView<'_>| if auto_select { t.auto_select } else { t.locked };
    if let Some(n) = track {
        let Some(t) = p
            .tracks(sheet_id)
            .iter()
            .find(|t| t.kind == kind && t.number() == n)
        else {
            return (Vec::new(), String::new());
        };
        let on = !current(t);
        let label = if auto_select {
            format!("Auto Select {}", t.place())
        } else if on {
            format!("Lock {}", t.place())
        } else {
            format!("Unlock {}", t.place())
        };
        return (vec![(t.id, on)], label);
    }
    let matching: Vec<TrackView<'_>> = p
        .tracks(sheet_id)
        .iter()
        .filter(|t| t.kind == kind)
        .collect();
    if matching.is_empty() {
        return (Vec::new(), String::new());
    }
    let on = !matching.iter().all(|t| current(*t));
    let change: Vec<(TrackId, bool)> = matching
        .into_iter()
        .filter(|t| current(*t) != on)
        .map(|t| (t.id, on))
        .collect();
    let label = if auto_select {
        let what = if on { "On" } else { "Off" };
        format!("Auto Select {what} for {kind_name}")
    } else if on {
        format!("Lock All {kind_name} Tracks")
    } else {
        format!("Unlock All {kind_name} Tracks")
    };
    (change, label)
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn open_marker(&mut self, id: MarkerId, p: &Project, sheet_id: &SheetId) {
        if let Some(k) = p.marker(sheet_id, id) {
            self.marker_dialog = Some(MarkerDialog {
                id,
                name: k.name.clone(),
                note: k.note.clone(),
                keywords: k.keywords.join(", "),
                color: k.color.clone(),
            });
        }
    }

    pub(crate) fn selected_edit_points(
        &self,
        p: Option<&Project>,
        sheet_id: &SheetId,
    ) -> (
        Option<crate::bridge::EditPoint>,
        Vec<crate::bridge::EditPoint>,
    ) {
        let point = |e: EditSel| {
            let track = p.and_then(|p| p.tracks(sheet_id).place_of(e.track))?;
            Some(crate::bridge::EditPoint {
                at: e.at,
                track,
                side: e.side.into(),
            })
        };
        let mut all = self.selected_edits();
        all.sort_by_key(|e| {
            let t = p.and_then(|p| p.tracks(sheet_id).by_id(e.track));
            (
                e.at,
                t.is_some_and(|t| t.kind == TrackKind::Audio),
                t.map_or(usize::MAX, |t| t.number()),
            )
        });
        (
            self.edit.and_then(point),
            all.into_iter().filter_map(point).collect(),
        )
    }
}
