use crate::bridge::CellLook;
use crate::bridge::{PageClock, PageTime, PlayerId};
use crate::controls::number::Number;
use crate::controls::theme::dim;
use crate::controls::theme::fit;
use crate::controls::theme::{self, Deco};
use crate::frame::shortcuts::Fired;
use crate::frame::workspace::Workspace;
use crate::pages::effects_page::*;
use crate::panels::node_editor::{self, Graph, Pick};
use crate::panels::viewer::shuttle::Jkl;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, PointerButton, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, Vec2, pos2, vec2,
};
use std::sync::Arc;
use std::time::Instant;
use vidcut_commands::{
    ClipRef, CompPaste, GuiNodes, NodeChange, Page, PathTool, PictureCommand, Request, ViewerMode,
    Viewers, WindowCommand,
};
use vidcut_project::composition::Frames;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::lookup::picture::takes_effects;
use vidcut_project::model::{
    Background, BackgroundFill, Clip, ClipId, Composition, Mask, Node, Pattern, PatternKind,
    Project, TextPlus, Tool, ToolType,
};
use vidcut_project::model::{SheetId, Timed};
use vidcut_project::motion::Area;
use vidcut_project::place::{MaskBase, Shaping};
use vidcut_settings::shortcuts::{Action, Panel};

impl Workspace {
    pub(crate) fn effects_clip(&self) -> Option<ClipId> {
        let p = self.project()?;
        crate::panels::viewer::placing::topmost_by(
            p,
            &p.open_sheet(),
            self.snap.timeline.position,
            takes_effects,
        )
    }

    pub(crate) fn set_page(&mut self, sheet_id: &SheetId, page: Page) {
        if page == self.desk.page {
            return;
        }
        self.timeline.leave_page(self.desk.page, page);
        self.pool.unhover();
        self.leave_inspector(sheet_id);
        if page != Page::Effects {
            self.color.leave();
        }
        if self.desk.page == Page::Export {
            self.export.leave_page();
        }
        let fixed = |p: Page| matches!(p, Page::Export | Page::Audio);
        match (fixed(self.desk.page), fixed(page)) {
            (false, true) => self.hold_timeline_viewer(),
            (true, false) => self.free_viewer(),
            _ => {}
        }

        *self.color.graded_mut() = None;
        *self.color.window_name_mut() = None;
        if self.desk.page != page {
            self.color.mask_mut().page_changed();
        }
        self.keep_page_clips(self.desk.page, page);
        self.desk.page = page;
        self.sync_grade_preview(sheet_id);
        self.sync_bounds(sheet_id);
    }

    pub(crate) fn pick_nodes(&mut self, nodes: Vec<String>, active: bool) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let clip = self
            .effects_clip()
            .and_then(|id| p.clip(&p.open_sheet(), id))
            .ok_or("There is no clip at the playhead")?;
        let c = stored_composition(&clip);
        if let Some(missing) = nodes.iter().find(|n| c.node(n).is_none()) {
            return Err(format!("{} has no node {missing}", clip.id));
        }
        let mut kept: Vec<String> = Vec::new();
        for n in nodes {
            kept.retain(|k| *k != n);
            kept.push(n);
        }
        *self.color.loose_mut() = !active && !kept.is_empty();
        *self.color.nodes_mut() = kept;
        *self.color.path_pick_mut() = None;
        *self.color.seen_mut() = Some(clip.id);
        Ok(())
    }

    pub(crate) fn page_composition(&self, sheet_id: &SheetId, clip: &Clip) -> Composition {
        if let Some(h) = self.color.held().as_ref().filter(|h| h.clip == clip.id) {
            return h.composition.clone();
        }
        let mut c = stored_composition(clip);
        self.inspector
            .node_preview(&mut c, self.page_at(sheet_id) as f64);
        self.inspector.typed_text_plus(&mut c, clip.id);
        c
    }

    pub(crate) fn viewers_now(&self, sheet_id: &SheetId) -> [Option<String>; 2] {
        let Some((clip, comp)) = self.page_clip(sheet_id) else {
            return [None, None];
        };
        let Some(viewed) = self.color.viewed().peek(&clip.id) else {
            let out = comp.nodes.iter().find(|n| n.tool == Tool::MediaOut);
            return [None, out.map(|n| n.name.clone())];
        };
        let waiting = !self.color.asked().is_empty();
        viewed
            .clone()
            .map(|v| v.filter(|n| waiting || comp.node(n).is_some()))
    }

    pub(crate) fn viewer_state(&self, sheet_id: &SheetId) -> crate::bridge::ViewerState {
        let [left, right] = self.viewers_now(sheet_id);
        crate::bridge::ViewerState {
            left,
            right,
            shown: *self.color.shown(),
        }
    }

    pub(crate) fn set_viewers(
        &mut self,
        sheet_id: &SheetId,
        names: [Option<String>; 2],
        shown: Option<Viewers>,
    ) -> Result<(), String> {
        let mut viewed = self.viewers_now(sheet_id);
        match self.page_clip(sheet_id) {
            Some((clip, comp)) => {
                let wanted = names.iter().flatten().filter(|n| !n.is_empty());
                if let Some(missing) = wanted.into_iter().find(|n| comp.node(n).is_none()) {
                    return Err(format!("{} has no node {missing}", clip.id));
                }
                for (v, n) in viewed.iter_mut().zip(names) {
                    if let Some(n) = n {
                        *v = (!n.is_empty()).then_some(n);
                    }
                }
                self.color.viewed_mut().insert(clip.id, viewed);
            }
            None if names.iter().any(Option::is_some) => {
                return Err("There is no clip at the playhead".into());
            }
            None => {}
        }
        if let Some(shown) = shown {
            *self.color.shown_mut() = shown;
            let open = match shown {
                Viewers::Both => [true, true],
                Viewers::Left => [true, false],
                Viewers::Right => [false, true],
            };
            let active = self.color.active_viewer_mut();
            *active = active.filter(|s| open[*s]);
        }
        Ok(())
    }

    fn set_view(&mut self, side: usize, node: &str) {
        let (left, right) = match side {
            0 => (Some(node.into()), None),
            _ => (None, Some(node.into())),
        };
        self.send_request(Request::Window(WindowCommand::GuiViewers {
            left,
            right,
            shown: None,
        }));
    }

    fn toggle_view(&mut self, sheet_id: &SheetId, node: &str, side: usize) {
        let on = self.viewers_now(sheet_id)[side].as_deref() == Some(node);
        self.set_view(side, if on { "" } else { node });
    }

    pub(crate) fn view_on(&mut self, sheet_id: &SheetId, node: &str, side: Option<usize>) {
        match side {
            Some(side) => self.toggle_view(sheet_id, node, side),
            None => {
                let viewed = self.viewers_now(sheet_id);
                let mut left = None;
                let mut right = None;
                if viewed[0].as_deref() == Some(node) {
                    left = Some(String::new());
                }
                if viewed[1].as_deref() == Some(node) {
                    right = Some(String::new());
                }
                if left.is_some() || right.is_some() {
                    self.send_request(Request::Window(WindowCommand::GuiViewers {
                        left,
                        right,
                        shown: None,
                    }));
                }
            }
        }
    }

    fn empty_viewers(&mut self) {
        let (left, right) = match *self.color.active_viewer() {
            Some(0) => (Some(String::new()), None),
            Some(_) => (None, Some(String::new())),
            None => (Some(String::new()), Some(String::new())),
        };
        self.send_request(Request::Window(WindowCommand::GuiViewers {
            left,
            right,
            shown: None,
        }));
    }

    fn settle_page(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let rev = self.project().map_or(0, |p| p.rev);
        let clip = self.effects_clip();
        if clip != *self.color.seen() {
            *self.color.seen_mut() = clip;
            self.color.select(Vec::new());
            self.color.graph_mut().stop();
            *self.color.away_mut() = None;
            *self.color.replacing_mut() = None;
            *self.color.spot_mut() = None;
            *self.color.view_mut() = (0.0, 1.0);
            self.leave_inspector(sheet_id);
        }
        if let Some(id) = *self.color.seen() {
            let now = self.viewers_now(sheet_id);
            if self.color.viewed().peek(&id) != Some(&now) {
                self.color.viewed_mut().insert(id, now);
            }
        }
        self.sync_bounds(sheet_id);
        if let Some((at, since)) = self.color.held_mut().as_ref().and_then(|h| h.sent)
            && (at != rev || since.elapsed().as_secs_f64() > SETTLE)
        {
            *self.color.held_mut() = None;
        }
        let mut done = Vec::new();
        self.color
            .asked_mut()
            .retain(|(answer, then)| match answer.take() {
                Some(r) => {
                    done.push((r, then.clone()));
                    false
                }
                None => true,
            });
        for (r, then) in done {
            let Some((node, all)) = r.ok().and_then(|r| match r.result {
                vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::CompAdd(a)) => {
                    Some((a.node, a.nodes))
                }
                vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::CompRename(a)) => {
                    Some((a.node, None))
                }
                vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::CompPaste(a)) => {
                    Some((a.node, Some(a.nodes)))
                }
                _ => None,
            }) else {
                continue;
            };
            if let Then::Renamed(old) = &then
                && let Some(id) = *self.color.seen()
                && let Some(viewed) = self.color.viewed_mut().get_mut(&id)
            {
                for v in viewed.iter_mut().filter(|v| v.as_ref() == Some(old)) {
                    *v = Some(node.clone());
                }
            }
            match then {
                Then::Select => self.color.select(all.unwrap_or_else(|| vec![node])),
                Then::Renamed(old) => {
                    for n in self.color.nodes_mut() {
                        if *n == old {
                            *n = node.clone();
                        }
                    }
                }
            }
        }
        if !self.color.asked_mut().is_empty() || self.color.held_mut().is_some() {
            ctx.request_repaint();
        }
    }

    pub(crate) fn add_node(&mut self, tool: ToolType) {
        let Some(clip) = self
            .effects_clip()
            .filter(|_| self.tracks_running().is_empty())
        else {
            return;
        };
        let answer = self.send_request_answered(Request::Picture(PictureCommand::CompAdd {
            clip: ClipRef::Id(clip),
            tool,
            after: self.color.picked().map(Into::into),
        }));
        self.color.asked_mut().push((answer, Then::Select));
    }

    pub(crate) fn page_clip(&self, sheet_id: &SheetId) -> Option<(Clip, Composition)> {
        let p = self.project()?;
        let c = p.clip(sheet_id, self.effects_clip()?)?.clip.clone();
        let comp = stored_composition(&c);
        Some((c, comp))
    }

    fn delete_nodes(&mut self, sheet_id: &SheetId, gone: Vec<String>) {
        let Some((clip, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let gone: Vec<String> = gone
            .into_iter()
            .filter(|n| comp.node(n).is_some())
            .collect();
        if gone.is_empty() {
            return;
        }
        let commands = gone
            .iter()
            .map(|n| {
                Request::Picture(PictureCommand::CompRemove {
                    clip: ClipRef::Id(clip.id),
                    node: n.clone(),
                })
            })
            .collect();
        let viewed = self.viewers_now(sheet_id);
        let kept = |v: &Option<String>| {
            v.as_ref()
                .filter(|v| gone.contains(v))
                .map(|v| kept_input(&comp, v, &gone).unwrap_or_default())
        };
        let (left, right) = (kept(&viewed[0]), kept(&viewed[1]));
        let before = self.color.before_nodes(&comp, &gone);
        self.color.select(before);
        self.send_requests(commands, Some("Delete Nodes".into()));
        if left.is_some() || right.is_some() {
            self.send_request(Request::Window(WindowCommand::GuiViewers {
                left,
                right,
                shown: None,
            }));
        }
    }

    fn pass_through(&mut self, sheet_id: &SheetId) {
        let Some((clip, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let commands = self
            .color
            .nodes_mut()
            .iter()
            .filter_map(|n| comp.node(n))
            .filter(|n| !n.tool.is_media())
            .map(|n| {
                Request::Picture(PictureCommand::CompSet {
                    clip: ClipRef::Id(clip.id),
                    node: n.name.clone(),
                    frame: None,
                    change: Box::new(NodeChange {
                        pass_through: Some(!n.pass_through),
                        ..Default::default()
                    }),
                })
            })
            .collect();
        self.send_requests(commands, Some("Pass Through".into()));
    }

    fn lock_nodes(&mut self, sheet_id: &SheetId) {
        let Some((clip, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let picked: Vec<&Node> = (self.color.nodes_mut().iter())
            .filter_map(|n| comp.node(n))
            .collect();
        let on = picked.iter().any(|n| !n.locked);
        let commands = picked
            .iter()
            .filter(|n| n.locked != on)
            .map(|n| {
                Request::Picture(PictureCommand::CompSet {
                    clip: ClipRef::Id(clip.id),
                    node: n.name.clone(),
                    frame: None,
                    change: Box::new(NodeChange {
                        locked: Some(on),
                        ..Default::default()
                    }),
                })
            })
            .collect();
        self.send_requests(commands, Some("Lock".into()));
    }

    fn start_rename(&mut self) {
        let Some(clip) = self.effects_clip() else {
            return;
        };
        let queue = self.color.nodes().to_vec();
        let Some(first) = queue.first().cloned() else {
            return;
        };
        *self.color.renaming_mut() = Some(Renaming {
            clip,
            queue,
            name: first,
            focus: true,
        });
    }

    pub(crate) fn open_select_tool(&mut self, sheet_id: &SheetId) {
        self.set_page(sheet_id, Page::Effects);
        let s = self.color.select_tool_mut();
        s.open = true;
        s.focus = true;
        s.at = 0;
    }

    fn select_tool_window(&mut self, ctx: &egui::Context) {
        let s = self.color.select_tool_mut();
        if !s.open {
            return;
        }
        let mut open = true;
        let mut add = None;
        let mut changed = false;
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let (up, down, enter) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
            )
        });
        crate::controls::dialog::window(ctx, "Select Tool", &mut open, |ui| {
            crate::controls::dialog::form(ui, "select-tool-form", |ui| {
                crate::controls::dialog::row(ui, "Find", |ui| {
                    if crate::controls::dialog::search_line(ui, &mut s.text, &mut s.focus, 260.0) {
                        s.at = 0;
                        changed = true;
                    }
                });
            });
            let found = found_tools(&s.text);
            let last = found.len().saturating_sub(1);
            if down {
                s.at = (s.at + 1).min(last);
            }
            if up {
                s.at = s.at.saturating_sub(1);
            }
            let room = ui.spacing();
            let text = ui.text_style_height(&egui::TextStyle::Body);
            let row = room.interact_size.y.max(text + 2.0 * room.button_padding.y);
            let rows = LIBRARY.iter().map(|(_, t)| t.len()).sum::<usize>() as f32;
            let height = rows * row + (rows - 1.0) * room.item_spacing.y;
            egui::ScrollArea::vertical()
                .min_scrolled_height(height)
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (k, tool) in found.iter().enumerate() {
                        let row = ui.selectable_label(k == s.at, tool.label());
                        if k == s.at && (up || down || changed) {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            s.at = k;
                        }
                        if row.double_clicked() {
                            add = Some(*tool);
                        }
                    }
                });
            let picked = found.get(s.at).copied();
            crate::controls::dialog::footer(ui, |ui| {
                if crate::controls::dialog::main_button(ui, "Add", picked.is_some()) || enter {
                    add = add.or(picked);
                }
                cancel |= ui.button("Cancel").clicked();
            });
        });
        if add.is_some() || cancel || !open {
            self.color.select_tool_mut().open = false;
        }
        if let Some(tool) = add {
            self.add_node(tool);
        }
    }

    fn rename_window(&mut self, ctx: &egui::Context) {
        let Some(r) = self.color.renaming_mut() else {
            return;
        };
        let prompt = crate::controls::dialog::NamePrompt {
            title: "Rename Node",
            form_id: "node-name-form",
            ok: "Rename",
            empty_why: None,
        };
        let Some(apply) =
            crate::controls::dialog::name_window(ctx, prompt, &mut r.name, &mut r.focus, |_, _| {})
        else {
            return;
        };
        let Some(r) = self.color.renaming_mut().take() else {
            return;
        };
        let mut queue = r.queue;
        let old = queue.remove(0);
        let to = r.name.trim().to_string();
        if apply && to != old {
            let answer = self.send_request_answered(Request::Picture(PictureCommand::CompRename {
                clip: ClipRef::Id(r.clip),
                node: old.clone(),
                to,
            }));
            self.color.asked_mut().push((answer, Then::Renamed(old)));
        }
        if let Some(next) = queue.first().cloned() {
            *self.color.renaming_mut() = Some(Renaming {
                clip: r.clip,
                queue,
                name: next,
                focus: true,
            });
        }
    }

    fn copy_node(&mut self, sheet_id: &SheetId, cut: bool) {
        let Some((_, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let copied: Vec<Node> = comp
            .nodes
            .iter()
            .filter(|n| self.color.nodes_mut().contains(&n.name))
            .filter(|n| !n.tool.is_media())
            .cloned()
            .collect();
        if copied.is_empty() {
            return;
        }
        let names = copied.iter().map(|n| n.name.clone()).collect();
        *self.color.copied_mut() = copied;
        if cut {
            self.delete_nodes(sheet_id, names);
        }
    }

    fn paste_node(&mut self) {
        let clip = self.effects_clip();
        let spot = (self.color.spot().as_ref()).filter(|(c, _)| Some(*c) == clip);
        let to = match (self.color.picked(), spot) {
            (Some(after), _) => PasteTarget::After(after.into()),
            (None, Some((_, at))) => PasteTarget::Place(*at),
            (None, None) => PasteTarget::Default,
        };
        self.paste_to(to);
    }

    fn paste_to(&mut self, to: PasteTarget) {
        let copy = self.color.copied_mut().clone();
        let Some(clip) = self.effects_clip().filter(|_| !copy.is_empty()) else {
            return;
        };
        let mut paste = CompPaste::new(ClipRef::Id(clip));
        paste.copy = copy;
        match to {
            PasteTarget::After(after) => paste.after = Some(after),
            PasteTarget::Place(place) => paste.place = Some(place),
            PasteTarget::Replace(name) => paste.replace = Some(name),
            PasteTarget::Default => {}
        }
        let answer = self.send_request_answered(Request::Picture(PictureCommand::CompPaste(paste)));
        self.color.asked_mut().push((answer, Then::Select));
    }

    fn replace_window(&mut self, ctx: &egui::Context) {
        let Some((clip, name)) = self.color.replacing_mut().clone() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        crate::controls::dialog::window(ctx, "Replace Node", &mut open, |ui| {
            crate::controls::dialog::form(ui, "replace-node-form", |ui| {
                crate::controls::dialog::row(ui, "Node", |ui| ui.label(name.as_str()));
            });
            crate::controls::dialog::footer(ui, |ui| {
                apply = crate::controls::dialog::main_button(ui, "Replace", true);
                cancel |= ui.button("Cancel").clicked();
            });
        });
        if !(apply || cancel || !open) {
            return;
        }
        *self.color.replacing_mut() = None;
        if apply && self.effects_clip() == Some(clip) {
            self.paste_to(PasteTarget::Replace(name));
        }
    }

    fn node_key_step(&mut self, sheet_id: &SheetId, dir: i64) {
        let Some((_, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let Some(n) = self.color.picked().and_then(|n| comp.node(n)) else {
            return;
        };
        let times = n.keys.iter().flat_map(|k| k.keys.iter()).map(|k| k.frame);
        if let Some(t) = crate::panels::inspector::next_key(times, self.page_at(sheet_id), dir) {
            self.page_ask(Some(t), false, None);
        }
    }

    fn select_all(&mut self, sheet_id: &SheetId, on: bool) {
        let all = match (on, self.page_clip(sheet_id)) {
            (true, Some((_, comp))) => comp.nodes.iter().map(|n| n.name.clone()).collect(),
            _ => Vec::new(),
        };
        self.color.select(all);
    }

    fn menu_act(&mut self, sheet_id: &SheetId, act: MenuAct, node: String) {
        match act {
            MenuAct::View(side) => self.view_on(sheet_id, &node, side),
            MenuAct::Rename => self.start_rename(),
            MenuAct::PassThrough => self.pass_through(sheet_id),
            MenuAct::Lock => self.lock_nodes(sheet_id),
            MenuAct::Copy => self.copy_node(sheet_id, false),
            MenuAct::Paste => {
                let clip = self.effects_clip();
                *self.color.replacing_mut() = clip.map(|c| (c, node));
            }
            MenuAct::Delete => {
                let names = self.color.nodes().to_vec();
                self.delete_nodes(sheet_id, names);
            }
        }
    }

    pub(crate) fn effects_page_ui(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        self.settle_page(sheet_id, ui.ctx());
        self.rename_window(ui.ctx());
        self.replace_window(ui.ctx());
        self.select_tool_window(ui.ctx());
        let panel = theme::colors().panel;
        let lib_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::left("effects-library"),
                "effects-library",
                false,
                220.0,
            )
            .min_size(160.0)
            .frame(theme::card(panel));
        let lib_rect = lib_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.effects_library(ui))
            })
            .response
            .rect;
        self.pages
            .panel_note(ui, "effects-library", false, lib_rect);
        let insp_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::right("effects-inspector"),
                "effects-inspector",
                false,
                380.0,
            )
            .min_size(260.0)
            .frame(theme::card(panel));
        let insp_rect = insp_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.node_inspector(sheet_id, ui))
            })
            .response
            .rect;
        self.pages
            .panel_note(ui, "effects-inspector", false, insp_rect);
        let node_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::bottom("node-editor"),
                "node-editor",
                true,
                300.0,
            )
            .min_size(140.0)
            .frame(theme::card(panel));
        let node_rect = node_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.node_editor(sheet_id, ui))
            })
            .response
            .rect;
        self.pages.panel_note(ui, "node-editor", true, node_rect);
        egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel_dark))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.effects_viewer(sheet_id, ui))
            });
    }

    fn effects_library(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Effects Library").strong());
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (title, tools) in LIBRARY {
                ui.label(dim(title));
                for tool in tools {
                    if ui.selectable_label(false, tool.label()).clicked() {
                        self.add_node(*tool);
                    }
                }
                ui.add_space(8.0);
            }
        });
    }

    fn effects_viewer(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let p = self.project_shared();
        let clip = self.effects_clip().and_then(|id| {
            p.as_ref()
                .and_then(|p| p.clip(sheet_id, id))
                .map(Timed::cloned)
        });
        if let (Some(p), Some(c)) = (&p, &clip) {
            self.page_tick(ui.ctx(), p, c.view());
        }
        let avail = ui.available_rect_before_wrap();
        let below = RULER + BAR + TRANSPORT + TOOLS + 12.0;
        let all = Rect::from_min_max(
            avail.min,
            pos2(
                avail.max.x,
                (avail.max.y - below).max(avail.min.y + 40.0 + TITLE),
            ),
        );
        ui.allocate_rect(all, Sense::hover());
        let sides: &[usize] = match *self.color.shown() {
            Viewers::Both => &[0, 1],
            Viewers::Left => &[0],
            Viewers::Right => &[1],
        };
        let count = sides.len() as f32;
        let width = (all.width() - VIEWER_GAP * (count - 1.0)) / count;
        let viewed = self.viewers_now(sheet_id);
        let mut rects = [None, None];
        for (k, side) in sides.iter().copied().enumerate() {
            let at = all.min + vec2(k as f32 * (width + VIEWER_GAP), 0.0);
            let r = Rect::from_min_size(at, vec2(width, all.height()));
            rects[side] = Some(r);
            let shown = (p.as_deref(), clip.as_ref().map(Timed::view));
            self.one_viewer(sheet_id, ui, (side, r), shown, viewed[side].as_deref());
        }
        *self.color.viewer_rects_mut() = rects;
        if let Some(press) = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton {
                    pos, pressed: true, ..
                } => Some(*pos),
                _ => None,
            })
        }) && ui.ctx().layer_id_at(press) == Some(ui.layer_id())
        {
            *self.color.active_viewer_mut() = self.color.viewer_at(press);
        }
        ui.add_space(4.0);
        self.time_ruler(sheet_id, ui, p.as_deref(), clip.as_ref().map(Timed::view));
        self.page_transport(sheet_id, ui, p.as_deref(), clip.as_ref().map(Timed::view));
        self.tool_row(ui);
    }

    fn one_viewer(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        (side, r): (usize, Rect),
        (p, clip): (Option<&Project>, Option<Timed<&Clip>>),
        node: Option<&str>,
    ) {
        let colors = theme::colors();
        let bar = Rect::from_min_size(r.min, vec2(r.width(), TITLE));
        let area = Rect::from_min_max(pos2(r.min.x, bar.max.y), r.max);
        let painter = ui.painter_at(r);
        painter.rect_filled(bar, CornerRadius::ZERO, colors.panel);
        if *self.color.active_viewer() == Some(side) {
            let top = Rect::from_min_size(bar.min, vec2(bar.width(), 2.0));
            painter.rect_filled(top, CornerRadius::ZERO, ACTIVE_VIEWER);
        }
        let button = Rect::from_center_size(
            pos2(bar.max.x - TITLE / 2.0 - 2.0, bar.center().y),
            Vec2::splat(TITLE - 4.0),
        );
        if let (Some(name), Some(p), Some(c)) = (node, p, clip) {
            let clip_name = p.clip_name(&c).unwrap_or_else(|| c.id.to_string());
            let font = FontId::proportional(13.0);
            let strong = painter.layout_no_wrap(format!("{name}  "), font.clone(), colors.text);
            let faint = painter.layout_no_wrap(clip_name, font, colors.text_dim);
            let wide = strong.size().x + faint.size().x;
            let left = pos2(
                bar.center().x - wide / 2.0,
                bar.center().y - strong.size().y / 2.0,
            );
            let after = left + vec2(strong.size().x, 0.0);
            let text = painter.with_clip_rect(bar.with_max_x(button.min.x - 2.0));
            text.galley(left, strong, colors.text);
            text.galley(after, faint, colors.text_dim);
        }
        let one = *self.color.shown() != Viewers::Both;
        let (icon, tip) = match one {
            true => (
                egui_phosphor::regular::SQUARE_SPLIT_HORIZONTAL,
                "Two Viewers",
            ),
            false => (egui_phosphor::regular::SQUARE, "One Viewer"),
        };
        let hit = ui
            .interact(
                button,
                ui.scope_id().with(("viewer-mode", side)),
                Sense::click(),
            )
            .on_hover_text(tip);
        let tint = if hit.hovered() {
            colors.text
        } else {
            colors.text_dim
        };
        painter.text(
            button.center(),
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(14.0),
            tint,
        );
        if hit.clicked() {
            let shown = match (one, side) {
                (true, _) => Viewers::Both,
                (false, 0) => Viewers::Left,
                (false, _) => Viewers::Right,
            };
            self.send_request(Request::Window(WindowCommand::GuiViewers {
                left: None,
                right: None,
                shown: Some(shown),
            }));
        }
        let area_resp = ui.interact(
            area,
            ui.scope_id().with(("viewer-area", side)),
            Sense::click_and_drag(),
        );
        painter.rect_filled(area, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
        match (p, clip, node) {
            (Some(p), Some(c), Some(node)) => {
                self.effects_picture(sheet_id, ui, (side, &area_resp), area, (p, c), node)
            }
            (Some(_), None, _) => {
                painter.text(
                    area.center(),
                    Align2::CENTER_CENTER,
                    "No clip at the playhead",
                    FontId::proportional(14.0),
                    colors.text_dim,
                );
            }
            _ => {}
        }
    }

    fn alone(&mut self, c: &Clip, comp: &Composition, side: usize) -> Option<Arc<Project>> {
        let p = self.shown_project()?;
        let stored = c.picture.as_ref().and_then(|x| x.composition.as_ref());
        if stored.unwrap_or(&Composition::plain()) == comp {
            self.color.alone_mut()[side] = None;
            return Some(p);
        }
        if let Some(a) = &self.color.alone_mut()[side]
            && a.rev == p.rev
            && a.clip == c.id
            && a.wanted == *comp
        {
            return Some(a.project.clone());
        }
        let mut q = (*p).clone();
        if let Some((ti, ci)) = q.find_clip(&q.open_sheet(), c.id) {
            let mut x = q.tracks_mut(&q.open_sheet()).clip_mut(ti, ci);
            x.picture.get_or_insert_with(Default::default).composition = Some(comp.clone());
        }
        let project = Arc::new(q);
        self.color.alone_mut()[side] = Some(Alone {
            rev: p.rev,
            clip: c.id,
            wanted: comp.clone(),
            project: project.clone(),
        });
        Some(project)
    }

    fn effects_picture(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        (side, area_resp): (usize, &egui::Response),
        area: Rect,
        (p, c): (&Project, Timed<&Clip>),
        node: &str,
    ) {
        let comp = self.page_composition(sheet_id, &c);
        let (Some(shown), Some(drawer)) = (self.alone(&c, &comp, side), &self.desk.drawer) else {
            return;
        };
        let cells = drawer.cells(self.color.cells_mut(), ui.ctx());
        let Some(size) = cells.engine.node_size(side, &shown, sheet_id, (c.id, node)) else {
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let picture = {
            use eframe::emath::GuiRounding;
            fit(area.shrink(2.0), size.0 as f32 / size.1.max(1) as f32).round_to_pixels(ppp)
        };
        let look = CellLook {
            colors: self.timeline_colors(),
            pixels: [picture.width(), picture.height()].map(|x| (x * ppp).round() as u32),
            speed: self.page_speed(),
        };
        let at = self.page_at(sheet_id) - Frames::of(p, c).first;
        let texture = (self.color.cells_mut().as_mut()).and_then(|cells| {
            let frame = cells.engine.node(side, at, look);
            cells.texture(side, &frame)
        });
        let painter = ui.painter_at(area);
        painter.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
        if let Some(texture) = texture {
            painter.image(
                texture,
                picture,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        painter.text(
            area.right_top() + vec2(-6.0, 4.0),
            Align2::RIGHT_TOP,
            format!("{}x{}", size.0, size.1),
            FontId::proportional(11.0),
            theme::colors().text_dim,
        );
        self.pattern_handles(sheet_id, ui, area_resp, picture, (c, &comp));
        self.node_handles(sheet_id, ui, area_resp, picture, c, &comp, size);
        self.tracker_paths(ui, area_resp, picture, (&c, &comp));
        self.text_plus_typing(sheet_id, ui, area_resp, picture, (c, &comp), size);
    }

    fn pattern_handles(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        picture: Rect,
        (clip, comp): (Timed<&Clip>, &Composition),
    ) {
        let rev = self.project().map_or(0, |p| p.rev);
        if let Some((at, since)) = self.color.boxed_mut().as_ref().and_then(|b| b.sent)
            && (at != rev || since.elapsed().as_secs_f64() > SETTLE)
        {
            *self.color.boxed_mut() = None;
        }
        let at = self.page_at(sheet_id);
        let frame = self
            .project_shared()
            .map_or(at, |p| Frames::of(&p, clip).file(at)) as f64;
        let size = picture.size();
        let screen = |[x, y]: [f64; 2]| picture.min + vec2(x as f32 * size.x, y as f32 * size.y);
        let place = |p: Pos2| {
            let d = p - picture.min;
            [f64::from(d.x / size.x), f64::from(d.y / size.y)]
        };
        let painter = ui.painter_at(resp.rect);
        let colors = theme::colors();
        let picked = self.inspector.pattern().cloned();
        let hover = ui.input(|i| i.pointer.hover_pos());
        let mut spots: Vec<Marked> = Vec::new();
        let mut handles: Vec<(String, usize, Rect, Area)> = Vec::new();
        let mut searches: Vec<(String, usize, Rect, Area, [f64; 2])> = Vec::new();
        let mut offsets: Vec<(String, usize, Pos2, Area, [f64; 2])> = Vec::new();
        let moving = *self.color.move_offsets();
        for name in self.color.nodes() {
            let Some(t) = comp.node(name).and_then(|n| n.tool.tracker()) else {
                continue;
            };
            if t.operation().takes_corners() {
                let at = |k: u32| {
                    let p = t.patterns.get((k as usize).checked_sub(1)?)?;
                    p.area_at(frame).map(|a| screen(a.center))
                };
                if let [Some(tl), Some(tr), Some(bl), Some(br)] = t.corner_patterns().map(at) {
                    let stroke = Stroke::new(1.0, CORNER_QUAD);
                    for side in [[tl, tr], [tr, br], [br, bl], [bl, tl]] {
                        painter.line_segment(side, stroke);
                    }
                }
            }
            for (k, pattern) in t.patterns.iter().enumerate() {
                let pattern = &pattern.adopted(at as f64);
                let held = (self.color.boxed().as_ref())
                    .filter(|b| b.clip == clip.id && b.node == *name && b.pattern == k);
                let own = pattern.leads();
                let tracked = pattern.tracked_at(frame);
                let together = pattern.path.is_none() || tracked.is_none();
                let moved = held.filter(|b| b.offset.is_none());
                let area = match moved.filter(|b| !own || together || b.edge != Edge::Middle) {
                    Some(b) => b.area,
                    None => match pattern.shown_at(frame) {
                        Some(a) => a,
                        None => continue,
                    },
                };
                let crossed = match moved {
                    Some(b) if b.edge == Edge::Middle => b.area,
                    _ => tracked.unwrap_or(area),
                };
                let half = [area.size[0] / 2.0, area.size[1] / 2.0];
                let r = Rect::from_min_max(
                    screen([area.center[0] - half[0], area.center[1] - half[1]]),
                    screen([area.center[0] + half[0], area.center[1] + half[1]]),
                );
                let on = picked
                    .as_ref()
                    .is_some_and(|(c, n, i)| *c == clip.id && n == name && *i == k);
                let color = if on { colors.accent } else { Color32::WHITE };
                painter.rect_stroke(
                    r,
                    CornerRadius::ZERO,
                    Stroke::new(1.0, color),
                    StrokeKind::Middle,
                );
                let (c, stroke) = (screen(crossed.center), Stroke::new(1.0, color));
                painter.line_segment([c - vec2(HANDLE, 0.0), c + vec2(HANDLE, 0.0)], stroke);
                painter.line_segment([c - vec2(0.0, HANDLE), c + vec2(0.0, HANDLE)], stroke);
                let point = pattern.kind() == PatternKind::Point;
                let indent = if point { 2.0 * HANDLE + 2.0 } else { 0.0 };
                painter.text(
                    r.left_top() + vec2(indent, -(HANDLE + 2.0)),
                    Align2::LEFT_BOTTOM,
                    &pattern.name,
                    FontId::proportional(11.0),
                    color,
                );
                if point {
                    let handle = handle_of(r);
                    painter.rect_filled(handle, CornerRadius::ZERO, color);
                    handles.push((name.clone(), k, handle, area));
                    let search = match held.and_then(|b| b.search) {
                        Some(s) => s,
                        None => pattern.search(),
                    };
                    let half = [search[0] / 2.0, search[1] / 2.0];
                    let outer = Rect::from_min_max(
                        screen([area.center[0] - half[0], area.center[1] - half[1]]),
                        screen([area.center[0] + half[0], area.center[1] + half[1]]),
                    );
                    let near = hover.is_some_and(|h| outer.expand(GRIP).contains(h));
                    if near || held.is_some() {
                        let corners = [
                            outer.left_top(),
                            outer.right_top(),
                            outer.right_bottom(),
                            outer.left_bottom(),
                            outer.left_top(),
                        ];
                        let stroke = Stroke::new(1.0, color);
                        painter.extend(egui::Shape::dashed_line(&corners, stroke, DASH, DASH));
                        searches.push((name.clone(), k, outer, area, search));
                    }
                }
                let followed = match pattern.path {
                    None => area,
                    Some(_) => crossed,
                };
                let shift = held.and_then(|b| b.offset);
                let [x, y] = shift.unwrap_or_else(|| pattern.shift());
                let to = screen([followed.center[0] + x, followed.center[1] - y]);
                if x != 0.0 || y != 0.0 || moving {
                    let line = [screen(followed.center), to];
                    let stroke = Stroke::new(1.0, color);
                    painter.extend(egui::Shape::dashed_line(&line, stroke, DASH, DASH));
                    painter.circle_stroke(to, HANDLE, stroke);
                }
                if moving {
                    offsets.push((name.clone(), k, to, followed, [x, y]));
                }
                spots.push(Marked {
                    node: name.clone(),
                    pattern: k,
                    rect: r,
                    area,
                    middle: c,
                    crossed,
                    own,
                    together,
                });
            }
        }
        if resp.drag_started_by(PointerButton::Primary)
            && self.color.held_mut().is_none()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            let open = |name: &String| !comp.node(name).is_some_and(|n| n.locked);
            let grip = |r: &Rect| r.expand(2.0).contains(press).then_some(Edge::Handle);
            let near = |to: &Pos2| to.distance(press) <= GRIP;
            let hit = offsets
                .iter()
                .rev()
                .filter(|(name, _, to, ..)| open(name) && near(to))
                .map(|(name, k, _, area, s)| (name, *k, Edge::Middle, *area, None, false, Some(*s)))
                .next();
            let hit = hit.or_else(|| {
                let mut found = handles.iter().rev().filter(|(name, ..)| open(name));
                found.find_map(|(name, k, r, area)| {
                    Some((name, *k, grip(r)?, *area, None, true, None))
                })
            });
            let hit = hit.or_else(|| {
                let mut found = spots.iter().rev().filter(|s| open(&s.node));
                found.find_map(|s| {
                    let edge = edge_at(s.rect, s.middle, press)?;
                    let middle = edge == Edge::Middle;
                    let area = if middle && !s.together {
                        s.crossed
                    } else {
                        s.area
                    };
                    Some((&s.node, s.pattern, edge, area, None, s.own && !middle, None))
                })
            });
            let hit = hit.or_else(|| {
                let mut found = searches.iter().rev().filter(|(name, ..)| open(name));
                found.find_map(|(name, k, r, area, s)| {
                    Some((
                        name,
                        *k,
                        search_edge(*r, press)?,
                        *area,
                        Some(*s),
                        false,
                        None,
                    ))
                })
            });
            if let Some((name, k, edge, area, search, handle, offset)) = hit {
                let start = place(press);
                let corner = [
                    area.center[0] - area.size[0] / 2.0,
                    area.center[1] - area.size[1] / 2.0,
                ];
                *self.color.boxed_mut() = Some(Boxed {
                    clip: clip.id,
                    node: name.clone(),
                    pattern: k,
                    edge,
                    area,
                    search,
                    offset,
                    grab: [start[0] - corner[0], start[1] - corner[1]],
                    handle,
                    sent: None,
                });
                self.inspector.pick_pattern(clip.id, name, k);
            }
        }
        let Some(b) = self
            .color
            .boxed_mut()
            .as_mut()
            .filter(|b| b.sent.is_none() && b.clip == clip.id)
        else {
            return;
        };
        if resp.dragged()
            && let Some(to) = ui.input(|i| i.pointer.interact_pos())
        {
            let to = place(to);
            match (b.offset, b.search) {
                (Some(_), _) => {
                    b.offset = Some([to[0] - b.area.center[0], b.area.center[1] - to[1]]);
                }
                (None, Some(s)) => b.search = Some(searched_to(b, s, to)),
                (None, None) => b.area = boxed_to(b, to),
            }
        }
        if !resp.drag_stopped() {
            return;
        }
        b.sent = Some((rev, Instant::now()));
        let mut change = NodeChange {
            pattern: Some((b.pattern + 1) as u32),
            ..Default::default()
        };
        if let Some(o) = b.offset {
            change.pattern_offset = Some(o);
        } else if let Some([w, h]) = b.search {
            change.search_width = Some(w);
            change.search_height = Some(h);
        } else {
            let a = b.area;
            change.pattern_center = Some([a.center[0], 1.0 - a.center[1]]);
            change.pattern_width = Some(a.size[0]);
            change.pattern_height = Some(a.size[1]);
            change.pattern_handle = b.handle;
        }
        let node = b.node.clone();
        self.send_request(Request::Picture(PictureCommand::CompSet {
            clip: ClipRef::Id(clip.id),
            node,
            frame: Some(at),
            change: Box::new(change),
        }));
    }

    #[allow(clippy::too_many_arguments)]
    fn node_handles(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        picture: Rect,
        clip: Timed<&Clip>,
        comp: &Composition,
        (w, h): (u32, u32),
    ) {
        let at = self.page_at(sheet_id);
        let source = at as f64;
        let frame = self
            .project_shared()
            .map_or(at, |p| Frames::of(&p, clip).file(at)) as f64;
        let areas = |pattern: &Pattern| pattern.area_at(frame);
        let (w, h) = (f64::from(w), f64::from(h));
        let scale = f64::from(picture.width()) / w;
        let screen = |[x, y]: [f64; 2]| picture.min + vec2((x * scale) as f32, (y * scale) as f32);
        let pixel = |p: Pos2| {
            let d = p - picture.min;
            [f64::from(d.x) / scale, f64::from(d.y) / scale]
        };
        let painter = ui.painter_at(resp.rect);
        let accent = theme::colors().accent;
        let pointer = ui.input(|i| i.pointer.press_origin().or(i.pointer.hover_pos()));
        let turning = self
            .color
            .held_mut()
            .as_ref()
            .filter(|x| x.sent.is_none() && x.clip == clip.id && x.grip.turns())
            .map(|x| x.node.clone());
        let mut shown = Vec::new();
        let sampled = comp.sampled(source, frame, (w, h));
        for name in self.color.nodes() {
            let Some(node) = sampled.node(name) else {
                continue;
            };
            let gradient = |b: &&Background| b.filled() == BackgroundFill::Gradient;
            if let Some(b) = node.tool.background().filter(gradient) {
                let ends = [b.from(), b.to()].map(|[x, y]| screen([x * w, (1.0 - y) * h]));
                painter.line_segment(ends, Stroke::new(1.5, GRADIENT_LINE));
                for at in ends {
                    painter.circle_filled(at, HANDLE, GRADIENT_POINT);
                }
                shown.push(Shown {
                    name: name.clone(),
                    base: None,
                    middle: [0.0, 0.0],
                    turn: 0.0,
                    spots: vec![(Grip::Start, ends[0]), (Grip::End, ends[1])],
                });
                continue;
            }
            let turned = turning.as_deref() == Some(name.as_str());
            if let Tool::TextPlus(t) = &node.tool {
                let [x, y] = t.middle();
                let middle = [x * w, (1.0 - y) * h];
                let on = screen(middle);
                let mut spots = merge_spots(on, t.turn().to_radians());
                if let Some(edge) = text_edge(t, middle, (w, h)) {
                    let toward = pointer.map_or(middle, pixel);
                    let edges: Vec<(Grip, Pos2)> = edge_spots(&edge, middle, toward)
                        .into_iter()
                        .map(|(g, s)| (g, screen(s)))
                        .collect();
                    let held = (self.color.held().as_ref())
                        .filter(|x| x.sent.is_none() && x.clip == clip.id && x.node == *name)
                        .map(|x| x.grip);
                    let lit = match held {
                        Some(g) => edges.iter().find(|(e, _)| *e == g).copied(),
                        None => pointer.and_then(|p| {
                            (edges.iter())
                                .map(|(g, at)| (*g, *at, reach(*g, *at, p, on)))
                                .filter(|(_, _, d)| *d <= GRIP)
                                .min_by(|a, b| a.2.total_cmp(&b.2))
                                .map(|(g, at, _)| (g, at))
                        }),
                    };
                    let corners = match &edge {
                        TextEdge::Box(c) => Some(c.map(screen)),
                        TextEdge::Ring(_) => None,
                    };
                    draw_text_edge(&painter, &edge, (on, scale), corners, lit);
                    spots.extend(edges);
                }
                draw_merge_grips(&painter, on, &spots, turned);
                shown.push(Shown {
                    name: name.clone(),
                    base: None,
                    middle,
                    turn: t.turn(),
                    spots,
                });
                continue;
            }
            if let Tool::Merge(m) = &node.tool {
                let [x, y] = m.middle();
                let middle = [x * w, (1.0 - y) * h];
                let on = screen(middle);
                if let Some(outline) = merge_outline(m, (w, h)) {
                    let line: Vec<Pos2> = outline.into_iter().map(screen).collect();
                    painter.add(egui::Shape::line(line, Stroke::new(1.0, accent)));
                }
                let spots = merge_spots(on, m.turn().to_radians());
                draw_merge_grips(&painter, on, &spots, turned);
                shown.push(Shown {
                    name: name.clone(),
                    base: None,
                    middle,
                    turn: m.turn(),
                    spots,
                });
                continue;
            }
            let Some(m) = node.tool.mask().filter(|m| m.show_view_controls) else {
                continue;
            };
            let bases = MaskBase::all(node, &sampled, (w, h), &areas);
            let shaping = Shaping::of(m, &node.tool, (w, h), &bases);
            for f in &shaping.figures {
                let line: Vec<Pos2> = f.line().into_iter().map(screen).collect();
                painter.add(egui::Shape::line(line, Stroke::new(1.5, accent)));
            }
            let (Some(first), Some(base)) = (shaping.figures.first(), bases.first()) else {
                continue;
            };
            let spots: Vec<(Grip, Pos2)> = grips(first)
                .into_iter()
                .map(|(g, s)| (g, screen(s)))
                .collect();
            draw_grips(&painter, first, &spots, turned);
            shown.push(Shown {
                name: name.clone(),
                base: Some(*base),
                middle: first.middle,
                turn: m.turn(),
                spots,
            });
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let sides_of = |name: &str| match sampled.node(name).map(|n| &n.tool) {
            Some(Tool::TextPlus(t)) => t.boxed(),
            _ => [0.0; 2],
        };
        if resp.drag_started_by(PointerButton::Primary)
            && self
                .color
                .boxed_mut()
                .as_ref()
                .is_none_or(|b| b.sent.is_some())
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            let near = shown
                .iter()
                .rev()
                .filter(|s| !comp.node(&s.name).is_some_and(|n| n.locked))
                .flat_map(|s| {
                    let middle = screen(s.middle);
                    s.spots
                        .iter()
                        .map(move |(g, at)| (s, *g, reach(*g, *at, press, middle)))
                })
                .filter(|(_, _, d)| *d <= GRIP)
                .min_by(|a, b| a.2.total_cmp(&b.2));
            if let Some((s, grip, _)) = near {
                *self.color.held_mut() = Some(Held {
                    clip: clip.id,
                    node: s.name.clone(),
                    grip,
                    composition: comp.clone(),
                    sent: None,
                    turn: s.turn,
                    center: [s.middle[0] / w, 1.0 - s.middle[1] / h],
                    sides: sides_of(&s.name),
                    last: pixel(press),
                });
            }
        }
        let Some(name) = self
            .color
            .held_mut()
            .as_ref()
            .filter(|x| x.sent.is_none() && x.clip == clip.id)
            .map(|x| x.node.clone())
        else {
            return;
        };
        let Some(s) = shown.iter().find(|s| s.name == name) else {
            *self.color.held_mut() = None;
            return;
        };
        let rev = self.project().map_or(0, |p| p.rev);
        let Some(held) = self.color.held_mut().as_mut() else {
            return;
        };
        if resp.dragged()
            && let Some(to) = pointer
            && let Some(i) = held.composition.index(&name)
        {
            let n = &mut held.composition.nodes[i];
            let values = grip_values(held.grip);
            n.key_list_mut().retain(|k| !values.contains(&k.value));
            let Some(tool) = held
                .composition
                .sampled(source, frame, (w, h))
                .node(&name)
                .map(|x| x.tool.clone())
            else {
                return;
            };
            let n = &mut held.composition.nodes[i];
            let still = pinned(n, held.grip);
            let to = pixel(to);
            if held.grip.turns() {
                held.turn += swept(s.middle, held.last, to);
            }
            let (lo, hi) = Mask::TURNS;
            let angle = Some(held.turn.clamp(lo, hi));
            match (&mut n.tool, &tool) {
                (Tool::Merge(m), Tool::Merge(now)) => {
                    *m = now.clone();
                    match (held.grip.turns(), still) {
                        (true, _) => m.angle = angle,
                        (false, true) => {}
                        (false, false) => {
                            let d = [to[0] - held.last[0], to[1] - held.last[1]];
                            merge_moved(m, held.grip, &mut held.center, d, (w, h));
                        }
                    }
                }
                (Tool::TextPlus(t), Tool::TextPlus(now)) => {
                    *t = now.clone();
                    let d = [to[0] - held.last[0], to[1] - held.last[1]];
                    match (held.grip, still) {
                        (g, _) if g.turns() => t.angle = angle,
                        (_, true) => {}
                        (g, false) if g.sizes() => {
                            let span = (held.last, to);
                            text_sized(&mut held.sides, g, span, (now, s.middle), (w, h));
                            let [width, height] = held.sides;
                            match g {
                                Grip::Side(x, y) => {
                                    if x != 0 {
                                        t.width = Some(width);
                                    }
                                    if y != 0 {
                                        t.height = Some(height);
                                    }
                                }
                                _ => t.width = Some(width),
                            }
                        }
                        (g, false) => {
                            moved(g, &mut held.center, d, (w, h), TextPlus::VALUES);
                            t.center = Some(held.center);
                        }
                    }
                }
                (t, _) => {
                    if let (Some(m), Some(now), Some(base)) = (t.mask_mut(), tool.mask(), &s.base) {
                        *m = now.clone();
                        match (held.grip.turns(), still) {
                            (true, _) => m.angle = angle,
                            (false, true) => {}
                            (false, false) => gripped(m, &tool, (held.grip, to), base, (w, h)),
                        }
                    }
                }
            }
            if let (Tool::Background(b), Some(now)) = (&mut n.tool, tool.background()) {
                *b = now.clone();
                let (lo, hi) = Mask::PLACES;
                let at = [(to[0] / w).clamp(lo, hi), (1.0 - to[1] / h).clamp(lo, hi)];
                match held.grip {
                    Grip::Start => b.start = Some(at),
                    Grip::End => b.end = Some(at),
                    _ => {}
                }
            }
            held.last = to;
        }
        if !resp.drag_stopped() {
            return;
        }
        if held
            .composition
            .node(&name)
            .is_some_and(|n| pinned(n, held.grip))
        {
            *self.color.held_mut() = None;
            return;
        }
        let change = held
            .composition
            .node(&name)
            .map_or_else(NodeChange::default, |n| grip_change(&n.tool, held.grip));
        held.sent = Some((rev, Instant::now()));
        if change != NodeChange::default() {
            self.send_request(Request::Picture(PictureCommand::CompSet {
                clip: ClipRef::Id(clip.id),
                node: name,
                frame: Some(at),
                change: Box::new(change),
            }));
        }
    }

    pub(crate) fn page_at(&self, sheet_id: &SheetId) -> i64 {
        match self.color.away() {
            Some(a) if self.color.seen().as_ref() == Some(&a.clip) => a.at.floor() as i64,
            _ => self
                .page_frames(sheet_id)
                .map_or(0, |(_, _, f)| self.played_frame(&f)),
        }
    }

    fn played_frame(&self, f: &Frames) -> i64 {
        let t = self.snap.timeline.position;
        let part = self.glided_playhead(t) - t as f64;
        let (a, b) = (f.at(t), f.at(t + 1));
        a + ((b - a) as f64 * part).floor() as i64
    }

    fn page_frames(&self, sheet_id: &SheetId) -> Option<(Arc<Project>, Timed, Frames)> {
        let (p, c) = self.page_source(sheet_id)?;
        let f = Frames::of(&p, c.view());
        Some((p, c, f))
    }

    fn page_rate(&self, f: &Frames) -> f64 {
        f.clock.rate(self.fps().as_f64())
    }

    fn page_speed(&self) -> f64 {
        if let Some(r) = self.color.away().as_ref().and_then(|a| a.run) {
            return r.speed;
        }
        let p = self.snap.player(PlayerId::Timeline);
        if p.playing { p.speed } else { 0.0 }
    }

    fn page_source(&self, sheet_id: &SheetId) -> Option<(Arc<Project>, Timed)> {
        let p = self.project_shared()?;
        let c = p.clip(sheet_id, self.effects_clip()?)?.cloned();
        Some((p, c))
    }

    pub(crate) fn page_clock(&self, sheet_id: &SheetId) -> Option<PageClock> {
        if self.desk.page != Page::Effects {
            return None;
        }
        let (_, c, f) = self.page_frames(sheet_id)?;
        let comp = stored_composition(&c);
        Some(PageClock {
            at: self.page_at(sheet_id),
            first: f.first,
            last: f.last,
            mark_in: f.mark_in,
            out: f.mark_out,
            speed: self.page_speed(),
            looping: comp.loop_play,
            ping_pong: comp.ping_pong,
        })
    }

    pub(crate) fn page_time(&mut self, sheet_id: &SheetId, t: PageTime) -> Result<(), String> {
        if self.desk.page != Page::Effects {
            return Err("Show the effects page first".into());
        }
        let (_, c, f) = self
            .page_frames(sheet_id)
            .ok_or("There is no clip at the playhead")?;
        if let Some(at) = t.at {
            self.page_go(&c, &f, at.clamp(f.first, f.last), t.fast);
        }
        if let Some(speed) = t.speed {
            self.page_play(sheet_id, &c, &f, speed);
        }
        Ok(())
    }

    pub(crate) fn page_ask(&self, at: Option<i64>, fast: bool, speed: Option<f64>) {
        self.send_request(Request::Window(WindowCommand::GuiPageTime {
            at,
            fast,
            speed,
        }));
    }

    fn page_go(&mut self, c: &Clip, f: &Frames, n: i64, fast: bool) {
        let away = self
            .color
            .away_mut()
            .as_ref()
            .is_some_and(|a| a.clip == c.id);
        if f.inside(n) {
            let t = f.time(n);
            let held = f.at(t) != n;
            *self.color.away_mut() = (away || held).then(|| Away {
                clip: c.id,
                at: n as f64,
                run: None,
                landing: Some(Instant::now()),
                on: Some(t),
            });
            self.seek(PlayerId::Timeline, t, fast);
            return;
        }
        if self.snap.player(PlayerId::Timeline).playing {
            self.send_request(Request::Window(WindowCommand::PlayerPause {
                viewer: Some(ViewerMode::Timeline),
            }));
        }
        *self.color.away_mut() = Some(Away {
            clip: c.id,
            at: n as f64,
            run: None,
            landing: None,
            on: None,
        });
    }

    fn page_play(&mut self, sheet_id: &SheetId, c: &Clip, f: &Frames, speed: f64) {
        let at = self.page_at(sheet_id);
        let paced = !f.clock.pace.is_normal();
        if speed == 0.0 {
            let rate = self.page_rate(f);
            let mut stopped = None;
            if let Some(a) = self.color.away_mut().as_mut()
                && let Some(r) = a.run.take()
            {
                a.at = match (paced, r.speed > 0.0) {
                    (true, _) => r.at(rate).clamp(f.first as f64, f.last as f64),
                    (false, true) => r.at(rate).min((f.mark_in - 1) as f64),
                    (false, false) => r.at(rate).max((f.mark_out + 1) as f64),
                };
                stopped = paced.then_some(a.at.floor() as i64);
            }
            if self.snap.player(PlayerId::Timeline).playing {
                self.send_request(Request::Window(WindowCommand::PlayerPause {
                    viewer: Some(ViewerMode::Timeline),
                }));
            }
            if let Some(n) = stopped {
                self.page_go(c, f, n, false);
            }
            return;
        }
        let (head, tail) = (at < f.mark_in, at > f.mark_out);
        if paced {
            if self.snap.player(PlayerId::Timeline).playing {
                self.send_request(Request::Window(WindowCommand::PlayerPause {
                    viewer: Some(ViewerMode::Timeline),
                }));
            }
            let from = match (head, tail) {
                (true, _) if speed < 0.0 => f.mark_out,
                (_, true) if speed > 0.0 => f.mark_in,
                _ => at,
            } as f64;
            *self.color.away_mut() = Some(Away {
                clip: c.id,
                at: from,
                run: Some(Run {
                    speed,
                    from,
                    since: Instant::now(),
                }),
                landing: None,
                on: None,
            });
        } else if (head && speed > 0.0) || (tail && speed < 0.0) {
            *self.color.away_mut() = Some(Away {
                clip: c.id,
                at: at as f64,
                run: Some(Run {
                    speed,
                    from: at as f64,
                    since: Instant::now(),
                }),
                landing: None,
                on: None,
            });
        } else if head {
            self.hand_off(c, f, f.mark_out, speed);
        } else if tail {
            self.hand_off(c, f, f.mark_in, speed);
        } else {
            *self.color.away_mut() = None;
            self.send_request(Request::Window(WindowCommand::PlayerPlay {
                speed: Some(speed),
                viewer: Some(ViewerMode::Timeline),
                smooth: false,
            }));
        }
    }

    fn hand_off(&mut self, c: &Clip, f: &Frames, n: i64, speed: f64) {
        let t = f.time(n);
        *self.color.away_mut() = Some(Away {
            clip: c.id,
            at: n as f64,
            run: None,
            landing: Some(Instant::now()),
            on: Some(t),
        });
        self.seek(PlayerId::Timeline, t, false);
        self.send_request(Request::Window(WindowCommand::PlayerPlay {
            speed: Some(speed),
            viewer: Some(ViewerMode::Timeline),
            smooth: false,
        }));
    }

    fn page_tick(&mut self, ctx: &egui::Context, p: &Project, c: Timed<&Clip>) {
        let f = Frames::of(p, c);
        let rate = self.page_rate(&f);
        let player = self.snap.player(PlayerId::Timeline).clone();
        let Some(a) = self.color.away_mut().as_mut() else {
            if player.playing && f.clock.rates.is_some() {
                ctx.request_repaint();
            }
            return;
        };
        if a.clip != c.id {
            *self.color.away_mut() = None;
            return;
        }
        if let Some(since) = a.landing {
            let landed = a.on == Some(player.position);
            let exact = a.on.is_some_and(|t| f.at(t) == a.at as i64);
            if player.playing || (landed && exact) || since.elapsed().as_secs_f64() > SETTLE {
                *self.color.away_mut() = None;
            } else if landed {
                a.landing = None;
            } else {
                ctx.request_repaint();
            }
            return;
        }
        let Some(r) = a.run else {
            if a.on.is_some_and(|t| t != player.position) || player.playing {
                *self.color.away_mut() = None;
            }
            return;
        };
        ctx.request_repaint();
        let t = r.at(rate);
        if !f.clock.pace.is_normal() {
            let (lo, hi) = (f.mark_in as f64, (f.mark_out + 1) as f64);
            let ended = if r.speed > 0.0 { t >= hi } else { t < lo };
            if !ended {
                a.at = t;
                return;
            }
            let comp = stored_composition(&c);
            if !comp.loop_play {
                let edge = if r.speed > 0.0 { f.mark_out } else { f.mark_in };
                self.page_go(&c, &f, edge, false);
                return;
            }
            let speed = if comp.ping_pong { -r.speed } else { r.speed };
            let from = if speed > 0.0 { lo } else { hi - JUST_BELOW };
            a.at = from;
            a.run = Some(Run {
                speed,
                from,
                since: Instant::now(),
            });
            return;
        }
        let crossed = if r.speed > 0.0 {
            t >= f.mark_in as f64
        } else {
            t < (f.mark_out + 1) as f64
        };
        if !crossed {
            a.at = t;
            return;
        }
        let edge = if r.speed > 0.0 { f.mark_in } else { f.mark_out };
        self.hand_off(&c, &f, edge, r.speed);
    }

    fn sync_bounds(&mut self, sheet_id: &SheetId) {
        let want = (self.desk.page == Page::Effects)
            .then(|| self.page_source(sheet_id))
            .flatten()
            .map(|(_, c)| {
                let comp = stored_composition(&c);
                ((c.start, c.end()), (comp.loop_play, comp.ping_pong))
            });
        if want == *self.color.bounds_mut() {
            return;
        }
        *self.color.bounds_mut() = want;
        let command = match want {
            Some(((from, to), (looping, ping_pong))) => WindowCommand::PlayerBounds {
                from: Some(from),
                to: Some(to),
                looping,
                ping_pong,
            },
            None => WindowCommand::PlayerBounds {
                from: None,
                to: None,
                looping: false,
                ping_pong: false,
            },
        };
        self.send_request(Request::Window(command));
    }

    fn time_ruler(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: Option<&Project>,
        clip: Option<Timed<&Clip>>,
    ) {
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), RULER), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let colors = theme::colors();
        painter.rect_filled(rect, CornerRadius::same(2), colors.panel_dark);
        let (Some(p), Some(clip)) = (p, clip) else {
            ui.add_space(BAR);
            return;
        };
        let f = Frames::of(p, clip);
        let (first, last) = (f.first, f.last);
        let whole = (last + 1 - first).max(1) as f64;
        let (v0, v1) = *self.color.view_mut();
        let a = first as f64 + v0 * whole;
        let span = ((v1 - v0) * whole).max(1.0);
        let width = f64::from(rect.width().max(1.0));
        let x_of = |t: f64| rect.left() + ((t - a) / span * width) as f32;
        let (xi, xo) = (x_of(f.mark_in as f64), x_of(f.mark_out as f64));
        let shade = Color32::from_black_alpha(110);
        if xi > rect.left() {
            let r = Rect::from_min_max(rect.min, pos2(xi.min(rect.right()), rect.bottom()));
            painter.rect_filled(r, CornerRadius::ZERO, shade);
        }
        if xo < rect.right() {
            let r = Rect::from_min_max(pos2(xo.max(rect.left()), rect.top()), rect.max);
            painter.rect_filled(r, CornerRadius::ZERO, shade);
        }
        let step = TICKS
            .into_iter()
            .find(|s| *s as f64 * width / span >= LABEL_GAP)
            .unwrap_or(TICKS[TICKS.len() - 1]);
        let minor = match step {
            1 => 1,
            s if s % 5 == 0 => s / 5,
            s => s / 2,
        };
        let mut n = (a / minor as f64).floor() as i64 * minor;
        let end = (a + span).ceil() as i64;
        while n <= end {
            let x = x_of(n as f64);
            let major = n % step == 0;
            let tall = if major { 8.0 } else { 4.0 };
            painter.line_segment(
                [pos2(x, rect.bottom() - tall), pos2(x, rect.bottom())],
                Stroke::new(1.0, colors.text_dim),
            );
            if major {
                painter.text(
                    pos2(x + 3.0, rect.top() + 2.0),
                    Align2::LEFT_TOP,
                    n.to_string(),
                    FontId::proportional(10.0),
                    colors.text_dim,
                );
            }
            n += minor;
        }
        for x in [xi, xo] {
            if rect.x_range().contains(x) {
                painter.line_segment(
                    [pos2(x, rect.top()), pos2(x, rect.bottom())],
                    Stroke::new(1.5, RANGE),
                );
            }
        }
        if let Some(n) = self
            .color
            .picked()
            .and_then(|name| stored_composition(&clip).node(name).cloned())
        {
            for k in n.keys.iter().flat_map(|k| k.keys.iter()) {
                let x = x_of(k.frame as f64);
                if rect.x_range().contains(x) {
                    painter.line_segment(
                        [pos2(x, rect.top() + 4.0), pos2(x, rect.bottom() - 4.0)],
                        Stroke::new(2.0, Color32::WHITE),
                    );
                }
            }
        }
        let x = x_of(self.page_at(sheet_id) as f64);
        if rect.x_range().contains(x) {
            painter.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(2.0, PLAYHEAD),
            );
        }
        if resp.dragged_by(PointerButton::Middle) {
            let by = f64::from(resp.drag_delta().x) / width * (v1 - v0);
            *self.color.view_mut() = slid((v0, v1), -by);
        } else if (resp.clicked()
            || (resp.dragged_by(PointerButton::Primary)
                && (resp.drag_started() || resp.drag_delta().x != 0.0)))
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let t = (a + f64::from(pos.x - rect.left()) / width * span).round() as i64;
            let t = t.clamp(first, last);
            if t != self.page_at(sheet_id) {
                self.page_ask(Some(t), resp.dragged(), None);
            }
        }
        self.color.zoom_bar(ui, whole);
    }

    fn page_transport(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: Option<&Project>,
        clip: Option<Timed<&Clip>>,
    ) {
        ui.allocate_ui(vec2(ui.available_width(), TRANSPORT), |ui| {
            ui.horizontal_centered(|ui| {
                let (Some(p), Some(c)) = (p, clip) else {
                    return;
                };
                let f = Frames::of(p, c);
                let (first, last) = (f.first, f.last);
                let speed = self.page_speed();
                let comp = stored_composition(&c);
                let big = |s: &str| RichText::new(s).size(16.0);
                let mut ask = None;
                if ui.button(big("⏮")).clicked() {
                    ask = Some((Some(first), false, None));
                }
                if ui.selectable_label(speed < 0.0, big("◀")).clicked() {
                    ask = Some((None, false, Some(-1.0)));
                }
                if ui.button(big("⏹")).clicked() {
                    ask = Some((None, false, Some(0.0)));
                }
                if ui.selectable_label(speed > 0.0, big("▶")).clicked() {
                    ask = Some((None, false, Some(1.0)));
                }
                if ui.button(big("⏭")).clicked() {
                    ask = Some((Some(last), false, None));
                }
                let icon = match comp.ping_pong {
                    true => egui_phosphor::regular::ARROWS_LEFT_RIGHT,
                    false => egui_phosphor::regular::REPEAT,
                };
                let r = ui.selectable_label(comp.loop_play, big(icon));
                let mut looped = None;
                if r.clicked() {
                    looped = Some((Some(!comp.loop_play), None));
                }
                r.context_menu(|ui| {
                    for (label, pp) in [("Loop", false), ("Ping Pong", true)] {
                        if ui.radio(comp.ping_pong == pp, label).clicked() {
                            looped = Some((None, Some(pp)));
                            ui.close();
                        }
                    }
                });
                if let Some((on, ping_pong)) = looped {
                    self.send_request(Request::Picture(PictureCommand::CompLoop {
                        clip: ClipRef::Id(c.id),
                        on,
                        ping_pong,
                    }));
                }
                let tracker = |n: &String| comp.node(n).is_some_and(|n| n.tool.tracker().is_some());
                if self.color.nodes_mut().iter().any(tracker) {
                    let on = *self.color.move_offsets();
                    let glyph = big(egui_phosphor::regular::ARROWS_OUT_CARDINAL);
                    if ui
                        .selectable_label(on, glyph)
                        .on_hover_text("Move Offsets")
                        .clicked()
                    {
                        *self.color.move_offsets_mut() = !on;
                    }
                    self.path_tools(sheet_id, ui, &c);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut n = self.page_at(sheet_id);
                    let field = Number::new(&mut n).range(first..=last).speed(0.25);
                    let r = ui.add(field);
                    if r.changed() {
                        ask = Some((Some(n), r.dragged(), None));
                    }
                });
                if let Some((at, fast, speed)) = ask {
                    self.page_ask(at, fast, speed);
                }
            });
        });
    }

    fn tool_row(&mut self, ui: &mut egui::Ui) {
        ui.allocate_ui(vec2(ui.available_width(), TOOLS), |ui| {
            ui.horizontal_centered(|ui| {
                for (i, group) in TOOL_ROW.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    for tool in *group {
                        if ui.button(tool.label()).clicked() {
                            self.add_node(*tool);
                        }
                    }
                }
            });
        });
    }

    fn node_editor(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if !self.tracks_running().is_empty() {
            self.color.graph_mut().calm();
            ui.disable();
        }
        let p = self.project_shared();
        let clip = self.effects_clip().and_then(|id| {
            p.as_ref()
                .and_then(|p| p.clip(sheet_id, id))
                .map(|c| c.clip.clone())
        });
        let Some(clip) = clip else {
            node_editor::empty(ui, "No clip at the playhead");
            return;
        };
        let comp = self.page_composition(sheet_id, &clip);
        let viewed = self.viewers_now(sheet_id);
        let keys = view_keys(&self.snap.bindings);
        let one_copied = self.color.copied_mut().len() == 1;
        let can_paste = !self.color.copied_mut().is_empty();
        let mut menu: Option<(MenuAct, String)> = None;
        let mut paste_here = false;
        let (view, selected, loose, viewers) = self.color.graph_split_mut();
        let graph = Graph {
            salt: egui::IdSalt::new(("effects-node", clip.id)),
            tiles: comp.nodes.iter().map(|n| tile(n, &viewed)).collect(),
            wires: joins(&comp),
            selected,
            current: selected.last().filter(|_| !loose),
            active: theme::colors().accent,
            viewers,
        };
        let done = node_editor::show(
            ui,
            view,
            &graph,
            |ui, name| {
                let Some(n) = comp.node(name) else {
                    return;
                };
                let tool = !n.tool.is_media();
                if let Some(side) = view_on_menu(ui, &keys, &viewed, name) {
                    menu = Some((MenuAct::View(side), name.clone()));
                }
                let items = [
                    (MenuAct::Rename, "Rename", true),
                    (MenuAct::PassThrough, "Pass Through", tool),
                    (MenuAct::Lock, "Locked", true),
                    (MenuAct::Copy, "Copy", tool),
                    (MenuAct::Paste, "Paste", one_copied),
                    (MenuAct::Delete, "Delete", true),
                ];
                for (act, text, on) in items {
                    let item = match act {
                        MenuAct::PassThrough => {
                            ui.add_enabled(on, egui::Button::selectable(n.pass_through, text))
                        }
                        MenuAct::Lock => ui.add(egui::Button::selectable(n.locked, text)),
                        _ => ui.add_enabled(on, egui::Button::new(text)),
                    };
                    if item.clicked() {
                        menu = Some((act, name.clone()));
                        ui.close();
                    }
                }
            },
            |ui| {
                if ui
                    .add_enabled(can_paste, egui::Button::new("Paste"))
                    .clicked()
                {
                    paste_here = true;
                    ui.close();
                }
            },
        );
        if let Some((inside, off)) = done.band {
            let kept = (self.color.picked()).filter(|n| !inside.iter().any(|i| i == n));
            let active = off && kept.is_some();
            let mut nodes = self.color.nodes().to_vec();
            if off {
                nodes.retain(|n| !inside.contains(n));
            } else {
                nodes = inside;
            }
            self.send_request(Request::Window(WindowCommand::GuiNodes(GuiNodes {
                nodes,
                active: Some(active),
                ..Default::default()
            })));
        }
        if let Some(at) = done.spot {
            *self.color.spot_mut() = Some((clip.id, at));
        }
        if paste_here && let Some((_, at)) = *self.color.spot_mut() {
            self.paste_to(PasteTarget::Place(at));
        }
        let commands = done
            .link
            .map(|l| linked(&comp, clip.id, &l))
            .unwrap_or_default();
        self.send_requests(commands, Some("Join Nodes".into()));
        let moves = done
            .moved
            .into_iter()
            .map(|(node, to)| {
                Request::Picture(PictureCommand::CompSet {
                    clip: ClipRef::Id(clip.id),
                    node,
                    frame: None,
                    change: Box::new(NodeChange {
                        place: Some(to),
                        ..Default::default()
                    }),
                })
            })
            .collect();
        self.send_requests(moves, Some("Move Nodes".into()));
        if let Some(name) = done.pointed {
            self.color.select(vec![name]);
        }
        if let Some((name, side)) = done.viewed {
            self.toggle_view(sheet_id, &name, side);
        }
        if let Some((name, side)) = done.flung {
            self.set_view(side, &name);
            self.send_request(Request::Window(WindowCommand::GuiNodes(Default::default())));
        }
        if let Some((act, node)) = menu {
            self.menu_act(sheet_id, act, node);
        }
        let send_nodes = |nodes: Vec<String>| {
            Request::Window(WindowCommand::GuiNodes(GuiNodes {
                nodes,
                ..Default::default()
            }))
        };
        match done.picked {
            Some((name, Pick::Active)) => {
                let mut nodes = self.color.nodes().to_vec();
                nodes.retain(|n| *n != name);
                nodes.push(name);
                self.send_request(send_nodes(nodes));
            }
            Some((name, Pick::Toggle)) => {
                let mut nodes = self.color.nodes().to_vec();
                match nodes.iter().position(|n| *n == name) {
                    Some(i) => {
                        nodes.remove(i);
                    }
                    None => nodes.push(name),
                }
                self.send_request(send_nodes(nodes));
            }
            Some((name, Pick::Only)) => self.send_request(send_nodes(vec![name])),
            None if done.clicked => match done.unlink {
                Some((to, s)) => {
                    let off = join_command(clip.id, (&to, which(s)), None);
                    self.send_requests(vec![off], Some("Join Nodes".into()));
                }
                None if !self.color.nodes_mut().is_empty() => {
                    self.send_request(Request::Window(WindowCommand::GuiNodes(Default::default())));
                }
                None => {}
            },
            None => {}
        }
    }

    pub(crate) fn set_node_view(
        &mut self,
        zoom: Option<vidcut_commands::NodeZoom>,
        list: Option<bool>,
        wide: Option<bool>,
    ) {
        match (zoom, self.desk.page) {
            (Some(z), Page::Effects) => self.color.graph_mut().ask(z),
            (Some(z), _) => self.color.grade_view_mut().ask(z),
            (None, _) => {}
        }
        *self.color.grade_list_mut() = list.unwrap_or(*self.color.grade_list_mut());
        *self.color.grade_wide_mut() = wide.unwrap_or(*self.color.grade_wide_mut());
    }

    pub(crate) fn node_zoom(&self) -> f64 {
        f64::from(match self.desk.page {
            Page::Effects => self.color.graph().zoom(),
            _ => self.color.grade_view().zoom(),
        })
    }

    fn node_keys(&mut self, sheet_id: &SheetId, fired: &Fired, mine: &Fired) {
        if mine.pressed(Action::PassThrough) {
            self.pass_through(sheet_id);
        }
        if mine.pressed(Action::LockNode) {
            self.lock_nodes(sheet_id);
        }
        for (side, action) in [Action::ViewLeft, Action::ViewRight]
            .into_iter()
            .enumerate()
        {
            if mine.struck(action)
                && let Some(node) = self.color.picked().map(str::to_string)
            {
                self.toggle_view(sheet_id, &node, side);
            }
        }
        if mine.struck(Action::ClearViewers) {
            self.empty_viewers();
        }
        if mine.struck(Action::RenameNode) {
            self.start_rename();
        }
        if (fired.struck(Action::Delete) || fired.struck(Action::DeleteSelected))
            && !self.delete_path_points(sheet_id)
        {
            let names = self.color.nodes().to_vec();
            self.delete_nodes(sheet_id, names);
        }
        if fired.struck(Action::Copy) {
            self.copy_node(sheet_id, false);
        }
        if fired.struck(Action::Cut) {
            self.copy_node(sheet_id, true);
        }
        if fired.pressed(Action::Paste) {
            self.paste_node();
        }
        if fired.pressed(Action::SelectAll) {
            self.select_all(sheet_id, true);
        }
        if fired.pressed(Action::SelectNothing) {
            self.select_all(sheet_id, false);
        }
        if mine.pressed(Action::SelectTool) {
            self.open_select_tool(sheet_id);
        }
    }

    pub(crate) fn effects_keys(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        fired: &Fired,
        input: &egui::InputState,
    ) {
        let bindings = self.snap.bindings.clone();
        let mine = Fired::of_panel(&bindings, input, Panel::Effects);
        self.effects_fired(sheet_id, ctx, fired, &mine, input);
    }

    pub(crate) fn effects_fired(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        fired: &Fired,
        mine: &Fired,
        input: &egui::InputState,
    ) {
        let bindings = self.snap.bindings.clone();
        if mine.pressed(Action::PreviousNodeKeyframe) {
            self.node_key_step(sheet_id, -1);
        }
        if mine.pressed(Action::NextNodeKeyframe) {
            self.node_key_step(sheet_id, 1);
        }
        if mine.pressed(Action::NodeOriginalSize) {
            self.color
                .graph_mut()
                .ask(vidcut_commands::NodeZoom::Original);
        }
        if self.picked_path().is_some() {
            for (action, tool) in [
                (Action::InsertAndModify, PathTool::InsertAndModify),
                (Action::ModifyOnly, PathTool::ModifyOnly),
            ] {
                if mine.pressed(action) {
                    *self.color.path_tool_mut() = tool;
                }
            }
        }
        if self.tracks_running().is_empty() {
            self.node_keys(sheet_id, fired, mine);
        }
        if input.key_pressed(egui::Key::Escape) && !self.inspector.stopping() {
            self.stop_tracks();
        }
        self.register_and_pin_keys(sheet_id, fired);
        let Some((_, _, f)) = self.page_frames(sheet_id) else {
            return;
        };
        let (first, last) = (f.first, f.last);
        let fps = self.page_rate(&f).round().max(1.0) as i64;
        let speed = self.page_speed();
        let at = self.page_at(sheet_id);
        let to = |t: i64| (Some(t.clamp(first, last)), None);
        let mut asks = Vec::new();
        if fired.pressed(Action::PlayOrStop) {
            asks.push((None, Some(if speed == 0.0 { 1.0 } else { 0.0 })));
        }
        if fired.struck(Action::Stop) {
            asks.push((None, Some(0.0)));
        }
        let shuttle_step = self.snap.shuttle_step;
        let shuttle_keys = crate::frame::shortcuts::shuttle_keys(fired, &bindings, input);
        for jkl in (self.viewer).jkl(shuttle_keys, false, (speed, shuttle_step)) {
            asks.push(match jkl {
                Jkl::Play(dir) => (
                    None,
                    Some(crate::panels::timeline::tools::faster(
                        speed,
                        dir,
                        shuttle_step,
                    )),
                ),
                Jkl::Ramp(s) | Jkl::Slow(s) => (None, Some(s)),
                Jkl::Step(dir) => to(at + dir as i64),
                Jkl::Stop => (None, Some(0.0)),
            });
        }
        self.viewer.repaint_for_jkl(ctx, input.time);
        let moves = [
            (fired.pressed(Action::FrameBack), at - 1),
            (fired.pressed(Action::FrameForward), at + 1),
            (
                fired.pressed(Action::SecondBack) && !mine.pressed(Action::SourceStart),
                at - fps,
            ),
            (
                fired.pressed(Action::SecondForward) && !mine.pressed(Action::SourceEnd),
                at + fps,
            ),
            (mine.pressed(Action::SourceStart), first),
            (mine.pressed(Action::SourceEnd), last),
            (mine.pressed(Action::ClipIn), f.mark_in),
            (mine.pressed(Action::ClipOut), f.mark_out),
        ];
        for (_, t) in moves.into_iter().filter(|(on, _)| *on) {
            asks.push(to(t));
        }
        for (at, speed) in asks {
            self.page_ask(at, false, speed);
        }
    }
}
