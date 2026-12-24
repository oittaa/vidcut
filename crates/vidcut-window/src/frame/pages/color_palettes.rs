use crate::bridge;
use crate::controls::grade_target::grade_targets;
use crate::controls::number::Number;
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use crate::pages::color_page::graph::{ShotPlace, place_at, shot_of};
use crate::pages::color_page::model::{
    Change, ChangeValue, Graded, LANDING, LOAD_MEMORY_KEYS, MATTE_SHOT, MEMORY_KEYS, NODES_MENU,
    NodeAct, NodesItem, SHOT_STEP, WindowName, changed_corrector, correctors, curves_reset,
    differences, held, key_at, key_input_held, key_output_held, qualifier_held, with_corrector,
};
use crate::pages::color_page::palettes::graded_is_stale;
use crate::pages::color_page::qualifiers::{
    PRINTER_COLORS, frame_split, grade_target, key_input, key_inputted, key_mix_row, key_output,
    keyed, kind, matte_transform_changes, mixed, mixer_sets, primaries_body, printer_label,
    put_key_changes, put_key_input_changes, qualified, qualifier_body, qualifier_changes,
    qualifier_key, window_sets,
};
use crate::pages::color_page::wheels::{
    GradeChoice, grade_switch, layer_menu, palette_bar, slider,
};
use crate::panels::color::grade_windows::WindowAct;
use crate::panels::color::{grade_curves, grade_windows};
use egui::{Color32, Rect, Sense, Ui, Vec2};
use std::borrow::Cow;
use std::time::Instant;
use vidcut_commands::{
    ClipRef, ColorCommand, CurveHistogram, GradeChange, GradeClear, GradeNodeChange, GradePalette,
    GradeSet, GradeSizingChange, GradeWindowChange, GradeWindowPaste, GradeWindowSet, GuiPage,
    MediaCommand, OneOrMany, Page, PrimariesView, Request, SidecarAction, WindowCommand,
};
use vidcut_project::grade::{GradeLevel, GroupGrade};
use vidcut_project::lookup;
use vidcut_project::lookup::color_groups;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::model::PrinterColor;
use vidcut_project::model::{
    ClipId, Corrector, Grade, GradeNode, GradeTool, GradeWindow, MatteTransform, Picture, Project,
    Settings, Sizing, WindowKind,
};
use vidcut_project::model::{ColorGroupId, SheetId};
use vidcut_project::scopes::{CurveHistWanted, ShotsOf, ShotsWanted};
use vidcut_project::time::TimeSpec;
use vidcut_settings::preferences::printed;
use vidcut_settings::shortcuts::Action;

impl Workspace {
    pub(crate) fn graded_wanted(&self) -> Option<(ClipId, Picture)> {
        if self.desk.page != Page::Color {
            return None;
        }
        let h = self.color.graded().as_ref()?;
        let id = h.of.clip()?;
        let p = self.project()?;
        let c = p.clip(&p.open_sheet(), id)?;
        let mut picture = c.picture.as_deref().cloned().unwrap_or_default();
        bridge::ask().grade_checked(&h.grade).ok()?;
        let frame = p.frame_size();
        let group = c.color_group.and_then(|g| p.color_group(g));
        let side =
            |side| vidcut_project::grade::side_shown(p, group?, side, p.fps()).map(Cow::into_owned);
        let (mut pre, mut post) = (side(GroupGrade::Pre), side(GroupGrade::Post));
        match &h.of {
            GradeOf::Clip(_, layer) => {
                let was = picture.grade.take().unwrap_or_else(|| Grade::usual(frame));
                let grade = was.with_layer(*layer, h.grade.clone(), frame);
                picture.grade = (!grade.is_usual(frame)).then_some(grade);
            }
            GradeOf::Group(_, GroupGrade::Pre) => pre = Some(h.grade.clone()),
            GradeOf::Group(_, GroupGrade::Post) => post = Some(h.grade.clone()),
            GradeOf::Timeline => return None,
        }
        let own = picture.grade.take();
        picture.grade = vidcut_project::grade::around(None, own.as_ref(), post.as_ref(), frame);
        picture.pre_clip_grade = pre;
        Some((id, picture))
    }

    pub(crate) fn with_group(
        &self,
        sheet_id: &SheetId,
        (id, mut picture): (ClipId, Picture),
    ) -> (ClipId, Picture) {
        let p = self.project();
        if let Some((p, g)) = p.and_then(|p| {
            Some((
                p,
                vidcut_project::grade::acting(p, p.clip(sheet_id, id)?.clip)?,
            ))
        }) {
            let own = picture.grade.take();
            let side = |side| vidcut_project::grade::side_shown(p, g, side, p.fps());
            let post = side(GroupGrade::Post);
            picture.grade =
                vidcut_project::grade::around(None, own.as_ref(), post.as_deref(), p.frame_size());
            picture.pre_clip_grade = side(GroupGrade::Pre).map(Cow::into_owned);
        }
        (id, picture)
    }

    pub(crate) fn timeline_grade_wanted(&self) -> Option<Grade> {
        let h = self.color.graded().as_ref()?;
        let on = self.desk.page == Page::Color && h.of == GradeOf::Timeline;
        on.then(|| h.grade.clone())
    }

    pub(crate) fn set_grading(&mut self, sheet_id: &SheetId, level: GradeLevel) {
        if level != *self.color.grading() {
            *self.color.graded_mut() = None;
            *self.color.grading_mut() = level;
            self.sync_grade_preview(sheet_id);
        }
    }

    pub(crate) fn set_layer(&mut self, layer: usize) -> Result<(), String> {
        let count = self.layer_names().len();
        if !(1..=count).contains(&layer) {
            return Err(format!("The project has {count} node stack layers"));
        }
        if layer != *self.color.layer_mut() {
            *self.color.graded_mut() = None;
            *self.color.layer_mut() = layer;
        }
        Ok(())
    }

    pub(crate) fn layer_names(&self) -> Vec<String> {
        (self.project()).map_or_else(Settings::one_layer, |p| {
            p.settings.node_stack_layers.clone()
        })
    }

    pub(crate) fn shown_layer(&self) -> usize {
        (*self.color.layer()).clamp(1, self.layer_names().len())
    }

    pub(super) fn shot_place(&self, sheet_id: &SheetId, of: &GradeOf) -> ShotPlace {
        let first = ShotPlace {
            start: 0,
            stand_in: None,
        };
        let Some((p, c)) = self
            .project()
            .and_then(|p| Some((p, p.clip(sheet_id, of.clip()?)?)))
        else {
            return first;
        };
        let frame = p.frame_size();
        let own = c.picture.as_ref().and_then(|pic| pic.grade.as_ref());
        let group = vidcut_project::grade::acting(p, &c);
        let side = |side| vidcut_project::grade::side_shown(p, group?, side, p.fps());
        let (pre, post) = (side(GroupGrade::Pre), side(GroupGrade::Post));
        let (pre, post) = (pre.as_deref(), post.as_deref());
        let made = |post| {
            vidcut_project::grade::around(pre, own, post, frame)
                .unwrap_or_else(|| Grade::usual(frame))
        };
        let (before, whole) = (made(None), made(post));
        let layer = match of {
            GradeOf::Clip(_, layer) => *layer + usize::from(pre.is_some()),
            GradeOf::Group(_, GroupGrade::Pre) | GradeOf::Timeline => 1,
            GradeOf::Group(_, GroupGrade::Post) => return place_at(&whole, whole.layers.len() + 1),
        };
        match layer > 1 && before.layers.len() + 1 < layer {
            true => ShotPlace {
                start: 0,
                stand_in: before.stacked().output.map(|l| l.node).filter(|n| *n > 0),
            },
            false => place_at(&whole, layer),
        }
    }

    pub(crate) fn grade_choice(&self, sheet_id: &SheetId) -> GradeChoice {
        GradeChoice {
            level: self.shown_level(sheet_id),
            layer: self.shown_layer(),
            names: self.layer_names(),
            grouped: self.color_group(sheet_id).is_some(),
        }
    }

    pub(crate) fn color_group(&self, sheet_id: &SheetId) -> Option<ColorGroupId> {
        let p = self.project()?;
        let id = p.clip(sheet_id, self.color_clip()?)?.color_group?;
        p.color_group(id).map(|g| g.id)
    }

    pub(crate) fn shown_level(&self, sheet_id: &SheetId) -> GradeLevel {
        match *self.color.grading() {
            GradeLevel::PreClip | GradeLevel::PostClip if self.color_group(sheet_id).is_none() => {
                GradeLevel::Clip
            }
            level => level,
        }
    }

    pub(crate) fn switch_grade(&mut self, (level, layer): (GradeLevel, usize)) {
        let mut to = GuiPage::new(Page::Color);
        to.grade = Some(level);
        to.layer = Some(layer);
        self.send_request(Request::Window(WindowCommand::GuiPage(to)));
    }

    pub(crate) fn grade_shown(&self, sheet_id: &SheetId) -> Option<(GradeOf, String, Grade)> {
        let p = self.project()?;
        let level = self.shown_level(sheet_id);
        match level {
            GradeLevel::PreClip | GradeLevel::PostClip => {
                let id = self.color_clip()?;
                let side = level.group()?;
                let g = color_groups::of_clip(p, sheet_id, id).ok()?;
                let stored = vidcut_project::grade::side_shown(p, g, side, p.fps())
                    .map_or_else(|| Grade::usual(p.frame_size()), Cow::into_owned);
                Some((GradeOf::Group(id, side), g.name.clone(), stored))
            }
            GradeLevel::Clip => {
                let id = self.color_clip()?;
                let c = p.clip(sheet_id, id)?;
                let layer = self.shown_layer();
                let frame = p.frame_size();
                let whole = c.picture.as_ref().and_then(|pic| pic.grade.as_ref());
                let stored = whole.map_or_else(|| Grade::usual(frame), |g| g.layer(layer, frame));
                let name = p.clip_name(&c).unwrap_or_else(|| id.to_string());
                Some((GradeOf::Clip(id, layer), name, stored))
            }
            GradeLevel::Timeline => {
                if !p.compound_path.is_empty() {
                    return None;
                }
                let t = p.timeline()?;
                let stored = (t.grade.clone()).unwrap_or_else(Grade::empty);
                Some((GradeOf::Timeline, t.name.clone(), stored))
            }
        }
    }

    pub(crate) fn primaries_panel(&mut self, sheet_id: &SheetId, ui: &mut Ui, inner: f32) {
        let id = ui.scope_id().with("palette-height");
        let room = ui.available_rect_before_wrap();
        let tall = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(room.height());
        let full_id = ui.scope_id().with("primaries-height");
        let full = ui.data(|d| d.get_temp::<f32>(full_id));
        let mut side = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("color-keys-side")
                .max_rect(Rect::from_min_size(room.min, Vec2::new(room.width(), tall))),
        );
        let keys_panel = self
            .pages
            .panel_prep(
                &side,
                egui::Panel::right("color-keys"),
                "color-keys",
                false,
                380.0,
            )
            .min_size(220.0)
            .frame(egui::Frame::NONE);
        let keys = keys_panel
            .show(&mut side, |ui| self.grade_keys_panel(sheet_id, ui))
            .response
            .rect;
        self.pages.panel_note(&side, "color-keys", false, keys);
        let mut left = ui.new_child(egui::UiBuilder::new().id_salt("color-palette").max_rect(
            Rect::from_min_max(room.min, egui::pos2(keys.left(), room.bottom())),
        ));
        let cap = match (*self.color.palette_mut(), full) {
            (GradePalette::Primaries, _) | (_, None) => inner,
            (_, Some(h)) => h.min(inner),
        };
        egui::ScrollArea::vertical()
            .id_salt("primaries-scroll")
            .max_height(cap)
            .min_scrolled_height(cap)
            .auto_shrink([false, true])
            .show(&mut left, |ui| {
                let primaries = self.palette(sheet_id, ui);
                let drawn = ui.min_rect();
                match (primaries, full) {
                    (true, _) => ui.data_mut(|d| {
                        d.insert_temp(full_id, drawn.height());
                    }),
                    (false, Some(h)) => {
                        ui.expand_to_include_rect(Rect::from_min_size(drawn.min, Vec2::new(0.0, h)))
                    }
                    (false, None) => {}
                }
            });
        let palette = left.min_rect();
        if (palette.height() - tall).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(id, palette.height()));
            ui.ctx().request_repaint();
        }
        ui.advance_cursor_after_rect(palette);
        self.sync_picture_preview(sheet_id);
    }

    pub(crate) fn hold_grade(&mut self, sheet_id: &SheetId, of: &GradeOf, n: u32, grade: Grade) {
        *self.color.graded_mut() = Some(Graded {
            of: of.clone(),
            node: n,
            frame: self.grade_frame(sheet_id, of),
            at: self.snap.timeline.position,
            grade,
            join: false,
            sent: None,
        });
    }

    pub(crate) fn grade_frame(&self, sheet_id: &SheetId, of: &GradeOf) -> i64 {
        let at = self.snap.timeline.position;
        match of.clip() {
            Some(id) => (self.project())
                .and_then(|p| p.clip(sheet_id, id))
                .map_or(at, |c| c.content_at(at)),
            None => at,
        }
    }

    pub(crate) fn color_clip(&self) -> Option<ClipId> {
        let p = self.project()?;
        lookup::gallery::color_clip(p, &p.open_sheet(), self.snap.timeline.position)
    }

    pub(super) fn sizing_palette(&mut self, sheet_id: &SheetId, ui: &mut Ui) {
        let id = self.color_clip();
        let shown = (self.project()).zip(id).and_then(|(p, id)| {
            let c = p.clip(sheet_id, id)?;
            let s = c.picture.as_ref().and_then(|pic| pic.input_sizing.as_ref());
            let at = c.content_at(self.snap.timeline.position) as f64;
            let [w, h] = p.frame_size();
            Some((s.map_or_else(Sizing::default, |s| s.at(at)), (w, h)))
        });
        let mut picked = None;
        let mut reset = false;
        ui.horizontal(|ui| {
            ui.strong("Input Sizing");
            ui.separator();
            picked = palette_bar(ui, GradePalette::Sizing);
            ui.separator();
            if shown.is_some() {
                reset = ui.button("Reset").clicked();
            }
        });
        if let Some(p) = picked {
            let mut view = GuiPage::new(Page::Color);
            view.palette = Some(p);
            self.send_request(Request::Window(WindowCommand::GuiPage(view)));
        }
        let (Some(id), Some((values, size))) = (id, shown) else {
            ui.label("No Clip at the Playhead");
            return;
        };
        let at = self.snap.timeline.position;
        if reset {
            self.send_request(Request::Color(ColorCommand::GradeClear(GradeClear {
                target: vidcut_commands::GradeTargets {
                    clips: Some(OneOrMany::Many(vec![ClipRef::Id(id)])),
                    ..Default::default()
                },
                palette: Some(GradePalette::Sizing),
                at: Some(TimeSpec::Frames(at)),
                ..Default::default()
            })));
            return;
        }
        let change = crate::panels::pool::input_sizing::body(ui, &values, size);
        if change != GradeSizingChange::default() {
            self.send_request(Request::Color(ColorCommand::GradeSizingSet {
                clip: Some(ClipRef::Id(id)),
                at: Some(TimeSpec::Frames(at)),
                change,
            }));
        }
    }

    pub(super) fn camera_raw_palette(&mut self, sheet_id: &SheetId, ui: &mut Ui) {
        let id = self.color_clip();
        let shown = (self.project()).zip(id).and_then(|(p, id)| {
            let c = p.clip(sheet_id, id)?;
            let info = p
                .clip_media(&c)
                .and_then(|m| m.info.video.as_ref())
                .and_then(|v| v.raw.as_ref())?
                .clone();
            Some((p.settings.camera_raw.clone(), c.camera_raw.clone(), info))
        });
        let mut picked = None;
        let mut reset = false;
        let mut save_sidecar = false;
        let mut reload_sidecar = false;
        ui.horizontal(|ui| {
            ui.strong("Camera Raw");
            ui.separator();
            picked = palette_bar(ui, GradePalette::CameraRaw);
            ui.separator();
            if let Some((_, clip_raw, info)) = &shown {
                reset = ui
                    .add_enabled(clip_raw.is_some(), egui::Button::new("Reset"))
                    .clicked();
                if info.format == vidcut_project::camera_raw::RawFormat::BlackmagicRaw {
                    save_sidecar = ui.button("Update Sidecar").clicked();
                    reload_sidecar = ui.button("Reload Sidecar").clicked();
                }
            }
        });
        if let Some(p) = picked {
            let mut view = GuiPage::new(Page::Color);
            view.palette = Some(p);
            self.send_request(Request::Window(WindowCommand::GuiPage(view)));
        }
        let Some(id) = id else {
            ui.label("No Clip at the Playhead");
            return;
        };
        let Some((project_raw, clip_raw, info)) = shown else {
            ui.label("Not a Camera Raw Clip");
            return;
        };
        if reset {
            self.send_request(Request::Media(MediaCommand::RawReset {
                clips: Some(OneOrMany::Many(vec![ClipRef::Id(id)])),
            }));
            return;
        }
        if save_sidecar {
            self.send_request(Request::Media(MediaCommand::RawSidecar {
                clip: Some(ClipRef::Id(id)),
                action: SidecarAction::Save,
            }));
            return;
        }
        if reload_sidecar {
            self.send_request(Request::Media(MediaCommand::RawSidecar {
                clip: Some(ClipRef::Id(id)),
                action: SidecarAction::Reload,
            }));
            return;
        }
        let mut action = crate::panels::pool::camera_raw::ClipRawAction::default();
        egui::ScrollArea::vertical().show(ui, |ui| {
            action = crate::panels::pool::camera_raw::clip_controls(
                ui,
                "color-raw",
                &project_raw,
                clip_raw.as_ref(),
                &info,
                false,
            );
        });
        if let Some(raw) = action.changed {
            self.send_request(Request::Media(MediaCommand::RawSet {
                clips: Some(OneOrMany::Many(vec![ClipRef::Id(id)])),
                raw: Box::new(raw),
            }));
        }
    }

    fn settle_and_prune_graded(
        &mut self,
        sheet_id: &SheetId,
        ui: &Ui,
        of: &GradeOf,
        stored: &Grade,
    ) -> (Option<u32>, Grade, i64, i64) {
        self.settle_grade(sheet_id, of, stored);
        let node = self.color.current_grade_node(stored);
        let frame = self.grade_frame(sheet_id, of);
        if let Some(h) = self.color.graded()
            && graded_is_stale(h, of, stored, node, frame, Instant::now())
        {
            *self.color.graded_mut() = None;
        }
        if self
            .color
            .graded()
            .as_ref()
            .is_some_and(|h| h.sent.is_some())
        {
            ui.ctx().request_repaint_after(LANDING);
        }
        let (grade, frame, at) = match self.color.graded() {
            Some(h) => (h.grade.clone(), h.frame, h.at),
            None => (stored.clone(), frame, self.snap.timeline.position),
        };
        (node, grade, frame, at)
    }

    fn clear_stale_graded(&mut self, sheet_id: &SheetId, ui: &Ui) {
        if self.color.graded_mut().is_some() {
            match self.grade_shown(sheet_id) {
                Some((of, _, stored)) => {
                    self.settle_and_prune_graded(sheet_id, ui, &of, &stored);
                }
                None => *self.color.graded_mut() = None,
            }
        }
    }

    pub(super) fn palette(&mut self, sheet_id: &SheetId, ui: &mut Ui) -> bool {
        if *self.color.palette_mut() == GradePalette::CameraRaw {
            self.clear_stale_graded(sheet_id, ui);
            self.camera_raw_palette(sheet_id, ui);
            return false;
        }
        if *self.color.palette_mut() == GradePalette::Sizing {
            self.clear_stale_graded(sheet_id, ui);
            self.sizing_palette(sheet_id, ui);
            return false;
        }
        let level = self.shown_level(sheet_id);
        let choice = self.grade_choice(sheet_id);
        let mut picked = None;
        let Some((of, name, stored)) = self.grade_shown(sheet_id) else {
            *self.color.graded_mut() = None;
            ui.horizontal(|ui| {
                ui.label(match level {
                    GradeLevel::Timeline => "No Timeline",
                    _ => "No Clip at the Playhead",
                });
                picked = grade_switch(ui, &choice);
            });
            if let Some(l) = picked {
                self.switch_grade(l);
            }
            return false;
        };
        let (node, grade, frame, at) = self.settle_and_prune_graded(sheet_id, ui, &of, &stored);
        let Some((n, g)) = node.and_then(|n| Some((n, held(&grade, n, frame)?.clone()))) else {
            let mixer = node.filter(|n| grade.node(*n).is_some_and(GradeNode::takes_keys));
            if let Some(n) = mixer {
                let stored_grade = (&stored, &grade);
                self.key_mixer_palette(
                    sheet_id,
                    ui,
                    (&of, &name, level),
                    stored_grade,
                    (n, frame, at),
                );
                return false;
            }
            let matte = node.filter(|n| grade.node(*n).is_some_and(|d| d.tool.matte().is_some()));
            if let Some(n) = matte {
                let stored_grade = (&stored, &grade);
                self.matte_key_palette(
                    sheet_id,
                    ui,
                    (&of, &name, level),
                    stored_grade,
                    (n, frame, at),
                );
                return false;
            }
            let what = node
                .and_then(|n| stored.node(n))
                .map_or("No Node Selected", |d| kind(&d.tool));
            ui.horizontal(|ui| {
                ui.strong(&name);
                ui.separator();
                ui.label(what);
                picked = grade_switch(ui, &choice);
            });
            if let Some(l) = picked {
                self.switch_grade(l);
            }
            return false;
        };
        let (palette, mode) = (*self.color.palette_mut(), *self.color.primaries_mut());
        let (mut palette_picked, mut mode_picked) = (None, None);
        let mut changes: Vec<Change> = Vec::new();
        let mut join = false;
        let mut reset = false;
        let mut auto = false;
        let mut mask_menu = None;
        let mut tracker_option = None;
        let tracker_state = self.tracker_state(&grade, (&of, n, frame));
        let marked = (self.project()).is_some_and(|p| {
            p.marks(sheet_id)
                .mark_in
                .zip(p.marks(sheet_id).mark_out)
                .is_some()
        });
        let strokes = !self.color.mask_mut().hide_strokes;
        let chosen = self.color.mask_choice(&of, &grade, n).is_some();
        ui.horizontal(|ui| {
            ui.strong(name);
            ui.label(format!("Node {n:02}"));
            ui.separator();
            palette_picked = palette_bar(ui, palette);
            ui.separator();
            if palette != GradePalette::Primaries {
                if palette != GradePalette::Tracker && palette != GradePalette::Effects {
                    reset = ui.button("Reset").clicked();
                }
                if palette == GradePalette::MagicMask && matches!(of, GradeOf::Clip(..)) {
                    let state = (marked, chosen, strokes);
                    mask_menu = crate::panels::color::magic_mask::mask_menu(ui, (&grade, n), state);
                }
                if palette == GradePalette::Tracker && matches!(of, GradeOf::Clip(..)) {
                    tracker_option =
                        crate::panels::color::tracker_graph::tracker_options(ui, tracker_state);
                }
                picked = grade_switch(ui, &choice);
                return;
            }
            for (m, text) in [
                (PrimariesView::Wheels, "Wheels"),
                (PrimariesView::Bars, "Bars"),
                (PrimariesView::Log, "Log"),
            ] {
                if ui.selectable_label(mode == m, text).clicked() && mode != m {
                    mode_picked = Some(m);
                }
            }
            ui.separator();
            if of.clip().is_some() {
                auto = ui.button("A").on_hover_text("Auto Color").clicked();
            }
            reset = ui.button("Reset").clicked();
            ui.separator();
            let log = mode == PrimariesView::Log;
            let c = &mut changes;
            slider(ui, c, ("Temp", "temp"), g.temp, 10.0, (-4000.0, 4000.0));
            slider(ui, c, ("Tint", "tint"), g.tint, 0.5, (-100.0, 100.0));
            slider(
                ui,
                c,
                ("Contrast", "contrast"),
                g.contrast,
                0.005,
                (0.0, 2.0),
            );
            slider(ui, c, ("Pivot", "pivot"), g.pivot, 0.002, (0.0, 1.0));
            slider(
                ui,
                c,
                ("Midtone Detail", "midtone_detail"),
                g.midtone_detail,
                0.5,
                (-100.0, 100.0),
            );
            if log {
                let (low, high) = (g.low_range, g.high_range);
                slider(
                    ui,
                    c,
                    ("Low Range", "low_range"),
                    low,
                    0.002,
                    (0.001, high - 0.001),
                );
                slider(
                    ui,
                    c,
                    ("High Range", "high_range"),
                    high,
                    0.002,
                    (low + 0.001, 0.999),
                );
            }
            picked = grade_switch(ui, &choice);
        });
        if let Some(act) = mask_menu {
            self.mask_menu_act(sheet_id, (&of, &grade), n, act);
        }
        if let Some(act) = tracker_option {
            self.tracker_option_act((&of, &grade), n, act);
        }
        let mut view = GuiPage::new(Page::Color);
        view.palette = palette_picked;
        view.primaries = mode_picked;
        if let Some((l, layer)) = picked {
            view.grade = Some(l);
            view.layer = Some(layer);
        }
        if palette_picked.is_some() || mode_picked.is_some() || picked.is_some() {
            self.send_request(Request::Window(WindowCommand::GuiPage(view)));
        }
        let key_now = key_output_held(&grade, n, frame).unwrap_or_default();
        let qualifier_now = qualifier_held(&grade, n, frame).unwrap_or_default();
        let mut window_acts = Vec::new();
        let locked = grade.node(n).is_some_and(|d| d.locked);
        let point = match palette {
            GradePalette::Key => {
                let input = key_input_held(&grade, n, frame).unwrap_or_default();
                key_input(ui, &mut changes, input);
                ui.separator();
                key_output(ui, &mut changes, ("Key Output", key_now));
                ui.separator();
                qualifier_key(ui, &mut changes, qualifier_now);
                None
            }
            GradePalette::Qualifier => {
                qualifier_body(
                    ui,
                    &mut changes,
                    qualifier_now,
                    self.color.qualifier_flags_mut(),
                );
                None
            }
            GradePalette::Window => {
                window_acts = self.window_body(sheet_id, ui, &grade, (&of, n, frame));
                None
            }
            GradePalette::MagicMask => {
                self.magic_mask_body(sheet_id, ui, &grade, (&of, n, frame));
                None
            }
            GradePalette::Tracker => {
                self.tracker_body(sheet_id, ui, &grade, (&of, n, frame));
                None
            }
            GradePalette::Curves => {
                self.request_curve_histogram(sheet_id, &of, &stored, n);
                join = self.curves_body(ui, &g, false, &mut reset, &mut changes);
                None
            }
            GradePalette::Effects => {
                self.color_effects_body(sheet_id, ui, &of, (&stored, &grade), (n, frame), locked);
                None
            }
            GradePalette::Primaries | GradePalette::Sizing | GradePalette::CameraRaw => {
                primaries_body(ui, (&g, mode), &mut changes)
            }
        };
        let target = grade_targets(&of);
        if locked {
            changes.clear();
            window_acts.retain(|a| matches!(a, WindowAct::Pick(_) | WindowAct::Copy));
        }
        for act in window_acts {
            self.window_act(&of, &grade, (n, frame, at), act);
        }
        if reset && !locked {
            *self.color.graded_mut() = None;
            *self.color.window_name_mut() = None;
            self.send_request(Request::Color(ColorCommand::GradeClear(GradeClear {
                target,
                node: Some(n),
                palette: Some(palette),
                at: Some(TimeSpec::Frames(self.snap.timeline.position)),
                ..Default::default()
            })));
            return palette == GradePalette::Primaries;
        }
        if auto && !locked {
            *self.color.graded_mut() = None;
            self.auto_color(&of, n);
            return true;
        }
        if !changes.is_empty() {
            self.color.clear_preview_memory();
            let (quals, changes): (Vec<Change>, Vec<Change>) = changes
                .into_iter()
                .partition(|c| c.field.starts_with("qualifier_"));
            let (inputs, changes): (Vec<Change>, Vec<Change>) = changes
                .into_iter()
                .partition(|c| c.field.starts_with("key_input_"));
            let (keys, values): (Vec<Change>, Vec<Change>) = changes
                .into_iter()
                .partition(|c| c.field.starts_with("key_"));
            let c = values
                .into_iter()
                .fold(g, |g, c| changed_corrector(g, c.field, c.value));
            let mut next = with_corrector(&grade, n, frame, c);
            if let Some(d) = next.node_mut(n) {
                d.change_key_output_at(frame, |k| keys.iter().fold(k, keyed));
                d.change_key_input_at(frame, |i| inputs.iter().fold(i, key_inputted));
                d.change_qualifier_at(frame, |q| quals.iter().fold(q, qualified));
            }
            *self.color.graded_mut() = Some(Graded {
                of: of.clone(),
                node: n,
                frame,
                at,
                grade: next,
                join,
                sent: None,
            });
        }
        let down = ui.input(|i| i.pointer.any_down());
        let ready = if palette == GradePalette::Effects {
            None
        } else {
            match self.color.graded_mut() {
                Some(h) if h.sent.is_none() && !down => {
                    h.sent = Some(Instant::now());
                    ui.ctx().request_repaint_after(LANDING);
                    let change = match (held(&stored, n, frame), held(&h.grade, n, frame)) {
                        (Some(a), Some(b)) => differences(a, b),
                        _ => GradeChange::default(),
                    };
                    let quals = (
                        qualifier_held(&stored, n, frame),
                        qualifier_held(&h.grade, n, frame),
                    );
                    let mut node_change = match quals {
                        (Some(a), Some(b)) => qualifier_changes(&a, &b),
                        _ => GradeNodeChange::default(),
                    };
                    let keys = (
                        key_output_held(&stored, n, frame),
                        key_output_held(&h.grade, n, frame),
                    );
                    if let (Some(a), Some(b)) = keys {
                        put_key_changes(a, b, &mut node_change);
                    }
                    let inputs = (
                        key_input_held(&stored, n, frame),
                        key_input_held(&h.grade, n, frame),
                    );
                    if let (Some(a), Some(b)) = inputs {
                        put_key_input_changes(a, b, &mut node_change);
                    }
                    Some((
                        change,
                        node_change,
                        window_sets((&stored, &h.grade), n, frame),
                    ))
                }
                _ => None,
            }
        };
        match ready {
            Some((change, node_change, sets))
                if change == GradeChange::default()
                    && node_change == GradeNodeChange::default()
                    && sets.is_empty() =>
            {
                *self.color.graded_mut() = None;
            }
            Some((change, node_change, sets)) => {
                let clip = grade_target(&of);
                let frame_mode =
                    self.color.tracker_mut().frame_mode && !matches!(of, GradeOf::Group(..));
                for (i, set, by) in sets {
                    let split = match frame_mode {
                        true => frame_split(set, (&stored, n, i, frame), &by),
                        false => vec![(set, false)],
                    };
                    for (set, framed) in split {
                        self.send_request(Request::Color(ColorCommand::GradeWindowSet(
                            GradeWindowSet {
                                target: clip.clone(),
                                node: n,
                                window: i,
                                at: Some(TimeSpec::Frames(at)),
                                frame_mode: framed,
                                change: Box::new(set),
                            },
                        )));
                    }
                }
                if change != GradeChange::default() || node_change != GradeNodeChange::default() {
                    self.send_request(Request::Color(ColorCommand::GradeSet(GradeSet {
                        target,
                        node: Some(n),
                        at: Some(TimeSpec::Frames(at)),
                        join: self.color.graded().as_ref().is_some_and(|h| h.join),
                        node_change: Box::new(node_change),
                        change: Box::new(change),
                    })));
                }
            }
            None => {}
        }
        if let Some(point) = point.filter(|_| !locked) {
            self.printer_point(sheet_id, point);
        }
        palette == GradePalette::Primaries
    }

    fn request_curve_histogram(
        &mut self,
        sheet_id: &SheetId,
        of: &GradeOf,
        stored: &Grade,
        n: u32,
    ) {
        let hist = *self.color.curve_histogram_mut();
        if hist == CurveHistogram::Off {
            return;
        }
        let target_of = match of.clip() {
            Some(id) => ShotsOf::Clip(id),
            None => ShotsOf::Timeline,
        };
        let at = self.shot_place(sheet_id, of);
        let (node, output) = match at.stand_in {
            Some(k) => (k, true),
            None => (
                at.start + stored.stacked_node(1, n),
                hist == CurveHistogram::Output,
            ),
        };
        *self.color.curve_hist_want_mut() = Some(CurveHistWanted {
            of: target_of,
            node,
            output,
        });
    }

    fn curves_body(
        &mut self,
        ui: &mut Ui,
        g: &Corrector,
        expanded: bool,
        reset: &mut bool,
        changes: &mut Vec<Change>,
    ) -> bool {
        let shown = *self.color.curve_mode_mut();
        let hist = *self.color.curve_histogram_mut();
        let modes_out = grade_curves::modes(ui, shown, expanded, hist);
        let mut curve_edit = None;
        let mut soft_clip_edit = None;
        let mut curve_splines = None;
        let mut curve_histogram = modes_out.histogram;
        let mut join = false;
        ui.add_space(4.0);
        match shown.hsl() {
            Some(c) => {
                if let Some((points, joins)) =
                    grade_curves::hsl(ui, c, g.hsl(c), hist, self.color.curve_hist_mut().as_ref())
                {
                    changes.push(Change {
                        field: c.field(),
                        value: ChangeValue::Points(points),
                    });
                    join = joins;
                }
            }
            None => {
                let out = grade_curves::custom(
                    ui,
                    grade_curves::CustomState {
                        curves: &g.curves,
                        handles: &g.curve_handles,
                        intensity: g.curve_intensity,
                        soft_clip: g.soft_clip,
                        edit: *self.color.curve_mut(),
                        soft_clip_edit: *self.color.soft_clip_mut(),
                        splines: *self.color.curve_splines_mut(),
                        histogram: hist,
                        bins: self.color.curve_hist_mut().as_ref(),
                    },
                );
                join = out.join;
                if let Some((c, h)) = out.curves {
                    changes.push(Change {
                        field: "curves",
                        value: ChangeValue::CurvesWithHandles(c, h),
                    });
                }
                if let Some(v) = out.intensity {
                    changes.push(Change {
                        field: "curve_intensity",
                        value: ChangeValue::Intensity(v),
                    });
                }
                if let Some(sc) = out.soft_clip {
                    changes.push(Change {
                        field: "soft_clip",
                        value: ChangeValue::SoftClip(sc),
                    });
                }
                curve_edit = out.edit;
                soft_clip_edit = out.soft_clip_edit;
                curve_splines = out.splines;
                curve_histogram = curve_histogram.or(out.histogram);
            }
        }
        if *reset {
            *reset = false;
            changes.extend(curves_reset(shown));
        }
        if curve_edit.is_some()
            || modes_out.mode.is_some()
            || modes_out.expanded.is_some()
            || curve_splines.is_some()
            || curve_histogram.is_some()
            || soft_clip_edit.is_some()
        {
            let mut view = GuiPage::new(Page::Color);
            view.curve = curve_edit;
            view.curve_mode = modes_out.mode;
            view.curve_expanded = modes_out.expanded;
            view.curve_splines = curve_splines;
            view.curve_histogram = curve_histogram;
            view.soft_clip = soft_clip_edit;
            self.send_request(Request::Window(WindowCommand::GuiPage(view)));
        }
        join
    }

    pub(crate) fn expanded_curves_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if !*self.color.curve_expanded_mut() || self.desk.page != Page::Color {
            return;
        }
        let title = grade_curves::mode_title(*self.color.curve_mode_mut());
        let mut open = true;
        egui::Window::new(title)
            .id(egui::Id::unique("expanded_curves_window"))
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                let Some((of, name, stored)) = self.grade_shown(sheet_id) else {
                    *self.color.graded_mut() = None;
                    ui.label(match self.shown_level(sheet_id) {
                        GradeLevel::Timeline => "No Timeline",
                        _ => "No Clip at the Playhead",
                    });
                    return;
                };
                let (node, grade, frame, at) =
                    self.settle_and_prune_graded(sheet_id, ui, &of, &stored);
                let Some((n, g)) = node.and_then(|n| Some((n, held(&grade, n, frame)?.clone())))
                else {
                    ui.label("No Node Selected");
                    return;
                };
                self.request_curve_histogram(sheet_id, &of, &stored, n);
                let mut reset = false;
                ui.horizontal(|ui| {
                    ui.strong(name);
                    ui.label(format!("Node {n:02}"));
                    ui.separator();
                    reset = ui.button("Reset").clicked();
                });
                ui.add_space(4.0);
                let mut changes = Vec::new();
                let join = self.curves_body(ui, &g, true, &mut reset, &mut changes);
                let locked = grade.node(n).is_some_and(|d| d.locked);
                if locked {
                    changes.clear();
                }
                if !changes.is_empty() {
                    self.color.clear_preview_memory();
                    let c = changes
                        .into_iter()
                        .fold(g, |g, c| changed_corrector(g, c.field, c.value));
                    let next = with_corrector(&grade, n, frame, c);
                    *self.color.graded_mut() = Some(Graded {
                        of: of.clone(),
                        node: n,
                        frame,
                        at,
                        grade: next,
                        join,
                        sent: None,
                    });
                }
                let down = ui.input(|i| i.pointer.any_down());
                if let Some(h) = self.color.graded_mut()
                    && h.sent.is_none()
                    && !down
                {
                    h.sent = Some(Instant::now());
                    ui.ctx().request_repaint_after(LANDING);
                    let change = match (held(&stored, n, frame), held(&h.grade, n, frame)) {
                        (Some(a), Some(b)) => differences(a, b),
                        _ => GradeChange::default(),
                    };
                    if change == GradeChange::default() {
                        *self.color.graded_mut() = None;
                    } else {
                        self.send_request(Request::Color(ColorCommand::GradeSet(GradeSet {
                            target: grade_targets(&of),
                            node: Some(n),
                            at: Some(TimeSpec::Frames(at)),
                            join: self.color.graded().as_ref().is_some_and(|h| h.join),
                            change: Box::new(change),
                            ..Default::default()
                        })));
                    }
                }
            });
        self.sync_picture_preview(sheet_id);
        if !open {
            let mut view = GuiPage::new(Page::Color);
            view.curve_expanded = Some(false);
            self.send_request(Request::Window(WindowCommand::GuiPage(view)));
        }
    }

    pub(super) fn key_mixer_palette(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut Ui,
        (of, name, level): (&GradeOf, &str, GradeLevel),
        (stored, grade): (&Grade, &Grade),
        (n, frame, at): (u32, i64, i64),
    ) {
        let choice = GradeChoice {
            level,
            ..self.grade_choice(sheet_id)
        };
        let Some(d) = grade.node(n) else {
            return;
        };
        let mix = d.mix_changed_at(frame);
        let key = d.key_output_changed_at(frame).unwrap_or_default();
        let (mut picked, mut reset) = (None, false);
        ui.horizontal(|ui| {
            ui.strong(name);
            ui.separator();
            ui.label(kind(&d.tool));
            ui.separator();
            reset = ui.button("Reset").clicked();
            picked = grade_switch(ui, &choice);
        });
        if let Some(l) = picked {
            self.switch_grade(l);
        }
        let mut mixes: Vec<(usize, Change)> = Vec::new();
        let linked = (mix.iter().copied().enumerate()).filter(|(i, _)| d.inputs[*i].is_some());
        for (i, m) in linked {
            let mut changes = Vec::new();
            key_mix_row(ui, &mut changes, (i, m));
            mixes.extend(changes.into_iter().map(|c| (i, c)));
        }
        ui.separator();
        let mut keys = Vec::new();
        key_output(ui, &mut keys, ("Output", key));
        if d.locked {
            return;
        }
        if reset {
            *self.color.graded_mut() = None;
            self.send_request(Request::Color(ColorCommand::GradeClear(GradeClear {
                target: grade_targets(of),
                node: Some(n),
                palette: Some(GradePalette::Key),
                at: Some(TimeSpec::Frames(self.snap.timeline.position)),
                ..Default::default()
            })));
            return;
        }
        if !mixes.is_empty() || !keys.is_empty() {
            let mut next = grade.clone();
            if let Some(d) = next.node_mut(n) {
                d.change_key_output_at(frame, |k| keys.iter().fold(k, keyed));
                for (i, c) in &mixes {
                    d.change_mix_at(frame, *i, |m| mixed(m, c));
                }
            }
            *self.color.graded_mut() = Some(Graded {
                of: of.clone(),
                node: n,
                frame,
                at,
                grade: next,
                join: false,
                sent: None,
            });
        }
        let down = ui.input(|i| i.pointer.any_down());
        let ready = match self.color.graded_mut() {
            Some(h) if h.sent.is_none() && !down => {
                h.sent = Some(Instant::now());
                ui.ctx().request_repaint_after(LANDING);
                Some(mixer_sets((stored, &h.grade), n, frame))
            }
            _ => None,
        };
        match ready {
            Some(sets) if sets.is_empty() => *self.color.graded_mut() = None,
            Some(sets) => {
                let target = grade_targets(of);
                let commands = (sets.into_iter())
                    .map(|set| {
                        Request::Color(ColorCommand::GradeSet(GradeSet {
                            target: target.clone(),
                            node: Some(n),
                            at: Some(TimeSpec::Frames(at)),
                            node_change: Box::new(set),
                            ..Default::default()
                        }))
                    })
                    .collect();
                self.send_requests(commands, Some("Key Mixer".into()));
            }
            None => {}
        }
    }

    pub(super) fn matte_key_palette(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut Ui,
        (of, name, level): (&GradeOf, &str, GradeLevel),
        (stored, grade): (&Grade, &Grade),
        (n, frame, at): (u32, i64, i64),
    ) {
        let choice = GradeChoice {
            level,
            ..self.grade_choice(sheet_id)
        };
        let Some(d) = grade.node(n) else {
            return;
        };
        let Some(m) = d.tool.matte().cloned() else {
            return;
        };
        let locked = d.locked;
        if let Some(id) = of.clip() {
            let target_of = ShotsOf::Clip(id);
            let pixels = (MATTE_SHOT.y * ui.ctx().pixels_per_point()).ceil() as u32;
            let height = pixels.next_multiple_of(SHOT_STEP);
            let keep = self
                .color
                .shots_want_mut()
                .as_ref()
                .filter(|w| w.of == target_of)
                .map_or(height, |w| w.height.max(height));
            let playing = self.snap.timeline.playing;
            *self.color.shots_want_mut() = Some(ShotsWanted {
                of: target_of,
                height: keep,
                refresh: !(self.snap.disable_thumbnail_refresh && playing),
            });
        }
        let (mut picked, mut reset) = (None, false);
        ui.horizontal(|ui| {
            ui.strong(name);
            ui.separator();
            ui.label(kind(&d.tool));
            ui.separator();
            reset = ui
                .add_enabled(!locked, egui::Button::new("Reset"))
                .clicked();
            picked = grade_switch(ui, &choice);
        });
        if let Some(l) = picked {
            self.switch_grade(l);
        }
        let shot = shot_of(
            self.color.node_shots(),
            grade,
            n,
            self.shot_place(sheet_id, of),
        );
        let mut instant = GradeNodeChange::default();
        let mut tr = m.transform;
        let mut tr_changed = false;
        let (lo, hi) = MatteTransform::SCALE;
        let (reach, turns) = (MatteTransform::REACH, Picture::TURNS);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(MATTE_SHOT, Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                egui::CornerRadius::same(2),
                theme::colors().panel_dark,
            );
            if let Some((texture, uv, pixels)) = shot.picture {
                let scale = (rect.width() / pixels.x).min(rect.height() / pixels.y);
                let shown = Rect::from_center_size(rect.center(), pixels * scale);
                painter.image(texture, shown, uv, Color32::WHITE);
            }
            ui.separator();
            ui.vertical(|ui| {
                ui.add_enabled_ui(!locked, |ui| {
                    ui.horizontal(|ui| {
                        let mut lock = m.lock;
                        if ui.checkbox(&mut lock, "Lock Matte").clicked() {
                            instant.matte_lock = Some(lock);
                        }
                        ui.separator();
                        ui.label("Offset");
                        let id = ui.scope_id().with(("matte_offset", of, n));
                        let mut offset = ui
                            .data(|d| d.get_temp::<i64>(id))
                            .unwrap_or(m.timing.offset);
                        let r = ui.add(Number::new(&mut offset).speed(0.25));
                        if r.dragged() {
                            ui.data_mut(|d| d.insert_temp(id, offset));
                        }
                        if r.drag_stopped() || (r.changed() && !r.dragged()) {
                            ui.data_mut(|d| d.remove::<i64>(id));
                            if offset != m.timing.offset {
                                instant.matte_offset = Some(offset);
                            }
                        }
                        let mut loop_matte = m.timing.loop_matte;
                        if ui.checkbox(&mut loop_matte, "Loop").clicked() {
                            instant.matte_loop = Some(loop_matte);
                        }
                        let mut freeze = m.timing.freeze;
                        if ui.checkbox(&mut freeze, "Freeze").clicked() {
                            instant.matte_freeze = Some(freeze);
                        }
                    });
                });
                ui.separator();
                ui.add_enabled_ui(!m.lock && !locked, |ui| {
                    egui::Grid::new(("matte_transform", of, n))
                        .num_columns(4)
                        .show(ui, |ui| {
                            let mut field =
                                |ui: &mut Ui,
                                 label: &str,
                                 v: &mut f64,
                                 (a, b, speed): (f64, f64, f64),
                                 decimals: usize| {
                                    ui.label(label);
                                    let before = *v;
                                    let r = ui.add(
                                        Number::new(v)
                                            .range(a..=b)
                                            .speed(speed)
                                            .fixed_decimals(decimals),
                                    );
                                    if r.changed() && *v != before {
                                        tr_changed = true;
                                    }
                                };
                            field(ui, "Pan", &mut tr.pan, (-reach, reach, 4.0), 2);
                            field(ui, "Tilt", &mut tr.tilt, (-reach, reach, 4.0), 2);
                            ui.end_row();
                            field(ui, "Zoom", &mut tr.zoom, (lo, hi, 0.005), 3);
                            field(ui, "Rotate", &mut tr.rotate, (-turns, turns, 0.1), 2);
                            ui.end_row();
                            field(ui, "Width", &mut tr.width, (lo, hi, 0.005), 3);
                            field(ui, "Height", &mut tr.height, (lo, hi, 0.005), 3);
                            ui.end_row();
                        });
                    ui.horizontal(|ui| {
                        ui.label("Flip");
                        if ui
                            .selectable_label(tr.flip_horizontal, "Horizontal")
                            .clicked()
                        {
                            instant.matte_flip_horizontal = Some(!tr.flip_horizontal);
                        }
                        if ui.selectable_label(tr.flip_vertical, "Vertical").clicked() {
                            instant.matte_flip_vertical = Some(!tr.flip_vertical);
                        }
                    });
                });
            });
        });
        if locked {
            return;
        }
        if reset {
            *self.color.graded_mut() = None;
            self.send_request(Request::Color(ColorCommand::GradeClear(GradeClear {
                target: grade_targets(of),
                node: Some(n),
                palette: Some(GradePalette::Key),
                ..Default::default()
            })));
            return;
        }
        if instant != GradeNodeChange::default() {
            *self.color.graded_mut() = None;
            self.send_request(Request::Color(ColorCommand::GradeSet(GradeSet {
                target: grade_targets(of),
                node: Some(n),
                node_change: Box::new(instant),
                ..Default::default()
            })));
            return;
        }
        if tr_changed {
            let mut next = grade.clone();
            if let Some(GradeTool::Matte(matte)) = next.node_mut(n).map(|d| &mut d.tool) {
                matte.transform = tr;
            }
            *self.color.graded_mut() = Some(Graded {
                of: of.clone(),
                node: n,
                frame,
                at,
                grade: next,
                join: false,
                sent: None,
            });
        }
        let down = ui.input(|i| i.pointer.any_down());
        let ready = match self.color.graded_mut() {
            Some(h) if h.sent.is_none() && !down => {
                h.sent = Some(Instant::now());
                ui.ctx().request_repaint_after(LANDING);
                let old = stored.node(n).and_then(|d| d.tool.matte());
                let new = h.grade.node(n).and_then(|d| d.tool.matte());
                old.zip(new).map(|(a, b)| matte_transform_changes(a, b))
            }
            _ => None,
        };
        match ready {
            Some(change) if change == GradeNodeChange::default() => *self.color.graded_mut() = None,
            Some(change) => {
                self.send_request(Request::Color(ColorCommand::GradeSet(GradeSet {
                    target: grade_targets(of),
                    node: Some(n),
                    node_change: Box::new(change),
                    ..Default::default()
                })));
            }
            None => {}
        }
    }

    pub(super) fn window_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut Ui,
        grade: &Grade,
        (of, n, frame): (&GradeOf, u32, i64),
    ) -> Vec<WindowAct> {
        let node = grade.node(n);
        let windows = node.map_or_else(Vec::new, |d| d.windows_changed_at(frame));
        let windows = windows.as_slice();
        let locked = node.is_some_and(|d| d.locked);
        let current = (*self.color.window()).min(windows.len().saturating_sub(1));
        let size = self.project().map_or([0.0; 2], Project::frame_size);
        let usual = (windows.get(current)).map(|w| GradeWindow::new(w.shape.kind(), size));
        let shown = (windows, current, usual.as_ref());
        let mut editing = (self.color.window_name_mut().take())
            .filter(|e| e.of == *of && e.node == n && e.index < windows.len() && !locked)
            .map(|e| (e.index, e.text));
        let copied = self.snap.window_clipboard;
        let paths = self
            .project()
            .map(|p| lookup::motion::available_paths(p, sheet_id))
            .unwrap_or_default();
        let acts = grade_windows::window_palette(ui, shown, (&mut editing, locked), copied, &paths);
        *self.color.window_name_mut() = editing.map(|(index, text)| WindowName {
            of: of.clone(),
            node: n,
            index,
            text,
        });
        acts
    }

    pub(super) fn window_act(
        &mut self,
        of: &GradeOf,
        grade: &Grade,
        (n, frame, at): (u32, i64, i64),
        act: WindowAct,
    ) {
        let windows = (grade.node(n)).map_or_else(Vec::new, |d| d.windows_changed_at(frame));
        let current = (*self.color.window()).min(windows.len().saturating_sub(1));
        let target = grade_target(of);
        let send_set = |this: &mut Self, window: usize, change: GradeWindowChange| {
            *this.color.graded_mut() = None;
            this.send_request(Request::Color(ColorCommand::GradeWindowSet(
                GradeWindowSet {
                    target: target.clone(),
                    node: n,
                    window,
                    at: None,
                    frame_mode: false,
                    change: Box::new(change),
                },
            )));
        };
        if !matches!(act, WindowAct::Pick(_) | WindowAct::Rename(..)) {
            *self.color.window_name_mut() = None;
        }
        match act {
            WindowAct::Add(shape) => {
                *self.color.window_mut() = windows.len();
                *self.color.graded_mut() = None;
                self.send_request(Request::Color(ColorCommand::GradeWindowAdd {
                    target,
                    node: n,
                    shape,
                }));
            }
            WindowAct::Delete => match windows.get(current) {
                Some(_) if current < WindowKind::ALL.len() => {
                    self.say("This window can't be deleted. Turn it off instead.");
                }
                Some(w) => {
                    *self.color.window_mut() = grade_windows::first_of(w.shape.kind());
                    *self.color.graded_mut() = None;
                    self.send_request(Request::Color(ColorCommand::GradeWindowRemove {
                        target,
                        node: n,
                        window: current,
                    }));
                }
                None => {}
            },
            WindowAct::Pick(i) => *self.color.window_mut() = i,
            WindowAct::Toggle(i) => {
                *self.color.window_mut() = i;
                if let Some(w) = windows.get(i) {
                    send_set(
                        self,
                        i,
                        GradeWindowChange {
                            on: Some(!w.on),
                            ..Default::default()
                        },
                    );
                }
            }
            WindowAct::Invert(i, v) => send_set(
                self,
                i,
                GradeWindowChange {
                    invert: Some(v),
                    ..Default::default()
                },
            ),
            WindowAct::Mask(i, v) => send_set(
                self,
                i,
                GradeWindowChange {
                    mask: Some(v),
                    ..Default::default()
                },
            ),
            WindowAct::Rename(i, name) => send_set(
                self,
                i,
                GradeWindowChange {
                    name: Some(name),
                    ..Default::default()
                },
            ),
            WindowAct::ResetWindow => {
                let size = self.project().map_or([0.0; 2], Project::frame_size);
                if let Some(w) = windows.get(current) {
                    let usual = grade_windows::reset(w, size);
                    let change = grade_windows::window_changes(w, &usual);
                    if change != GradeWindowChange::default() {
                        send_set(self, current, change);
                    }
                }
            }
            WindowAct::Copy => {
                self.send_request(Request::Color(ColorCommand::GradeWindowCopy {
                    target,
                    node: n,
                    window: current,
                    at: None,
                }));
            }
            WindowAct::Paste(append) => {
                let copied = self.snap.window_clipboard;
                let onto = windows.get(current).map(|w| w.shape.kind());
                if append || onto != copied {
                    *self.color.window_mut() = windows.len();
                }
                let mut cmd = GradeWindowPaste::new(n);
                cmd.target = target;
                cmd.append = append;
                if !append {
                    cmd.window = Some(current);
                }
                *self.color.graded_mut() = None;
                self.send_request(Request::Color(ColorCommand::GradeWindowPaste(cmd)));
            }
            WindowAct::Convert => {
                *self.color.window_mut() = match current < WindowKind::ALL.len() {
                    true => windows.len(),
                    false => windows.len() - 1,
                };
                *self.color.graded_mut() = None;
                self.send_request(Request::Color(ColorCommand::GradeWindowConvert {
                    target,
                    node: n,
                    window: current,
                }));
            }
            WindowAct::Value(i, f, v) => {
                let mut next = grade.clone();
                if let Some(d) = next.node_mut(n) {
                    d.change_window_at(frame, i, |w| grade_windows::with_value(w, f, v));
                }
                *self.color.graded_mut() = Some(Graded {
                    of: of.clone(),
                    node: n,
                    frame,
                    at,
                    grade: next,
                    join: false,
                    sent: None,
                });
            }
            WindowAct::Follow(i, f) => {
                let follow = Some(
                    f.as_ref()
                        .map(|f| Box::new(crate::panels::viewer::placing::follow_set(f))),
                );
                send_set(
                    self,
                    i,
                    GradeWindowChange {
                        follow,
                        ..Default::default()
                    },
                );
            }
        }
    }

    pub(super) fn printer_point(&mut self, sheet_id: &SheetId, point: (PrinterColor, f64)) {
        let Some((of, _, g)) = self.grade_shown(sheet_id) else {
            return;
        };
        self.settle_grade(sheet_id, &of, &g);
        let Some(n) = self
            .color
            .current_grade_node(&g)
            .filter(|n| g.corrector(*n).is_some())
        else {
            return;
        };
        let frame = self.grade_frame(sheet_id, &of);
        if let Some(h) = self.color.graded_mut()
            && h.of == of
            && h.node == n
            && key_at(&g, n, h.frame) == key_at(&g, n, frame)
            && let Some(c) = held(&h.grade, n, h.frame)
        {
            let lights = crate::bridge::ask()
                .preferences()
                .map(|p| p.color)
                .unwrap_or_default();
            let mut c = c.clone();
            c.offset = printed(c.offset, point, &lights);
            h.grade = with_corrector(&h.grade, n, h.frame, c);
        }
        let mut cmd = vidcut_commands::GradePrinter::new(point.0, point.1);
        cmd.target = grade_targets(&of);
        cmd.node = Some(n);
        cmd.at = Some(TimeSpec::Frames(self.snap.timeline.position));
        self.send_request(Request::Color(ColorCommand::GradePrinter(cmd)));
    }

    pub(super) fn memories_menu(&mut self, sheet_id: &SheetId, ui: &mut Ui) {
        let held: Vec<char> = (self.project())
            .map(|p| p.memories.iter().map(|m| m.slot).collect())
            .unwrap_or_default();
        for (action, slot) in LOAD_MEMORY_KEYS {
            let key = self.snap.bindings.first(action).unwrap_or_default();
            let button = egui::Button::new(format!("Load Memory {slot}")).shortcut_text(key);
            if ui.add_enabled(held.contains(&slot), button).clicked() {
                self.load_memory(sheet_id, slot);
                ui.close();
            }
        }
        ui.separator();
        for (action, slot) in MEMORY_KEYS {
            let key = self.snap.bindings.first(action).unwrap_or_default();
            let button = egui::Button::new(format!("Save Memory {slot}")).shortcut_text(key);
            if ui.add(button).clicked() {
                self.save_memory(sheet_id, slot);
                ui.close();
            }
        }
        ui.separator();
        let key = self
            .snap
            .bindings
            .first(Action::PreviewMemory)
            .unwrap_or_default();
        let mut previewing = self.color.gallery_mut().preview_memory.is_some();
        let button = egui::Button::selectable(previewing, "Preview Memory").shortcut_text(key);
        if ui.add(button).clicked() {
            previewing = !previewing;
            self.set_preview_memory(sheet_id, previewing);
            ui.close();
        }
    }

    pub(crate) fn color_menu(&mut self, sheet_id: &SheetId, ui: &mut Ui) {
        let page = self.desk.page == Page::Color && self.project().is_some();
        let key = self
            .snap
            .bindings
            .first(Action::AutoColor)
            .unwrap_or_default();
        let auto = egui::Button::new("Auto Color").shortcut_text(key);
        if ui.add_enabled(page, auto).clicked() {
            self.grade_keys_struck(sheet_id, &[Action::AutoColor]);
            ui.close();
        }
        let key = (self.snap.bindings.first(Action::GrabStill)).unwrap_or_default();
        let grab = egui::Button::new("Grab Still").shortcut_text(key);
        if ui.add_enabled(page, grab).clicked() {
            self.grab_still(sheet_id);
            ui.close();
        }
        ui.add_enabled_ui(page, |ui| {
            ui.menu_button("Memories", |ui| self.memories_menu(sheet_id, ui));
            ui.menu_button("Grade Version", |ui| self.grade_version_menu(sheet_id, ui));
            ui.menu_button("Tracker", |ui| self.tracker_menu(sheet_id, ui));
        });
        ui.separator();
        for (action, text) in [
            (
                Action::ApplyGradeOneClipPrior,
                "Apply Grade From One Clip Prior",
            ),
            (
                Action::ApplyGradeTwoClipsPrior,
                "Apply Grade From Two Clips Prior",
            ),
        ] {
            let key = self.snap.bindings.first(action).unwrap_or_default();
            let button = egui::Button::new(text).shortcut_text(key);
            if ui.add_enabled(page, button).clicked() {
                self.grade_keys_struck(sheet_id, &[action]);
                ui.close();
            }
        }
        ui.separator();
        for (menu, size) in [
            ("Full Printer Light", 1.0),
            ("Half Printer Light", 0.5),
            ("Quarter Printer Light", 0.25),
        ] {
            ui.add_enabled_ui(page, |ui| {
                ui.menu_button(menu, |ui| {
                    for color in PRINTER_COLORS {
                        for points in [size, -size] {
                            if ui.button(printer_label(color, points)).clicked() {
                                self.printer_point(sheet_id, (color, points));
                                ui.close();
                            }
                        }
                    }
                });
            });
        }
        ui.separator();
        ui.add_enabled_ui(page, |ui| {
            ui.menu_button("Nodes", |ui| self.nodes_menu(sheet_id, ui));
        });
        ui.separator();
        let ripple = self.ripple_request(sheet_id).filter(|_| page);
        let button = egui::Button::new("Ripple Node Changes to Selected Clips");
        if ui.add_enabled(ripple.is_some(), button).clicked() {
            if let Some(cmd) = ripple {
                self.send_request(Request::Color(ColorCommand::GradeRipple(cmd)));
                *self.color.ripple_base_mut() = None;
            }
            ui.close();
        }
        let ripple_group = self.ripple_group_request(sheet_id).filter(|_| page);
        let button = egui::Button::new("Ripple Node Changes to Current Group");
        if ui.add_enabled(ripple_group.is_some(), button).clicked() {
            if let Some(cmd) = ripple_group {
                self.send_request(Request::Color(ColorCommand::GradeRipple(cmd)));
                *self.color.ripple_base_mut() = None;
            }
            ui.close();
        }
        let append = self.append_node_request(sheet_id).filter(|_| page);
        let button = egui::Button::new("Append Node to Selected Clips");
        if ui.add_enabled(append.is_some(), button).clicked() {
            if let Some(cmd) = append {
                self.send_request(Request::Color(cmd));
            }
            ui.close();
        }
        if !page {
            crate::controls::dialog::why(ui, "open the Color page");
        }
    }

    pub(super) fn nodes_menu(&mut self, sheet_id: &SheetId, ui: &mut Ui) {
        let shown = self.grade_shown(sheet_id).map(|(of, _, g)| (of, g));
        if let Some((of, g)) = &shown {
            self.settle_grade(sheet_id, of, g);
        }
        let g = shown.as_ref().map(|(_, g)| g);
        let n = g.and_then(|g| self.color.current_grade_node(g));
        let current = g.zip(n).and_then(|(g, n)| g.node(n));
        let corrector = current.filter(|d| !d.tool.is_mixer());
        let serial = current.filter(|d| !d.tool.is_mixer() || d.tool.compound().is_some());
        let can = |item: NodesItem| match item {
            NodesItem::Key(Action::PreviousNode | Action::NextNode) => {
                g.is_some_and(|g| correctors(g).next().is_some())
            }
            NodesItem::Key(Action::AppendNode) => g.is_some(),
            NodesItem::Key(Action::AddNodeBefore) => current.is_some_and(|d| !d.takes_keys()),
            NodesItem::Key(
                Action::AddSerialNode
                | Action::AddCircleNode
                | Action::AddLinearNode
                | Action::AddPolygonNode
                | Action::AddCurveNode,
            ) => current.is_some_and(|d| !d.takes_keys()) || g.is_some_and(|g| g.nodes.is_empty()),
            NodesItem::Key(Action::AddParallelNode | Action::AddLayerNode) => corrector.is_some(),
            NodesItem::Act(NodeAct::Add(_)) => corrector.is_some(),
            NodesItem::Key(Action::SwitchAllNodes) => g.is_some_and(|g| !g.nodes.is_empty()),
            NodesItem::Key(Action::ExtractNode) => {
                serial.is_some_and(|d| d.inputs.iter().any(Option::is_some))
            }
            NodesItem::Act(NodeAct::Label) => serial.is_some(),
            NodesItem::Key(_) | NodesItem::Act(_) => current.is_some(),
        };
        let mut picked = None;
        let mut layer_to = None;
        for (i, group) in NODES_MENU.iter().enumerate() {
            if i > 0 {
                ui.separator();
            } else {
                layer_to = layer_menu(ui, &self.grade_choice(sheet_id));
            }
            for &(text, item) in *group {
                let key = match item {
                    NodesItem::Key(a) => self.snap.bindings.first(a).unwrap_or_default(),
                    NodesItem::Act(_) => String::new(),
                };
                let button = egui::Button::new(text).shortcut_text(key);
                if ui.add_enabled(can(item), button).clicked() {
                    picked = Some(item);
                    ui.close();
                }
            }
        }
        if let Some(to) = layer_to {
            self.switch_grade(to);
        }
        match (picked, shown, n) {
            (Some(NodesItem::Key(a)), _, _) => self.grade_keys_struck(sheet_id, &[a]),
            (Some(NodesItem::Act(act)), Some((of, g)), Some(n)) => {
                self.grade_node_act(&of, &g, (act, n));
            }
            _ => {}
        }
    }

    fn color_effects_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut Ui,
        of: &GradeOf,
        (stored, grade): (&Grade, &Grade),
        (n, frame): (u32, i64),
        locked: bool,
    ) {
        let stored_effect = stored.node(n).and_then(|d| d.effect.as_ref());
        let effect = grade.node(n).and_then(|d| d.effect.as_ref());
        let show_library = effect.is_none() || *self.color.color_fx_library_mut();
        ui.horizontal(|ui| {
            if ui.selectable_label(show_library, "Library").clicked() {
                *self.color.color_fx_library_mut() = true;
            }
            ui.add_enabled_ui(effect.is_some(), |ui| {
                if ui.selectable_label(!show_library, "Settings").clicked() {
                    *self.color.color_fx_library_mut() = false;
                }
            });
            if show_library {
                ui.separator();
                ui.toggle_value(self.color.color_fx_favorites_mut(), "Favorites");
            }
        });
        ui.separator();
        if show_library {
            let favorites_only = *self.color.color_fx_favorites_mut();
            let active_kind = effect.map(|e| e.kind());
            let card_size = egui::vec2(104.0, 56.0);
            let cell = egui::vec2(
                card_size.x,
                card_size.y
                    + ui.spacing().item_spacing.y
                    + ui.text_style_height(&egui::TextStyle::Body),
            );
            let mut picked = None;
            let mut toggle_fav: Option<String> = None;
            let mut any_shown = false;
            egui::ScrollArea::vertical()
                .id_salt("color-fx-library")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (group_name, cards) in crate::panels::library::effect_browser::GROUPS {
                        let items: Vec<_> = cards
                            .iter()
                            .filter(|(_, k)| *k != vidcut_project::model::EffectType::Keyer)
                            .filter(|(_, k)| {
                                !favorites_only
                                    || self.is_favorite_effect(crate::panels::library::effect_key(*k))
                            })
                            .collect();
                        if items.is_empty() {
                            continue;
                        }
                        any_shown = true;
                        ui.strong(group_name);
                        ui.horizontal_wrapped(|ui| {
                            for &&(label, kind) in &items {
                                let fav_key = crate::panels::library::effect_key(kind);
                                let is_fav = self.is_favorite_effect(fav_key);
                                let active = active_kind == Some(kind);
                                let (resp, toggled) = ui
                                    .allocate_ui_with_layout(
                                        cell,
                                        egui::Layout::top_down(egui::Align::Min),
                                        |ui| {
                                            let (rect, resp) =
                                                ui.allocate_exact_size(card_size, Sense::click());
                                            crate::panels::library::effect_browser::paint_effect_card(
                                                ui.painter(),
                                                rect,
                                                kind,
                                            );
                                            if active || resp.hovered() {
                                                ui.painter().rect_stroke(
                                                    rect,
                                                    2.0,
                                                    egui::Stroke::new(
                                                        if active { 2.0 } else { 1.5 },
                                                        theme::colors().accent,
                                                    ),
                                                    egui::StrokeKind::Inside,
                                                );
                                            }
                                            let toggled = crate::panels::library::favorite_star(
                                                ui,
                                                rect,
                                                resp.hovered(),
                                                is_fav,
                                                fav_key,
                                            );
                                            ui.label(label);
                                            (resp, toggled)
                                        },
                                    )
                                    .inner;
                                if toggled {
                                    toggle_fav = Some(fav_key.to_string());
                                } else if !locked && resp.clicked() {
                                    picked = Some(kind);
                                }
                            }
                        });
                    }
                    if !any_shown {
                        ui.label(crate::controls::theme::dim("No favorite effects yet"));
                    }
                });
            if let Some(key) = toggle_fav {
                self.toggle_favorite_effect(&key);
            }
            if let Some(kind) = picked {
                *self.color.graded_mut() = None;
                *self.color.color_fx_library_mut() = false;
                self.send_request(Request::Color(ColorCommand::GradeEffectAdd {
                    target: grade_target(of),
                    node: Some(n),
                    kind,
                }));
            }
            return;
        }
        let Some(e) = effect else {
            return;
        };
        let timeline = self.timeline_colors();
        let can_key = !matches!(of, GradeOf::Group(..));
        let acts = ui
            .add_enabled_ui(!locked, |ui| {
                crate::panels::inspector::node_effect_controls(
                    sheet_id,
                    ui,
                    &mut self.inspector,
                    (stored_effect, e),
                    frame,
                    can_key,
                    timeline,
                )
            })
            .inner;
        let mut live = grade.clone();
        for act in acts {
            match act {
                crate::panels::inspector::NodeEffectAct::Preview(next_effect) => {
                    self.color.clear_preview_memory();
                    if let Some(d) = live.node_mut(n) {
                        d.effect = Some(*next_effect);
                    }
                    self.hold_grade(sheet_id, of, n, live.clone());
                }
                crate::panels::inspector::NodeEffectAct::CancelPreview => {
                    *self.color.graded_mut() = None;
                }
                crate::panels::inspector::NodeEffectAct::Land(change) => {
                    if let Some(h) = self
                        .color
                        .graded_mut()
                        .as_mut()
                        .filter(|h| h.of == *of && h.node == n)
                    {
                        h.sent = Some(Instant::now());
                        ui.ctx().request_repaint_after(LANDING);
                    }
                    self.send_request(Request::Color(ColorCommand::GradeEffectSet {
                        target: grade_target(of),
                        node: Some(n),
                        at: Some(TimeSpec::Frames(self.snap.timeline.position)),
                        change,
                    }));
                }
                crate::panels::inspector::NodeEffectAct::Set(change) => {
                    *self.color.graded_mut() = None;
                    self.send_request(Request::Color(ColorCommand::GradeEffectSet {
                        target: grade_target(of),
                        node: Some(n),
                        at: Some(TimeSpec::Frames(self.snap.timeline.position)),
                        change,
                    }));
                }
                crate::panels::inspector::NodeEffectAct::Key(ease) => {
                    *self.color.graded_mut() = None;
                    self.send_request(Request::Color(ColorCommand::GradeEffectKey {
                        target: grade_target(of),
                        node: Some(n),
                        at: TimeSpec::Frames(self.snap.timeline.position),
                        ease,
                    }));
                }
                crate::panels::inspector::NodeEffectAct::Step(dir) => {
                    let clip = of.clip().and_then(|id| self.project()?.clip(sheet_id, id));
                    let times: Vec<i64> = e
                        .keys
                        .iter()
                        .flat_map(|c| c.keys.iter())
                        .map(|k| match clip {
                            Some(c) => c.key_time(k.frame).round() as i64,
                            None => k.frame,
                        })
                        .collect();
                    if let Some(at) = crate::panels::inspector::next_key(
                        times.into_iter(),
                        self.snap.timeline.position,
                        dir,
                    ) {
                        self.send_request(Request::Window(WindowCommand::PlayerSeek {
                            at: TimeSpec::Frames(at),
                            viewer: None,
                            fast: false,
                        }));
                    }
                }
                crate::panels::inspector::NodeEffectAct::Reset => {
                    *self.color.graded_mut() = None;
                    self.send_request(Request::Color(ColorCommand::GradeEffectReset {
                        target: grade_target(of),
                        node: Some(n),
                    }));
                }
                crate::panels::inspector::NodeEffectAct::Remove => {
                    *self.color.graded_mut() = None;
                    self.send_request(Request::Color(ColorCommand::GradeEffectRemove {
                        target: grade_target(of),
                        node: Some(n),
                    }));
                }
            }
        }
        if !ui.input(|i| i.pointer.any_down())
            && !self.inspector.node_effect_dragging()
            && self
                .color
                .graded()
                .as_ref()
                .is_some_and(|h| h.sent.is_none())
        {
            *self.color.graded_mut() = None;
        }
    }
}
