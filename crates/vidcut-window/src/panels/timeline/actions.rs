use crate::bridge::{GuiChange, GuiState, Snapshot, Strips};
use crate::controls::theme;
use crate::frame::shortcuts::Fired;
use crate::frame::workspace::Workspace;
use crate::frame::workspace::follow_selection;
use crate::panels::timeline::Side;
use crate::panels::timeline::gesture::Gesture;
use crate::panels::timeline::stacked::StackedTimelines;
use crate::panels::timeline::tools::Dynamic;
use crate::panels::timeline::{ActiveDrag, Board, EditSel, Options, TimelineView};
use eframe::egui;
use eframe::egui::RichText;
use std::collections::HashSet;
use vidcut_commands::{
    ClipRef, EditCommand, EditDissolve, EditInsert, EditOverwrite, EditPlaceOnTop,
    EditRippleOverwrite, EditSmartInsert, EditSourceOverwrite, EditTool, HistoryRedo, HistoryUndo,
    OneOrMany, Page, ProjectCommand, Request, SelectionSet, SourceParams, TimelineCommand,
    TimelineRef, TrackRef,
};
use vidcut_project::lookup;
use vidcut_project::lookup::implied::Implied;
use vidcut_project::model::{
    Align, AudioTransition, MediaId, PictureTransition, Project, SheetId, TrackId, TrackSlot,
};
use vidcut_project::time::TimeSpec;
use vidcut_settings::shortcuts::{Action, Bindings};

pub(crate) struct EditSource {
    pub(crate) source: SourceParams,
    pub(crate) keep_marks: bool,
    pub(crate) source_at: Option<TimeSpec>,
}

impl From<SourceParams> for EditSource {
    fn from(source: SourceParams) -> Self {
        Self {
            source,
            keep_marks: false,
            source_at: None,
        }
    }
}

impl Workspace {
    pub(crate) fn dissolve_target(&self) -> EditDissolve {
        use crate::panels::timeline::Side;
        if let Some(e) = self.timeline.edit
            && self
                .project()
                .is_some_and(|p| p.tracks(&self.shown_sheet()).by_id(e.track).is_some())
        {
            let align = match e.side {
                Side::Out => Align::End,
                Side::In => Align::Start,
                Side::Both | Side::Audio => Align::Center,
            };
            return EditDissolve {
                at: Some(TimeSpec::Frames(e.at)),
                track: Some(TrackRef::Id(e.track)),
                align,
                picture: e.side != Side::Audio,
                ..EditDissolve::default()
            };
        }
        EditDissolve {
            at: Some(TimeSpec::Frames(self.snap.timeline.position)),
            clips: self
                .snap
                .selection
                .clips
                .iter()
                .copied()
                .map(ClipRef::Id)
                .collect(),
            ..EditDissolve::default()
        }
    }

    pub(crate) fn preview_mark(
        &self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> Option<(MediaId, Implied)> {
        self.implied_mark(p, sheet_id)
            .filter(|_| self.timeline.options.preview_marks)
    }

    pub(super) fn source_tracks_to(
        &self,
        sheet_id: &SheetId,
        source: &mut SourceParams,
        target: Option<TrackSlot>,
    ) {
        let Some(p) = self.project() else {
            return;
        };
        let shape = if let Some(m) = source.media {
            p.media(m)
                .map(|m| (m.info.video.is_some(), m.info.sound_tracks().len()))
        } else if let Some(TimelineRef::Id(k)) = source.compound {
            p.pooled_compound(k)
                .filter(|_| !self.snap.decompose_on_edit)
                .map(|k| {
                    (
                        k.has_picture() || !k.has_sound(),
                        usize::from(k.has_sound()),
                    )
                })
        } else if let Some(TimelineRef::Id(t)) = source.timeline {
            p.played(t)
                .filter(|_| !self.snap.decompose_on_edit)
                .map(|k| {
                    (
                        k.has_picture() || !k.has_sound(),
                        usize::from(k.has_sound()),
                    )
                })
        } else if source.generator.is_some() || source.adjustment {
            Some((true, 0))
        } else {
            None
        };
        let Some((picture, sounds)) = shape else {
            return;
        };
        let rows = self.timeline.source_controls.rows_of(
            picture,
            sounds,
            self.timeline.audio_only,
            target,
        );
        let tracks = self.timeline.source_controls.edit_tracks(picture, &rows);
        if !tracks.is_empty() {
            source.source_tracks = tracks
                .into_iter()
                .map(|(k, v)| {
                    let v = v.map(|r| match r {
                        TrackRef::Slot(slot) => p
                            .tracks(sheet_id)
                            .id_of_slot(slot)
                            .map_or(TrackRef::Slot(slot), TrackRef::Id),
                        other => other,
                    });
                    (k, v)
                })
                .collect();
        }
    }

    pub(crate) fn edit_from(&mut self, sheet_id: &SheetId, method: &str, sources: Vec<EditSource>) {
        if self.active_tab_empty() {
            return;
        }
        let playhead = self.snap.timeline.position;
        let multi = self.multi_on();
        let cut = self.desk.page == Page::Cut;
        let edit = self.desk.page == Page::Edit;
        let build = |mut item: EditSource, force_keep_marks: bool| -> Request {
            let keep_marks = item.keep_marks || force_keep_marks;
            Request::Edit(match method {
                "edit.smart_insert" => EditCommand::EditSmartInsert(EditSmartInsert {
                    source: item.source,
                    ..EditSmartInsert::new(TimeSpec::Frames(playhead))
                }),
                "edit.insert" => EditCommand::EditInsert(EditInsert {
                    source: item.source,
                    at: TimeSpec::Frames(playhead),
                    use_marks: true,
                    across: edit,
                    gap: false,
                }),
                "edit.append" => EditCommand::EditAppend {
                    source: item.source,
                    keep_marks,
                    across: edit,
                },
                "edit.overwrite" => EditCommand::EditOverwrite(EditOverwrite {
                    source: item.source,
                    at: Some(TimeSpec::Frames(playhead)),
                    ..EditOverwrite::default()
                }),
                "edit.ripple_overwrite" => EditCommand::EditRippleOverwrite(EditRippleOverwrite {
                    source: item.source,
                    at: Some(TimeSpec::Frames(playhead)),
                    keep_marks,
                    ..EditRippleOverwrite::default()
                }),
                "edit.fit_to_fill" => EditCommand::EditFitToFill {
                    source: item.source,
                    at: Some(TimeSpec::Frames(playhead)),
                },
                "edit.replace_clip" => EditCommand::EditReplaceClip {
                    source: item.source,
                    at: Some(TimeSpec::Frames(playhead)),
                    source_at: item.source_at.unwrap_or(TimeSpec::Frames(0)),
                },
                "edit.place_on_top" => EditCommand::EditPlaceOnTop(EditPlaceOnTop {
                    source: item.source,
                    at: Some(TimeSpec::Frames(playhead)),
                    to_edit: cut,
                    ..EditPlaceOnTop::default()
                }),
                "edit.source_overwrite" => {
                    if !multi && item.source.generator.is_none() {
                        item.source.range = None;
                    }
                    EditCommand::EditSourceOverwrite(EditSourceOverwrite {
                        source: item.source,
                        at: Some(TimeSpec::Frames(playhead)),
                        keep_marks,
                        grid: multi,
                        group: false,
                    })
                }
                other => panic!("unexpected edit method: {other}"),
            })
        };
        let target: Option<(TrackId, TrackSlot)> = (!matches!(
            method,
            "edit.append" | "edit.place_on_top" | "edit.source_overwrite"
        ))
        .then(|| {
            self.project()
                .and_then(|p| self.timeline.target(p, sheet_id))
                .map(|t| (t.id, TrackSlot::of(t)))
        })
        .flatten();
        let sources: Vec<EditSource> = sources
            .into_iter()
            .map(|mut s| {
                self.timeline.only_toggles(&mut s.source);
                self.source_tracks_to(sheet_id, &mut s.source, target.map(|(_, slot)| slot));
                if let Some((id, _)) = target {
                    s.source.track = Some(TrackRef::Id(id));
                }
                s
            })
            .collect();
        match sources.len() {
            0 if self.sync_grid_on() => self.say("Select a Camera First"),
            0 => self.say("Open a clip or select pool media first"),
            1 => self.send_request(build(sources.into_iter().next().expect("one"), false)),
            _ if method == "edit.append" || method == "edit.source_overwrite" => {
                let last = sources.len() - 1;
                let commands: Vec<Request> = sources
                    .into_iter()
                    .enumerate()
                    .map(|(i, s)| build(s, method == "edit.source_overwrite" && i < last))
                    .collect();
                let action = method.trim_start_matches("edit.").replace('_', " ");
                let label = format!("{action} {} clips", commands.len());
                self.send_request(Request::Project(ProjectCommand::Apply {
                    commands,
                    label: Some(label),
                }));
            }
            _ => self.send_request(build(sources.into_iter().next().expect("one"), false)),
        }
    }

    pub(crate) fn undo_keys(&mut self, fired: &Fired) {
        if fired.pressed(Action::Undo) {
            match &mut self.timeline.silence {
                Some(d) => d.undo(),
                None => self.send_request(Request::Project(ProjectCommand::HistoryUndo(
                    HistoryUndo::default(),
                ))),
            }
        }
        if fired.pressed(Action::Redo) {
            match &mut self.timeline.silence {
                Some(d) => d.redo(),
                None => self.send_request(Request::Project(ProjectCommand::HistoryRedo(
                    HistoryRedo::default(),
                ))),
            }
        }
    }

    pub(crate) fn sync_selection_follow(&mut self, sheet_id: &SheetId) {
        if !self.timeline.options.selection_follows_playhead
            || self.desk.page != Page::Edit
            || self.timeline.drag.is_some()
            || self.active_tab_empty()
        {
            self.timeline.follow_key = None;
            return;
        }
        let at = self.snap.timeline.position;
        let Some(key) = self.project().map(|p| crate::panels::timeline::FollowKey {
            timeline: p.place_timeline(),
            compound_depth: p.compound_path.len(),
            at,
            clip: lookup::beside::clip_at_playhead(p, sheet_id, at),
        }) else {
            self.timeline.follow_key = None;
            return;
        };
        let trimming = self.timeline.edit.is_some()
            || !self.timeline.edits.is_empty()
            || self.timeline.dynamic.is_some();
        let (next, clips) = follow_selection(self.timeline.follow_key.as_ref(), key, trimming);
        self.timeline.follow_key = next;
        if let Some(clips) = clips
            && clips != *self.snap.selection.clips
        {
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::Many(
                        clips.into_iter().map(ClipRef::Id).collect(),
                    )),
                    cues: Some(OneOrMany::Many(Vec::new())),
                    ..SelectionSet::default()
                },
            )));
        }
    }

    pub(crate) fn status_modes(&self, sheet_id: &SheetId, ui: &mut egui::Ui) -> egui::Response {
        let colors = theme::colors();
        let chip = |ui: &mut egui::Ui, label: String, active: bool| {
            let text = RichText::new(label).small().color(if active {
                colors.text
            } else {
                colors.text_dim
            });
            egui::Frame::NONE
                .fill(if active {
                    colors.accent.gamma_multiply(0.35)
                } else {
                    colors.panel
                })
                .corner_radius(3.0)
                .inner_margin(egui::Margin::symmetric(5, 1))
                .show(ui, |ui| ui.label(text));
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if self.timeline.rate_stretch_hold.is_some() {
                chip(ui, "Rate Stretch".to_string(), true);
            } else if self.desk.page == Page::Edit {
                let held = self.timeline.tool_hold.is_some();
                let name = match self.timeline.tool {
                    EditTool::Selection => "Select",
                    EditTool::Trim => "Trim",
                    EditTool::Blade => "Blade",
                };
                let label = match held {
                    true => format!("{name} (Hold)"),
                    false => name.to_string(),
                };
                chip(ui, label, held);
            }
            let (ripple_on, ripple_accent) = match (
                self.timeline
                    .drag
                    .as_ref()
                    .and_then(|d| match &d.drag.gesture {
                        crate::panels::timeline::gesture::Gesture::Trim {
                            clip, ripple, ..
                        }
                        | crate::panels::timeline::gesture::Gesture::RateStretch {
                            clip,
                            ripple,
                            ..
                        } => Some((*clip, *ripple)),
                        _ => None,
                    }),
                self.project(),
            ) {
                (Some((clip, how)), Some(p)) => {
                    let eff = crate::panels::timeline::gesture::effective_ripple(
                        p,
                        how,
                        self.timeline.ripple_flipped,
                    );
                    let on = eff.rippling(p, sheet_id, clip);
                    let base = p.settings.ripple_on;
                    (on, self.timeline.ripple_flipped || on != base)
                }
                _ => {
                    let base = match self.trim_ripple() {
                        crate::panels::timeline::edits::Ripple::Off => false,
                        crate::panels::timeline::edits::Ripple::Across => true,
                        crate::panels::timeline::edits::Ripple::Setting => {
                            self.project().is_some_and(|p| p.settings.ripple_on)
                        }
                    };
                    (
                        base != self.timeline.ripple_flipped,
                        self.timeline.ripple_flipped,
                    )
                }
            };
            if ripple_on {
                chip(ui, "Ripple".to_string(), ripple_accent);
            }
            if self.timeline.snapping() {
                chip(ui, "Snap".to_string(), self.timeline.snap_flipped);
            }
            if self.linked_selection() {
                chip(ui, "Linked".to_string(), false);
            }
            let n = self.snap.selection.ranges.len();
            if n > 0 {
                let label = match n {
                    1 => "1 Range".to_string(),
                    n => format!("{n} Ranges"),
                };
                chip(ui, label, true);
            }
        })
        .response
    }

    pub(crate) fn selected_transition_params(
        &self,
        kind: &PictureTransition,
    ) -> Option<EditDissolve> {
        let audio = self.timeline.edit.is_some_and(|e| {
            e.side == Side::Audio
                || self
                    .project()
                    .and_then(|p| p.tracks(&self.shown_sheet()).by_id(e.track))
                    .is_some_and(|t| t.kind == vidcut_project::model::TrackKind::Audio)
        });
        let none = self.timeline.edit.is_none() && self.snap.selection.clips.is_empty();
        if audio || none {
            return None;
        }
        let mut params = self.dissolve_target();
        params.transition = kind.clone();
        params.sound = false;
        Some(params)
    }

    pub(crate) fn selected_audio_transition_params(
        &self,
        kind: AudioTransition,
    ) -> Option<EditDissolve> {
        if self.timeline.edit.is_none() && self.snap.selection.clips.is_empty() {
            return None;
        }
        let mut params = self.dissolve_target();
        params.picture = false;
        params.sound = true;
        params.audio_transition = Some(kind);
        Some(params)
    }
}

impl TimelineView {
    pub(crate) fn options(&self) -> &Options {
        &self.options
    }

    pub(crate) fn change_options(&mut self, change: impl FnOnce(&mut Options)) {
        let before = self.options.clone();
        change(&mut self.options);
        if self.options != before {
            super::save_options(&self.options);
        }
    }

    pub(crate) fn swap_options(&mut self, options: Options) -> Options {
        std::mem::replace(&mut self.options, options)
    }

    pub(crate) fn set_board(&mut self, board: Board) {
        self.board = board;
    }

    pub(crate) fn begin_tiles(
        &mut self,
        (strips, render): (&mut dyn Strips, &eframe::egui_wgpu::RenderState),
        p: Option<&Project>,
        thumbs: &HashSet<MediaId>,
    ) {
        crate::controls::tiles::begin_frame(strips, (render, &mut self.board), p, thumbs);
    }

    pub(crate) fn drag(&self) -> Option<&ActiveDrag> {
        self.drag.as_ref()
    }

    pub(crate) fn move_press(&mut self, to: impl Fn(egui::Pos2) -> egui::Pos2) {
        if let Some(d) = &mut self.drag {
            d.drag.press = to(d.drag.press);
        }
    }

    pub(crate) fn drag_is_source_clip(&mut self) {
        if let Some(d) = &mut self.drag {
            d.drag.from_source_clip = true;
        }
    }

    pub(crate) fn dynamic(&self) -> Option<&Dynamic> {
        self.dynamic.as_ref()
    }

    pub(crate) fn edit(&self) -> Option<EditSel> {
        self.edit
    }

    pub(crate) fn end_trim(&mut self, strips: bool) {
        if self.edit.is_none() {
            self.trim_anchor = None;
        }
        if strips {
            self.strip_drag = None;
        }
    }

    pub(crate) fn leave_page(&mut self, from: Page, to: Page) {
        self.gap = None;
        if (from == Page::Audio) != (to == Page::Audio) {
            self.rows_lift = if to == Page::Audio { f32::MAX } else { 0.0 };
        }
    }

    pub(crate) fn forget_copied_keys(&mut self) {
        self.keys_copied = None;
    }

    pub(crate) fn shows(&self, project: Option<&std::path::PathBuf>) -> bool {
        self.project.as_ref() == project
    }

    pub(crate) fn stripe_steps(&self) -> Option<(bool, bool)> {
        (self.silence.as_ref()).map(|d| (d.can_undo(), d.can_redo()))
    }

    pub(crate) fn step_stripes(&mut self, redo: bool) -> bool {
        match (&mut self.silence, redo) {
            (Some(d), false) => d.undo(),
            (Some(d), true) => d.redo(),
            (None, _) => return false,
        }
        true
    }

    pub(crate) fn stacked(&self) -> &StackedTimelines {
        &self.stacked
    }

    pub(crate) fn set_weights(&mut self, weights: Vec<f32>) {
        self.stacked.weights = weights;
    }

    pub(crate) fn unhighlight(&mut self) {
        self.stacked.highlighted_timeline = None;
    }

    pub(crate) fn vca_height(&self) -> Option<f32> {
        self.vca_tracks.panel_height
    }

    pub(crate) fn set_vca_height(&mut self, height: Option<f32>) {
        self.vca_tracks.panel_height = height;
    }

    pub(crate) fn change(&mut self, change: GuiChange) -> Option<GuiChange> {
        match change {
            GuiChange::Deselect => self.set_edit(None),
            GuiChange::EditTool(tool) => self.tool = tool,
            other => return Some(other),
        }
        None
    }

    pub(crate) fn state(&self, p: Option<&Project>, sheet_id: &SheetId, s: &mut GuiState) {
        s.edit_tool = self.tool;
        s.target = p
            .and_then(|p| self.target(p, sheet_id))
            .map(|t| t.place())
            .unwrap_or_else(|| vidcut_project::model::MAIN.into());
        s.automation_pencil = self.automation.pencil;
    }

    fn follow(&mut self, sheet_id: &SheetId, snap: &Snapshot) -> bool {
        let sel = &snap.selection;
        if sel.clips != self.chosen.0 || sel.cues != self.chosen.1 {
            if !sel.clips.is_empty() || !sel.cues.is_empty() {
                self.set_edit(None);
            }
            self.chosen = (sel.clips.clone(), sel.cues.clone());
        }
        let tracks = snap.project().map_or(0, |p| p.tracks(sheet_id).len());
        if tracks < self.tracks {
            self.set_edit(None);
            self.dynamic = None;
        }
        self.tracks = tracks;
        let rev = snap.project().map_or(0, |p| p.rev);
        let changed = rev != self.rev;
        if changed {
            self.rev = rev;
            self.delete_track = None;
        }
        changed
    }

    fn keep_existing(&mut self, p: &Project, sheet_id: &SheetId) {
        let exists = |e: &EditSel| crate::panels::timeline::edit_exists(p, sheet_id, e);
        if !self.selected_edits().iter().all(exists) {
            self.edit = self.edit.filter(exists);
            self.edits.retain(exists);
            self.dynamic = None;
        }
        self.gap = self.gap.filter(|&(track, a, b)| {
            p.tracks(sheet_id)
                .by_id(track)
                .is_some_and(|t| crate::panels::timeline::gap_at(t, a) == Some((a, b)))
        });
        if let Some(&id) = self.targets.get(sheet_id)
            && p.tracks(sheet_id).by_id(id).is_none_or(|t| t.is_main())
        {
            self.targets.remove(sheet_id);
        }
        self.enlarged = self
            .enlarged
            .filter(|&id| p.tracks(sheet_id).by_id(id).is_some());
    }

    fn hold_tools(&mut self, bindings: &Bindings, fired: &Fired, input: &egui::InputState) {
        if self.drag.is_none() {
            for (action, tool) in [
                (Action::SelectionTool, EditTool::Selection),
                (Action::TrimTool, EditTool::Trim),
                (Action::BladeTool, EditTool::Blade),
            ] {
                if fired.struck(action) {
                    let held = crate::frame::shortcuts::held_with_extras(bindings, input, action);
                    self.tool_hold = held.then(|| super::ToolHold {
                        action,
                        was: self.tool_hold.map_or(self.tool, |h| h.was),
                        pressed: std::time::Instant::now(),
                        acted: false,
                    });
                    self.tool = tool;
                }
            }
        }
    }
}

impl Workspace {
    pub(crate) fn follow_project(&mut self, sheet_id: &SheetId) {
        if self.timeline.follow(sheet_id, &self.snap)
            && let Some(p) = self.shown_project()
        {
            self.timeline.keep_existing(&p, sheet_id);
        }
    }

    pub(crate) fn tool_keys(
        &mut self,
        sheet_id: &SheetId,
        fired: &Fired,
        input: &egui::InputState,
    ) {
        let bindings = self.snap.bindings.clone();
        if self.desk.page == Page::Edit {
            self.timeline.hold_tools(&bindings, fired, input);
        }
        if let Some(mut hold) = self.timeline.tool_hold {
            hold.acted = hold.acted || self.timeline.drag.is_some();
            if input.key_pressed(egui::Key::Escape) {
                self.timeline.tool = hold.was;
                self.timeline.tool_hold = None;
            } else if crate::frame::shortcuts::held_with_extras(&bindings, input, hold.action) {
                self.timeline.tool_hold = Some(hold);
            } else {
                if hold.should_revert(std::time::Instant::now()) {
                    self.timeline.tool = hold.was;
                }
                self.timeline.tool_hold = None;
            }
        }
        if fired.struck(Action::ChangeSpeed) && !self.active_tab_empty() {
            if crate::frame::shortcuts::held_with_extras(&bindings, input, Action::ChangeSpeed) {
                self.timeline.rate_stretch_hold = Some((std::time::Instant::now(), false));
            } else if !self.snap.selection.clips.is_empty() {
                self.trigger_change_speed(sheet_id);
            }
        }
        if let Some((pressed, mut acted)) = self.timeline.rate_stretch_hold {
            acted = acted
                || matches!(
                    self.timeline.drag.as_ref().map(|d| &d.drag.gesture),
                    Some(crate::panels::timeline::gesture::Gesture::RateStretch { .. })
                );
            if input.key_pressed(egui::Key::Escape) {
                self.timeline.rate_stretch_hold = None;
            } else if crate::frame::shortcuts::held_with_extras(
                &bindings,
                input,
                Action::ChangeSpeed,
            ) {
                self.timeline.rate_stretch_hold = Some((pressed, acted));
            } else {
                self.timeline.rate_stretch_hold = None;
                if !acted
                    && pressed.elapsed() < crate::panels::timeline::ToolHold::THRESHOLD
                    && !self.snap.selection.clips.is_empty()
                {
                    self.trigger_change_speed(sheet_id);
                }
            }
        }
    }
}

impl TimelineView {
    pub(crate) fn new(options: Options) -> Self {
        Self {
            options,
            ..Self::default()
        }
    }
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn only_toggles(&self, source: &mut SourceParams) {
        if self.video_only {
            source.video_only = true;
        }
        if self.audio_only {
            source.audio_only = true;
        }
    }

    pub(crate) fn only_flags(&self) -> (bool, bool) {
        (self.video_only, self.audio_only)
    }

    pub(crate) fn release_tool_holds(&mut self) {
        if let Some(hold) = self.tool_hold.take()
            && hold.should_revert(std::time::Instant::now())
        {
            self.tool = hold.was;
        }
        self.rate_stretch_hold = None;
    }

    pub(crate) fn dragging_media(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| {
            matches!(
                d.drag.gesture,
                Gesture::Media { .. } | Gesture::Subtitles { .. }
            )
        })
    }

    pub(crate) fn dragged_bin(&self) -> Option<&str> {
        let Gesture::Bin { path } = &self.drag.as_ref()?.drag.gesture else {
            return None;
        };
        Some(path.as_str())
    }

    pub(crate) fn option_item(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        value: fn(&mut Options) -> &mut bool,
    ) -> bool {
        let o = &mut self.options;
        let changed = ui.checkbox(value(o), label).changed();
        if changed {
            super::save_options(o);
            ui.close();
        }
        changed
    }

    pub(crate) fn follow_playhead_item(&mut self, ui: &mut egui::Ui) {
        let label = "Selection Follows Playhead";
        if self.option_item(ui, label, |o| &mut o.selection_follows_playhead) {
            self.follow_key = None;
        }
    }
}
