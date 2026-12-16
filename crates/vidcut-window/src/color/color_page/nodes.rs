use crate::bridge;
use crate::color::node_editor;
use crate::color::node_editor::{Dropped, Graph, Pick, SHOT_HEIGHT};
use crate::workspace::Workspace;
use egui::{Color32, CursorIcon, Rect, Response, Stroke, Ui};
use egui_phosphor::regular as icon;
use serde_json::{Value, json};
use std::time::Instant;
use vidcut_commands::{GradeAdd, GradePalette, Page};
use vidcut_project::grade::GradeLevel;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    ClipId, Grade, GradeNode, Project, QualifierMode, QualifierPickOp, WindowKind,
};
use vidcut_project::scopes::{ShotsOf, ShotsWanted};
use vidcut_project::shortcuts::{Action, Panel};

use super::graph::{connect, field_menu, grade_links, grade_pick, leads, node_menu, tiles, wires};
use super::model::{
    ADDS, CURRENT, FieldAct, LANDING, LOAD_MEMORY_KEYS, MEMORY_KEYS, NodeAct, Port, SHOT_STEP,
    SWITCHING, WINDOW_ADDS, last_corrector, qualifier_held, stepped, switched_to,
};
use super::qualifiers::{command, from_number, params, to_number, window_target};
use super::wheels::layer_dots;
use vidcut_project::lookup;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::lookup::grade_mattes;

impl Workspace {
    pub(in crate::color) fn settle_grade(&mut self, sheet_id: &SheetId, of: &GradeOf, g: &Grade) {
        let open = (self.project().and_then(|p| p.sheet_key())).unwrap_or_default();
        let clip = matches!(of, GradeOf::Timeline)
            .then(|| self.color_clip())
            .flatten();
        let switching = self.snap.switching_clips;
        let page = &mut self.color;
        let was = page.grade_nodes.last().copied();
        let seen = page.grade_seen.as_ref();
        if seen.is_none_or(|(t, o, _)| *t != open || o != of) {
            if let (Some((t, o, _)), Some(n)) = (page.grade_seen.take(), was) {
                page.grade_left.insert((t, o), n);
            }
            let kept = page.grade_left.get(&(open.clone(), of.clone())).copied();
            page.pick_grade(vec![switched_to(g, switching, kept, was)], false);
            page.grade_seen = Some((open, of.clone(), clip));
            page.grade_coming = None;
            page.grade_view.stop();
            page.grade_spot = None;
            page.grade_keys.forget();
        } else if seen.is_some_and(|(_, _, c)| *c != clip) {
            let n = switched_to(g, switching, was, was);
            if Some(n) != was {
                page.pick_grade(vec![n], false);
            }
            page.grade_seen = Some((open, of.clone(), clip));
        }
        if (page.grade_coming).is_some_and(|(n, t)| g.node(n).is_some() || t.elapsed() > LANDING) {
            page.grade_coming = None;
        }
        let coming = page.grade_coming.map(|(n, _)| n);
        let before = page.grade_nodes.len();
        let last = page.grade_nodes.last().copied();
        page.grade_nodes
            .retain(|n| g.node(*n).is_some() || Some(*n) == coming);
        if page.grade_nodes.last().copied() != last || page.grade_nodes.len() < 2 {
            page.grade_loose = false;
        }
        if page.grade_nodes.is_empty() && before > 0 {
            page.pick_grade(last_corrector(g, |_| true).into_iter().collect(), false);
        }
        self.keep_ripple_base(sheet_id, of, g);
    }

    pub(super) fn keep_ripple_base(&mut self, sheet_id: &SheetId, of: &GradeOf, g: &Grade) {
        let n = self
            .color
            .current_grade_node(g)
            .filter(|n| g.corrector(*n).is_some());
        let key = n
            .filter(|_| matches!(of, GradeOf::Clip(..)))
            .map(|n| (of.clone(), n));
        if self.color.ripple_base.as_ref().map(|(k, _)| k) == key.as_ref() {
            return;
        }
        let base = key.and_then(|(of, n)| {
            let copied = lookup::grade::copy(self.project()?, sheet_id, &of, n).ok()?;
            Some(((of, n), copied))
        });
        self.color.ripple_base = base;
    }

    pub(super) fn ripple_params(&self, sheet_id: &SheetId) -> Option<Value> {
        let (of, _, g) = self.grade_shown(sheet_id)?;
        let GradeOf::Clip(clip, layer) = &of else {
            return None;
        };
        let n = self.color.current_grade_node(&g)?;
        let ((at, node), before) = self.color.ripple_base.as_ref()?;
        if *at != of || *node != n {
            return None;
        }
        let clips: Vec<ClipId> = (self.snap.selection.thumbnails.iter().copied())
            .filter(|c| c != clip)
            .collect();
        (!clips.is_empty()).then(|| {
            json!({
                "clip": clip, "layer": layer, "node": n,
                "before": before.raw(), "fps": before.fps(), "clips": clips,
            })
        })
    }

    pub(super) fn ripple_group_params(&self, sheet_id: &SheetId) -> Option<Value> {
        let (of, _, g) = self.grade_shown(sheet_id)?;
        let GradeOf::Clip(clip, layer) = &of else {
            return None;
        };
        let n = self.color.current_grade_node(&g)?;
        let ((at, node), before) = self.color.ripple_base.as_ref()?;
        if *at != of || *node != n {
            return None;
        }
        let p = self.project()?;
        let peers = lookup::color_groups::peers(p, &p.open_sheet(), *clip).ok()?;
        (!peers.is_empty()).then(|| {
            json!({
                "clip": clip, "layer": layer, "node": n,
                "before": before.raw(), "fps": before.fps(), "group": true,
            })
        })
    }

    pub(super) fn append_node_params(&self, sheet_id: &SheetId) -> Option<Value> {
        let (of, _, g) = self.grade_shown(sheet_id)?;
        let GradeOf::Clip(clip, layer) = &of else {
            return None;
        };
        let n = self
            .color
            .current_grade_node(&g)
            .filter(|n| g.corrector(*n).is_some())?;
        let clips: Vec<ClipId> = (self.snap.selection.thumbnails.iter().copied())
            .filter(|c| c != clip)
            .collect();
        (!clips.is_empty())
            .then(|| json!({ "clip": clip, "layer": layer, "node": n, "clips": clips }))
    }

    pub(super) fn select_added(&mut self, g: &Grade, add: GradeAdd, node: Option<u32>) {
        let frame = self.project().map_or([0.0; 2], Project::frame_size);
        let Some(n) = bridge::ask().node_added(g, add, node, frame) else {
            return;
        };
        self.color.pick_grade(vec![n], false);
        self.color.grade_coming = Some((n, Instant::now()));
    }

    pub(crate) fn qualifier_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &Ui,
        resp: &Response,
        picture: Rect,
    ) -> bool {
        if self.desk.page != Page::Color || self.color.palette != GradePalette::Qualifier {
            self.color.pick_drag = None;
            return false;
        }
        let Some((of, _, stored)) = self.grade_shown(sheet_id) else {
            self.color.pick_drag = None;
            return false;
        };
        let Some(n) = self.color.current_grade_node(&stored) else {
            self.color.pick_drag = None;
            return false;
        };
        let frame = self.grade_frame(sheet_id, &of);
        let grade = self.color.held_grade(&of, n).unwrap_or(&stored);
        let corrector = grade
            .node(n)
            .is_some_and(|d| !d.tool.is_mixer() && !d.locked);
        let Some(q) = qualifier_held(grade, n, frame) else {
            self.color.pick_drag = None;
            return false;
        };
        if of.clip().is_none()
            || !corrector
            || !matches!(
                q.mode,
                QualifierMode::Rgb | QualifierMode::Lum | QualifierMode::ThreeD
            )
        {
            self.color.pick_drag = None;
            return false;
        }
        let painter = ui.painter_at(picture);
        let to_screen = |pt: [f64; 2]| {
            egui::pos2(
                picture.left() + pt[0] as f32 * picture.width(),
                picture.top() + pt[1] as f32 * picture.height(),
            )
        };
        if q.mode == QualifierMode::ThreeD && self.color.show_3d_paths {
            for s in &q.strokes {
                let base = match s.add {
                    true => Color32::from_rgb(70, 150, 255),
                    false => Color32::from_rgb(240, 75, 75),
                };
                let color = match s.enabled {
                    true => base,
                    false => base.gamma_multiply(0.35),
                };
                let pts: Vec<egui::Pos2> = s.points.iter().copied().map(to_screen).collect();
                if pts.len() >= 2 {
                    painter.add(egui::Shape::line(pts, Stroke::new(2.0, color)));
                } else if let Some(&p0) = pts.first() {
                    painter.circle_filled(p0, 3.0, color);
                }
            }
        }
        let hover = ui.input(|i| i.pointer.hover_pos());
        if hover.is_some_and(|p| picture.contains(p)) {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
        let active_op = if alt {
            QualifierPickOp::Subtract
        } else if shift {
            QualifierPickOp::Add
        } else {
            self.color.qualifier_op
        };
        let to_norm = |p: egui::Pos2| {
            let rel = (p - picture.left_top()) / picture.size();
            [
                f64::from(rel.x.clamp(0.0, 1.0)),
                f64::from(rel.y.clamp(0.0, 1.0)),
            ]
        };
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = resp.interact_pointer_pos().filter(|p| picture.contains(*p))
        {
            self.color.pick_drag = Some(vec![to_norm(p)]);
        }
        if resp.dragged_by(egui::PointerButton::Primary)
            && let Some(pts) = self.color.pick_drag.as_mut()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let next = to_norm(p);
            let far = pts.last().is_none_or(|prev| {
                let dx = (next[0] - prev[0]) * f64::from(picture.width());
                let dy = (next[1] - prev[1]) * f64::from(picture.height());
                dx * dx + dy * dy >= 4.0
            });
            if far {
                pts.push(next);
            }
            let live_color = match active_op {
                QualifierPickOp::Subtract | QualifierPickOp::SubtractSoft => {
                    Color32::from_rgb(240, 75, 75)
                }
                _ => Color32::from_rgb(70, 150, 255),
            };
            let screen_pts: Vec<egui::Pos2> = pts.iter().copied().map(to_screen).collect();
            if screen_pts.len() >= 2 {
                painter.add(egui::Shape::line(screen_pts, Stroke::new(2.0, live_color)));
            }
        }
        if resp.drag_stopped_by(egui::PointerButton::Primary)
            && let Some(pts) = self.color.pick_drag.take()
            && !pts.is_empty()
        {
            let mut params = of.fields("clip");
            params.insert("node".into(), json!(n));
            params.insert("places".into(), json!(pts));
            params.insert("op".into(), json!(active_op));
            self.send("grade.qualifier.pick", Value::Object(params));
        } else if resp.clicked_by(egui::PointerButton::Primary)
            && let Some(p) = resp.interact_pointer_pos().filter(|p| picture.contains(*p))
        {
            self.color.pick_drag = None;
            let at = to_norm(p);
            let mut params = of.fields("clip");
            params.insert("node".into(), json!(n));
            params.insert("place".into(), json!(at));
            params.insert("op".into(), json!(active_op));
            self.send("grade.qualifier.pick", Value::Object(params));
        }
        true
    }

    pub(crate) fn pick_grade_nodes(
        &mut self,
        sheet_id: &SheetId,
        nodes: Vec<u32>,
        current: Option<u32>,
    ) -> Result<(), String> {
        let (of, _, g) = self
            .grade_shown(sheet_id)
            .ok_or(match self.shown_level(sheet_id) {
                GradeLevel::Timeline => "There is no timeline",
                _ => "There is no clip at the playhead",
            })?;
        if let Some(missing) = (nodes.iter().chain(&current)).find(|n| g.node(**n).is_none()) {
            return Err(format!("the grade has no node {missing}"));
        }
        let mut kept: Vec<u32> = Vec::new();
        for n in nodes {
            kept.retain(|k| *k != n);
            kept.push(n);
        }
        if let Some(c) = current.filter(|c| !leads(&g, *c)) {
            return Err(format!(
                "node {c}: a splitter or a combiner is never current"
            ));
        }
        self.settle_grade(sheet_id, &of, &g);
        let was = self.color.current_grade_node(&g);
        let current = (current.or(kept.iter().rev().copied().find(|n| leads(&g, *n)))).or(was);
        let (kept, loose) = grade_pick(kept, current);
        self.color.pick_grade(kept, loose);
        Ok(())
    }

    pub(crate) fn color_keys(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if self.desk.page != Page::Color || self.project().is_none() {
            return;
        }
        let bindings = self.snap.bindings.clone();
        let mut mine: Vec<Action> = Vec::new();
        let mut keep = |found: Option<(Action, bool)>| match found {
            Some((a, repeat)) => {
                if !repeat {
                    mine.push(a);
                }
                false
            }
            _ => true,
        };
        let clipboard = |a: &(Action, bool)| matches!(a.0, Action::Copy | Action::Paste);
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let own = crate::shortcuts::owner(&bindings, Panel::Color, e);
                let app = || crate::shortcuts::owner(&bindings, Panel::App, e).filter(clipboard);
                keep(own.or_else(app))
            })
        });
        self.grade_keys_struck(sheet_id, &mine);
    }

    pub(crate) fn grade_keys_struck(&mut self, sheet_id: &SheetId, mine: &[Action]) {
        let struck = |a: Action| mine.contains(&a);
        for (action, add) in ADDS {
            if struck(action) {
                self.add_grade_node(sheet_id, add, None);
            }
        }
        for (action, kind) in WINDOW_ADDS {
            if struck(action) {
                self.add_grade_node(sheet_id, GradeAdd::Serial, Some(kind));
            }
        }
        if struck(Action::AddStaticKeyframe) {
            self.add_grade_key(sheet_id, vidcut_project::model::GradeKeyKind::Static);
        }
        if struck(Action::GrabStill) {
            self.grab_still(sheet_id);
        }
        for (action, slot) in MEMORY_KEYS {
            if struck(action) {
                self.save_memory(sheet_id, slot);
            }
        }
        for (action, slot) in LOAD_MEMORY_KEYS {
            if struck(action) {
                self.load_memory(sheet_id, slot);
            }
        }
        if struck(Action::PreviewMemory) {
            self.toggle_preview_memory(sheet_id);
        }
        if struck(Action::ImageWipe) {
            self.toggle_wipe();
        }
        if struck(Action::InvertWipe) {
            self.color.invert_wipe();
        }
        if struck(Action::SplitScreen) {
            self.color.toggle_split_screen();
        }
        if struck(Action::PreviousStill) {
            self.step_wipe_still(-1);
        }
        if struck(Action::NextStill) {
            self.step_wipe_still(1);
        }
        for (action, prior) in [
            (Action::ApplyGradeOneClipPrior, 1),
            (Action::ApplyGradeTwoClipsPrior, 2),
        ] {
            if struck(action) {
                self.send("grade.apply", json!({ "prior": prior }));
            }
        }
        for (action, go, _) in crate::color::window_tracker::TRACK_KEYS {
            if struck(action) {
                self.window_track_go(sheet_id, go);
            }
        }
        for action in [
            Action::GradeVersionPrevious,
            Action::GradeVersionNext,
            Action::GradeVersionAdd,
            Action::GradeVersionDefault,
        ] {
            if struck(action) {
                self.grade_version_key(sheet_id, action);
            }
        }
        let whole = self.strip_grades();
        if let Some((clip, clips)) = &whole {
            if struck(Action::Copy) {
                self.send("grade.copy", json!({ "clip": clip }));
            }
            if struck(Action::Paste) && self.snap.grade_clipboard {
                self.send("grade.apply", json!({ "clips": clips }));
            }
        }
        let Some((of, _, g)) = self.grade_shown(sheet_id) else {
            return;
        };
        self.settle_grade(sheet_id, &of, &g);
        let current = self.color.current_grade_node(&g);
        let corrector = current.filter(|n| g.corrector(*n).is_some());
        let extractable = current.filter(|n| {
            g.node(*n)
                .is_some_and(|d| !d.tool.is_mixer() || d.tool.compound().is_some())
        });
        if let Some(n) = extractable
            && struck(Action::ExtractNode)
        {
            self.grade_node_act(&of, &g, (NodeAct::Extract, n));
        }
        if let Some(n) = corrector
            && struck(Action::ResetNodeGrade)
        {
            self.grade_node_act(&of, &g, (NodeAct::Reset, n));
        }
        if let Some(n) = corrector
            && struck(Action::AutoColor)
        {
            self.auto_color(&of, n);
        }
        if let Some(n) = corrector.filter(|_| whole.is_none()) {
            if struck(Action::Copy) {
                self.send("grade.copy", params(&of, "clip", json!({ "node": n })));
            }
            if struck(Action::Paste) && self.snap.node_clipboard {
                self.send("grade.paste", params(&of, "clips", json!({ "node": n })));
            }
        }
        if struck(Action::DeleteNode)
            && !self.delete_window_points(sheet_id)
            && !self.delete_mask_click(sheet_id)
        {
            let picked: Vec<u32> = (self.color.picked_grade().iter())
                .copied()
                .filter(|n| g.node(*n).is_some())
                .collect();
            self.delete_grade_nodes(&of, &g, &picked);
        }
        if struck(Action::SwitchSelectedNodes) {
            let picked = self.color.grade_nodes.clone();
            let label = "Enable/Disable Selected Nodes";
            self.switch_grade_nodes(&of, &g, Some(&picked), label);
        }
        if struck(Action::SwitchAllNodes) {
            self.switch_grade_nodes(&of, &g, None, "Enable/Disable All Nodes");
        }
        for (action, forward) in [(Action::PreviousNode, false), (Action::NextNode, true)] {
            if struck(action)
                && let Some(n) = stepped(&g, self.color.current_grade_node(&g), forward)
            {
                self.send("gui.grade_nodes", json!({ "nodes": [n] }));
            }
        }
        for (action, act) in [
            (Action::ResetGradesKeepNodes, FieldAct::KeepNodes),
            (Action::ResetAllGrades, FieldAct::ResetAll),
        ] {
            if struck(action) {
                self.grade_field_act(&of, &g, act);
            }
        }
    }

    pub(super) fn auto_color(&mut self, of: &GradeOf, n: u32) {
        if let GradeOf::Timeline = of {
            return;
        }
        let mut params = window_target(of);
        params.insert("node".into(), json!(n));
        params.insert("at".into(), json!(self.snap.timeline.position));
        self.send("grade.auto_color", Value::Object(params));
    }

    pub(super) fn switch_grade_nodes(
        &mut self,
        of: &GradeOf,
        g: &Grade,
        picked: Option<&[u32]>,
        label: &str,
    ) {
        let nodes: Vec<(u32, bool)> = (g.nodes.iter().zip(1u32..))
            .filter(|(_, n)| picked.is_none_or(|p| p.contains(n)))
            .map(|(d, n)| (n, d.on))
            .collect();
        let to = match picked {
            Some(p) => match p.last().and_then(|n| g.node(*n)) {
                Some(d) => !d.on,
                None => return,
            },
            None => !nodes.iter().any(|(_, on)| *on),
        };
        let commands = (nodes.iter())
            .filter(|(_, on)| *on != to)
            .map(|(n, _)| {
                let more = json!({ "node": n, "on": to });
                command("grade.set", params(of, "clips", more))
            })
            .collect();
        self.color.graded = None;
        self.send_all(commands, label);
    }

    pub(super) fn delete_grade_nodes(&mut self, of: &GradeOf, g: &Grade, gone: &[u32]) {
        if gone.is_empty() {
            return;
        }
        let mut order = gone.to_vec();
        order.sort_unstable_by(|a, b| b.cmp(a));
        order.dedup();
        let mut left = g.clone();
        let mut now: Vec<Option<u32>> = (0..=g.last()).map(Some).collect();
        let mut commands = Vec::new();
        for n in order {
            let Some(at) = now.get(n as usize).copied().flatten() else {
                continue;
            };
            let Ok(out) = bridge::ask().node_removed(&mut left, at) else {
                continue;
            };
            commands.push(command(
                "grade.remove",
                params(of, "clip", json!({ "node": at })),
            ));
            for k in &mut now {
                *k = k.filter(|c| !out.contains(c)).map(|c| {
                    let below = out.iter().filter(|o| **o < c).count();
                    c - below as u32
                });
            }
        }
        let last = last_corrector(&left, |_| true);
        self.color.pick_grade(last.into_iter().collect(), false);
        self.color.graded = None;
        self.send_all(commands, "Delete Node");
    }

    pub(super) fn add_grade_node(
        &mut self,
        sheet_id: &SheetId,
        add: GradeAdd,
        window: Option<WindowKind>,
    ) {
        let Some((of, _, g)) = self.grade_shown(sheet_id) else {
            return;
        };
        self.settle_grade(sheet_id, &of, &g);
        let node = self.color.current_grade_node(&g);
        let d = node.and_then(|n| g.node(n));
        let mixer = d.is_some_and(|d| d.tool.is_mixer());
        let serial = matches!(add, GradeAdd::Serial | GradeAdd::SplitterCombiner);
        if mixer && !serial && !matches!(add, GradeAdd::Before | GradeAdd::Append) {
            return;
        }
        if d.is_some_and(GradeNode::takes_keys) && add != GradeAdd::Append {
            return;
        }
        self.grade_add_sent(&of, &g, (add, node), window);
    }

    pub(super) fn grade_add_sent(
        &mut self,
        of: &GradeOf,
        g: &Grade,
        (add, node): (GradeAdd, Option<u32>),
        window: Option<WindowKind>,
    ) {
        let mut more = match (add, node) {
            (GradeAdd::Append, _) => json!({ "add": add }),
            (_, Some(n)) => json!({ "add": add, "node": n }),
            (_, None) => return,
        };
        if let Some(w) = window {
            more["window"] = json!(w);
        }
        self.select_added(g, add, node);
        self.send("grade.add", params(of, "clip", more));
    }

    pub(super) fn grade_dropped(
        &mut self,
        sheet_id: &SheetId,
        of: &GradeOf,
        dropped: Dropped<Port>,
    ) {
        match dropped {
            Dropped::Swap(Port::Node(a), Port::Node(b)) => {
                let more = json!({ "node": a, "with": b });
                self.send("grade.swap", params(of, "clip", more));
            }
            Dropped::Copy(Port::Node(a), Port::Node(b)) => {
                let copied = self
                    .project()
                    .map(|p| lookup::grade::copy(p, sheet_id, of, a));
                if let Some(Ok(copied)) = copied {
                    let mut more = copied.reply("settings");
                    more["node"] = json!(b);
                    self.send("grade.paste", params(of, "clips", more));
                }
            }
            Dropped::Insert {
                node: Port::Node(n),
                wire: (from, to, slot),
                place,
            } => {
                let (Some(from), Some(to)) = (from_number(from), to_number(to)) else {
                    return;
                };
                let set = json!({ "node": n, "place": place });
                let take = json!({ "node": n, "from": from });
                let give = json!({ "node": to, "input": slot, "from": n });
                let commands = vec![
                    command("grade.set", params(of, "clips", set)),
                    command("grade.connect", params(of, "clip", take)),
                    command("grade.connect", params(of, "clip", give)),
                ];
                self.send_all(commands, "Insert Node");
            }
            _ => {}
        }
    }

    pub(super) fn grade_node_act(&mut self, of: &GradeOf, g: &Grade, (act, n): (NodeAct, u32)) {
        let Some(d) = g.node(n) else {
            return;
        };
        let matte = |i: usize| {
            let p = self.project()?;
            let GradeOf::Clip(id, _) = of else {
                return None;
            };
            Some(
                grade_mattes::choices(p, &p.open_sheet(), *id)?
                    .all()
                    .nth(i)?
                    .id
                    .clone(),
            )
        };
        let matte = match act {
            NodeAct::AddMatte(i) | NodeAct::SelectMatte(i) => match matte(i) {
                Some(m) => m,
                None => return,
            },
            _ => String::new(),
        };
        match act {
            NodeAct::Add(add) => {
                self.grade_add_sent(of, g, (add, Some(n)), None);
                return;
            }
            NodeAct::AddMatte(_) => {
                let more = json!({ "add": GradeAdd::Matte, "node": n, "matte": matte });
                self.send("grade.add", params(of, "clip", more));
                return;
            }
            NodeAct::Delete => {
                self.delete_grade_nodes(of, g, &[n]);
                return;
            }
            NodeAct::Label => {
                let page = &mut self.color;
                page.grade_view.name(Port::Node(n), d.label.clone());
                return;
            }
            NodeAct::DeleteShared(s) => {
                self.send("grade.shared.delete", json!({ "shared": s }));
                return;
            }
            _ => {}
        }
        let set = |more: Value| {
            let mut more = more;
            more["node"] = json!(n);
            ("grade.set", params(of, "clips", more))
        };
        let (method, p) = match act {
            NodeAct::Add(_) | NodeAct::Delete | NodeAct::Label | NodeAct::DeleteShared(_) => return,
            NodeAct::Share => ("grade.share", params(of, "clip", json!({ "node": n }))),
            NodeAct::Unshare => ("grade.unshare", params(of, "clip", json!({ "node": n }))),
            NodeAct::AddShared(s) => {
                let more = json!({ "node": n, "shared": s });
                ("grade.shared.add", params(of, "clip", more))
            }
            NodeAct::Reset => {
                let more = json!({ "node": n, "at": self.snap.timeline.position });
                ("grade.clear", params(of, "clips", more))
            }
            NodeAct::RemoveEffect => (
                "grade.effect.remove",
                params(of, "clip", json!({ "node": n })),
            ),
            NodeAct::Toggle => set(json!({ "on": !d.on })),
            NodeAct::Lock => set(json!({ "locked": !d.locked })),
            NodeAct::AddMatte(_) => return,
            NodeAct::SelectMatte(_) => set(json!({ "matte": matte })),
            NodeAct::Lum => match d.tool.matte() {
                Some(m) => set(json!({ "lum": !m.lum })),
                None => return,
            },
            NodeAct::Morph(to) => set(json!({ "mixer": to })),
            NodeAct::Mode(mode) => set(json!({ "mode": mode })),
            NodeAct::AddInput => {
                let more = json!({ "node": n });
                ("grade.connect", params(of, "clip", more))
            }
            NodeAct::RemoveInput => {
                let more = json!({ "node": n });
                ("grade.input.remove", params(of, "clip", more))
            }
            NodeAct::Extract => {
                let more = json!({ "node": n, "extract": true });
                ("grade.remove", params(of, "clip", more))
            }
        };
        self.color.graded = None;
        self.send(method, p);
    }

    pub(super) fn grade_field_act(&mut self, of: &GradeOf, g: &Grade, act: FieldAct) {
        let (method, more) = match act {
            FieldAct::Zoom(zoom) => {
                self.send("gui.node_view", json!({ "zoom": zoom }));
                return;
            }
            FieldAct::Wide => {
                let wide = !self.color.grade_wide;
                self.send("gui.node_view", json!({ "wide": wide }));
                return;
            }
            FieldAct::Cleanup => {
                let area = self.color.grade_view.area();
                ("grade.cleanup", json!({ "area": area }))
            }
            FieldAct::AlphaAdd => ("grade.alpha.add", json!({})),
            FieldAct::AlphaRemove => ("grade.alpha.remove", json!({})),
            FieldAct::Corrector | FieldAct::KeyMixer | FieldAct::Splitter | FieldAct::Combiner => {
                let at = self.color.grade_spot.unwrap_or_default();
                let add = match act {
                    FieldAct::KeyMixer => GradeAdd::KeyMixer,
                    FieldAct::Splitter => GradeAdd::Splitter,
                    FieldAct::Combiner => GradeAdd::Combiner,
                    _ => GradeAdd::Corrector,
                };
                if matches!(add, GradeAdd::Corrector | GradeAdd::KeyMixer) {
                    self.select_added(g, add, None);
                }
                ("grade.add", json!({ "add": add, "place": at }))
            }
            FieldAct::KeepNodes => {
                let at = self.snap.timeline.position;
                ("grade.clear", json!({ "keep_nodes": true, "at": at }))
            }
            FieldAct::ResetAll => {
                self.color.pick_grade(vec![1], false);
                ("grade.clear", json!({}))
            }
            FieldAct::ResetLayers => {
                let GradeOf::Clip(id, _) = of else {
                    return;
                };
                self.color.pick_grade(vec![1], false);
                self.color.graded = None;
                let params = json!({ "clips": id, "all_layers": true });
                self.send("grade.clear", params);
                return;
            }
        };
        let field = match method {
            "grade.add" | "grade.cleanup" | "grade.alpha.add" | "grade.alpha.remove" => "clip",
            _ => "clips",
        };
        self.color.graded = None;
        self.send(method, params(of, field, more));
    }

    pub(crate) fn grade_nodes_panel(&mut self, sheet_id: &SheetId, ui: &mut Ui) {
        let Some((of, _, stored)) = self.grade_shown(sheet_id) else {
            node_editor::empty(
                ui,
                match self.shown_level(sheet_id) {
                    GradeLevel::Timeline => "No Timeline",
                    _ => "No Clip at the Playhead",
                },
            );
            return;
        };
        self.settle_grade(sheet_id, &of, &stored);
        let switching = self.snap.switching_clips;
        let mut switch_to = None;
        let listed = self.color.grade_list;
        let mut list_to = None;
        let mut thumbnails = self.snap.show_thumbnails;
        let mut held = self.snap.disable_thumbnail_refresh;
        let mut color_to = None;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button(icon::LIST_BULLETS, |ui| {
                    for (list, name) in [(false, "Graph View"), (true, "List View")] {
                        if ui.radio(list == listed, name).clicked() {
                            list_to = Some(list);
                            ui.close();
                        }
                    }
                });
                ui.menu_button(icon::DOTS_THREE, |ui| {
                    ui.menu_button("Switching Clips Selects", |ui| {
                        for (value, name) in SWITCHING {
                            if ui.radio(value == switching, name).clicked() {
                                switch_to = Some(value);
                                ui.close();
                            }
                        }
                    });
                    if ui.checkbox(&mut thumbnails, "Show Thumbnails").clicked() {
                        color_to = Some(json!({ "show_thumbnails": thumbnails }));
                        ui.close();
                    }
                    let hold =
                        egui::Checkbox::new(&mut held, "Disable Thumbnail Refresh During Playback");
                    if ui.add_enabled(thumbnails, hold).clicked() {
                        color_to = Some(json!({ "disable_thumbnail_refresh": held }));
                        ui.close();
                    }
                });
            });
        });
        if let Some(value) = switch_to {
            let more = json!({ "color": { "switching_clips": value } });
            self.send("preferences.set", more);
        }
        if let Some(color) = color_to {
            self.send("preferences.set", json!({ "color": color }));
        }
        if self.snap.show_thumbnails {
            let zoom = match listed {
                true => 1.0,
                false => self.color.grade_view.zoom().max(1.0),
            };
            let pixels = SHOT_HEIGHT * zoom * ui.ctx().pixels_per_point();
            let playing = self.snap.timeline.playing;
            let target_of = match of.clip() {
                Some(id) => ShotsOf::Clip(id),
                None => ShotsOf::Timeline,
            };
            let height = (pixels.ceil() as u32).next_multiple_of(SHOT_STEP);
            let keep = self
                .color
                .shots_want
                .as_ref()
                .filter(|w| w.of == target_of)
                .map_or(height, |w| w.height.max(height));
            self.color.shots_want = Some(ShotsWanted {
                of: target_of,
                height: keep,
                refresh: !(self.snap.disable_thumbnail_refresh && playing),
            });
        }
        if let Some(list) = list_to {
            self.send("gui.node_view", json!({ "list": list }));
        }
        let salt = egui::IdSalt::new(("grade-node", &of));
        let selected: Vec<Port> = (self.color.picked_grade().iter())
            .map(|n| Port::Node(*n))
            .collect();
        let current = self.color.grade_nodes.last().map(|n| Port::Node(*n));
        let graph = Graph {
            salt,
            tiles: tiles(
                &stored,
                (self.snap.show_thumbnails)
                    .then(|| (&self.color.node_shots, self.shot_place(sheet_id, &of))),
            ),
            wires: wires(&stored),
            selected: &selected,
            current: current.as_ref(),
            active: CURRENT,
            viewers: [None, None],
        };
        let mut node_act: Option<(NodeAct, u32)> = None;
        let mut field_act: Option<FieldAct> = None;
        let shared_nodes = self.project_shared();
        let group = matches!(of, GradeOf::Group(..));
        let mattes = match &of {
            GradeOf::Clip(id, _) => {
                (self.project()).and_then(|p| grade_mattes::choices(p, sheet_id, *id))
            }
            _ => None,
        };
        let menu = |ui: &mut Ui, p: &Port| {
            let Port::Node(n) = *p else {
                return;
            };
            let Some(d) = stored.node(n) else {
                return;
            };
            let mut act = None;
            let shared = shared_nodes.as_ref().map(|p| p.shared_nodes.as_slice());
            let how = (&*self.snap.bindings, mattes.as_ref());
            node_menu(ui, (d, shared, group), how, &mut act);
            if let Some(a) = act {
                node_act = Some((a, n));
            }
        };
        let room = ui.available_rect_before_wrap();
        let clip = matches!(of, GradeOf::Clip(..));
        let alpha = clip.then_some(stored.alpha.is_some());
        let done = match listed {
            true => node_editor::list(ui, &mut self.color.grade_view, &graph, menu),
            false => node_editor::show(ui, &mut self.color.grade_view, &graph, menu, |ui| {
                field_menu(ui, &mut field_act, (clip, alpha))
            }),
        };
        if let Some(to) = layer_dots(ui, room, &self.grade_choice(sheet_id)) {
            self.switch_grade(to);
        }
        if let Some((inside, off)) = done.band {
            let inside: Vec<u32> = (inside.into_iter())
                .filter_map(|p| match p {
                    Port::Node(n) => Some(n),
                    _ => None,
                })
                .collect();
            let current = self.color.grade_nodes.last().copied();
            let mut picked = self.color.picked_grade().to_vec();
            match off {
                true => picked.retain(|n| !inside.contains(n) || Some(*n) == current),
                false => picked = inside,
            }
            self.send_grade_pick(picked, current);
        }
        if let Some(at) = done.spot {
            self.color.grade_spot = Some(at);
        }
        let mut commands = done
            .link
            .map(|l| grade_links(&stored, &of, &l))
            .unwrap_or_default();
        if let Some((to, slot)) = done.unlink {
            commands.extend(connect(&of, (to, Some(slot)), None));
        }
        self.send_all(commands, "Link Nodes");
        let moves = (done.moved.into_iter())
            .filter_map(|(p, to)| match p {
                Port::Node(n) => {
                    let more = json!({ "node": n, "place": to });
                    Some(command("grade.set", params(&of, "clips", more)))
                }
                _ => None,
            })
            .collect();
        self.send_all(moves, "Move Nodes");
        if let Some(d) = done.dropped {
            self.grade_dropped(sheet_id, &of, d);
        }
        if let Some(drop) = done.still_drop {
            let target = drop
                .target
                .and_then(|(to, slot)| to_number(to).map(|n| (n, slot)));
            self.append_still_at(sheet_id, &drop.still, target, drop.compound);
        }
        if let Some(Port::Node(n)) = done.pointed {
            self.color.pick_grade(vec![n], false);
        }
        if let Some(Port::Node(n)) = done.switched {
            node_act = Some((NodeAct::Toggle, n));
        }
        if let Some(Port::Node(n)) = done.locked {
            node_act = Some((NodeAct::Lock, n));
        }
        if let Some((Port::Node(n), label)) = done.named {
            let more = json!({ "node": n, "label": label });
            self.send("grade.set", params(&of, "clips", more));
        }
        if let Some(act) = node_act {
            self.grade_node_act(&of, &stored, act);
        }
        if let Some(act) = field_act {
            self.grade_field_act(&of, &stored, act);
        }
        let mut current = self.color.grade_nodes.last().copied();
        let mut picked = self.color.picked_grade().to_vec();
        match done.picked {
            Some((Port::Node(n), Pick::Active)) => {
                picked.push(n);
                if leads(&stored, n) {
                    current = Some(n);
                }
            }
            Some((Port::Node(n), Pick::Toggle)) if Some(n) == current && picked.contains(&n) => {
                return;
            }
            Some((Port::Node(n), Pick::Toggle)) if picked.contains(&n) => {
                picked.retain(|k| *k != n);
            }
            Some((Port::Node(n), Pick::Toggle)) => picked.push(n),
            Some((Port::Node(n), Pick::Only)) => {
                picked = vec![n];
                if leads(&stored, n) {
                    current = Some(n);
                }
            }
            None if done.clicked && done.unlink.is_none() => picked = current.into_iter().collect(),
            _ => return,
        }
        self.send_grade_pick(picked, current);
    }

    pub(super) fn send_grade_pick(&mut self, picked: Vec<u32>, current: Option<u32>) {
        let (nodes, loose) = grade_pick(picked, current);
        let page = &self.color;
        if nodes == page.grade_nodes && loose == page.grade_loose {
            return;
        }
        let p = match nodes.split_last() {
            Some((c, held)) if loose => json!({ "nodes": held, "current": c }),
            _ => json!({ "nodes": nodes }),
        };
        self.send("gui.grade_nodes", p);
    }
}

impl crate::color::effects_page::EffectsPage {
    pub(crate) fn current_grade_node(&self, g: &Grade) -> Option<u32> {
        let n = *self.grade_nodes.last()?;
        g.node(n).map(|_| n)
    }
}
