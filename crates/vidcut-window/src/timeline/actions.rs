use crate::bridge::{GuiChange, GuiState, Snapshot, Strips};
use crate::shortcuts::Fired;
use crate::theme;
use crate::timeline::Side;
use crate::timeline::gesture::Gesture;
use crate::timeline::stacked::StackedTimelines;
use crate::timeline::tools::Dynamic;
use crate::timeline::{ActiveDrag, Board, EditSel, Options, TimelineView};
use crate::workspace::Workspace;
use crate::workspace::follow_selection;
use eframe::egui;
use eframe::egui::RichText;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use std::collections::HashSet;
use vidcut_commands::EditTool;
use vidcut_commands::Page;
use vidcut_project::lookup;
use vidcut_project::lookup::implied::Implied;
use vidcut_project::model::AudioTransition;
use vidcut_project::model::MediaId;
use vidcut_project::model::PictureTransition;
use vidcut_project::model::Project;
use vidcut_project::model::SheetId;
use vidcut_project::model::TimelineId;
use vidcut_settings::shortcuts::Action;
use vidcut_settings::shortcuts::Bindings;

impl Workspace {
    pub(crate) fn dissolve_target(&self) -> Value {
        use crate::timeline::Side;
        match self.timeline.edit {
            Some(e) => {
                let align = match e.side {
                    Side::Out => "end",
                    Side::In => "start",
                    Side::Both | Side::Audio => "center",
                };
                let track = self
                    .project()
                    .and_then(|p| p.tracks(&self.shown_sheet()).place_of(e.track))
                    .unwrap_or_else(|| e.track.to_string());
                json!({
                    "at": e.at,
                    "track": track,
                    "align": align,
                    "picture": e.side != Side::Audio,
                })
            }
            None => json!({
                "at": self.snap.timeline.position,
                "clips": self.snap.selection.clips,
            }),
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

    pub(super) fn source_tracks_to(&self, source: &mut Value, target: Option<&str>) {
        let Some(p) = self.project() else {
            return;
        };
        let id = |key: &str| {
            source
                .get(key)
                .and_then(|v| TimelineId::deserialize(v).ok())
        };
        let shape = if let Some(m) = source
            .get("media")
            .and_then(|m| MediaId::deserialize(m).ok())
        {
            p.media(m)
                .map(|m| (m.info.video.is_some(), m.info.sound_tracks().len()))
        } else if let Some(k) = id("compound") {
            p.pooled_compound(k)
                .filter(|_| !self.snap.decompose_on_edit)
                .map(|k| {
                    (
                        k.has_picture() || !k.has_sound(),
                        usize::from(k.has_sound()),
                    )
                })
        } else if let Some(t) = id("timeline") {
            p.played(t)
                .filter(|_| !self.snap.decompose_on_edit)
                .map(|k| {
                    (
                        k.has_picture() || !k.has_sound(),
                        usize::from(k.has_sound()),
                    )
                })
        } else if source.get("generator").is_some() || source.get("adjustment").is_some() {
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
            source["source_tracks"] = json!(tracks);
        }
    }

    pub(crate) fn edit_from(&mut self, sheet_id: &SheetId, method: &str, sources: Vec<Value>) {
        if self.active_tab_empty() {
            return;
        }
        let playhead = self.snap.timeline.position;
        let multi = self.multi_on();
        let cut = self.desk.page == Page::Cut;
        let edit = self.desk.page == Page::Edit;
        let with_position = |mut s: Value| {
            match method {
                "edit.smart_insert" => s["playhead"] = json!(playhead),
                "edit.insert" => {
                    s["at"] = json!(playhead);
                    s["use_marks"] = json!(true);
                    if edit {
                        s["across"] = json!(true);
                    }
                }
                "edit.append" if edit => s["across"] = json!(true),
                "edit.overwrite"
                | "edit.ripple_overwrite"
                | "edit.fit_to_fill"
                | "edit.replace_clip" => s["at"] = json!(playhead),
                "edit.place_on_top" => {
                    s["at"] = json!(playhead);
                    s["to_edit"] = json!(cut);
                }
                "edit.source_overwrite" => {
                    s["at"] = json!(playhead);
                    if multi {
                        s["grid"] = json!(true);
                    } else if s.get("generator").is_none()
                        && let Some(params) = s.as_object_mut()
                    {
                        params.remove("range");
                    }
                }
                _ => {}
            }
            s
        };
        let target = self
            .timeline
            .target
            .filter(|_| {
                !matches!(
                    method,
                    "edit.append" | "edit.place_on_top" | "edit.source_overwrite"
                )
            })
            .and_then(|id| {
                self.project()
                    .and_then(|p| p.tracks(sheet_id).by_id(id))
                    .filter(|t| !t.is_main())
                    .map(|t| t.place())
            });
        let sources: Vec<Value> = sources
            .into_iter()
            .map(|mut s| {
                self.timeline.only_toggles(&mut s);
                self.source_tracks_to(&mut s, target.as_deref());
                if let Some(t) = &target {
                    s["track"] = json!(t);
                }
                s
            })
            .collect();
        match sources.len() {
            0 if self.sync_grid_on() => self.say("Select a Camera First"),
            0 => self.say("Open a clip or select pool media first"),
            1 => self.send(
                method,
                with_position(sources.into_iter().next().expect("one")),
            ),
            _ if method == "edit.append" || method == "edit.source_overwrite" => {
                let last = sources.len() - 1;
                let commands: Vec<Value> = sources
                    .into_iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let mut params = with_position(s);
                        if method == "edit.source_overwrite" && i < last {
                            params["keep_marks"] = json!(true);
                        }
                        json!({ "method": method, "params": params })
                    })
                    .collect();
                let action = method.trim_start_matches("edit.").replace('_', " ");
                let label = format!("{action} {} clips", commands.len());
                self.send("apply", json!({ "commands": commands, "label": label }));
            }
            _ => self.send(
                method,
                with_position(sources.into_iter().next().expect("one")),
            ),
        }
    }

    pub(crate) fn undo_keys(&mut self, fired: &Fired) {
        if fired.pressed(Action::Undo) {
            match &mut self.timeline.silence {
                Some(d) => d.undo(),
                None => self.send("history.undo", json!({})),
            }
        }
        if fired.pressed(Action::Redo) {
            match &mut self.timeline.silence {
                Some(d) => d.redo(),
                None => self.send("history.redo", json!({})),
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
        let Some(key) = self.project().map(|p| crate::timeline::FollowKey {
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
            self.send("selection.set", json!({ "clips": clips, "cues": [] }));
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
                        crate::timeline::gesture::Gesture::Trim { clip, ripple, .. }
                        | crate::timeline::gesture::Gesture::RateStretch { clip, ripple, .. } => {
                            Some((*clip, *ripple))
                        }
                        _ => None,
                    }),
                self.project(),
            ) {
                (Some((clip, how)), Some(p)) => {
                    let eff = crate::timeline::gesture::effective_ripple(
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
                        crate::timeline::edits::Ripple::Off => false,
                        crate::timeline::edits::Ripple::Across => true,
                        crate::timeline::edits::Ripple::Setting => {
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

    pub(crate) fn selected_transition_params(&self, kind: &PictureTransition) -> Option<Value> {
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
        params["transition"] = json!(kind);
        params["sound"] = json!(false);
        Some(params)
    }

    pub(crate) fn selected_audio_transition_params(&self, kind: AudioTransition) -> Option<Value> {
        if self.timeline.edit.is_none() && self.snap.selection.clips.is_empty() {
            return None;
        }
        let mut params = self.dissolve_target();
        params["picture"] = json!(false);
        params["sound"] = json!(true);
        params["audio_transition"] = json!(kind);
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
            self.options.save();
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
        crate::tiles::begin_frame(strips, (render, &mut self.board), p, thumbs);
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
            GuiChange::Target(t) => {
                self.target = Some(t);
            }
            GuiChange::EditTool(tool) => self.tool = tool,
            other => return Some(other),
        }
        None
    }

    pub(crate) fn state(&self, p: Option<&Project>, sheet_id: &SheetId, s: &mut GuiState) {
        s.edit_tool = self.tool;
        s.target = self
            .target
            .and_then(|id| p?.tracks(sheet_id).place_of(id))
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
        let exists = |e: &EditSel| crate::timeline::edit_exists(p, sheet_id, e);
        if !self.selected_edits().iter().all(exists) {
            self.edit = self.edit.filter(exists);
            self.edits.retain(exists);
            self.dynamic = None;
        }
        self.gap = self.gap.filter(|&(track, a, b)| {
            p.tracks(sheet_id)
                .by_id(track)
                .is_some_and(|t| crate::timeline::gap_at(t, a) == Some((a, b)))
        });
    }

    fn hold_tools(&mut self, bindings: &Bindings, fired: &Fired, input: &egui::InputState) {
        if self.drag.is_none() {
            for (action, tool) in [
                (Action::SelectionTool, EditTool::Selection),
                (Action::TrimTool, EditTool::Trim),
                (Action::BladeTool, EditTool::Blade),
            ] {
                if fired.struck(action) {
                    let held = crate::shortcuts::held_with_extras(bindings, input, action);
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
            } else if crate::shortcuts::held_with_extras(&bindings, input, hold.action) {
                self.timeline.tool_hold = Some(hold);
            } else {
                if hold.should_revert(std::time::Instant::now()) {
                    self.timeline.tool = hold.was;
                }
                self.timeline.tool_hold = None;
            }
        }
        if fired.struck(Action::ChangeSpeed) && !self.active_tab_empty() {
            if crate::shortcuts::held_with_extras(&bindings, input, Action::ChangeSpeed) {
                self.timeline.rate_stretch_hold = Some((std::time::Instant::now(), false));
            } else if !self.snap.selection.clips.is_empty() {
                self.trigger_change_speed(sheet_id);
            }
        }
        if let Some((pressed, mut acted)) = self.timeline.rate_stretch_hold {
            acted = acted
                || matches!(
                    self.timeline.drag.as_ref().map(|d| &d.drag.gesture),
                    Some(crate::timeline::gesture::Gesture::RateStretch { .. })
                );
            if input.key_pressed(egui::Key::Escape) {
                self.timeline.rate_stretch_hold = None;
            } else if crate::shortcuts::held_with_extras(&bindings, input, Action::ChangeSpeed) {
                self.timeline.rate_stretch_hold = Some((pressed, acted));
            } else {
                self.timeline.rate_stretch_hold = None;
                if !acted
                    && pressed.elapsed() < crate::timeline::ToolHold::THRESHOLD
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

impl crate::timeline::TimelineView {
    pub(crate) fn only_toggles(&self, source: &mut Value) {
        if self.video_only {
            source["video_only"] = json!(true);
        }
        if self.audio_only {
            source["audio_only"] = json!(true);
        }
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
            o.save();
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
