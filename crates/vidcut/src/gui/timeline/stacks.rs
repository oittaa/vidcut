use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui::{self, Align, Align2, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};
use serde_json::json;
use vidcut_core::lru::Lru;
use vidcut_core::model::{Project, TabStack, Track};
use vidcut_core::ops::tabs;
use vidcut_core::request::Page;

use super::geometry::{Heights, Rows, Scale};
use super::paint::{self, Assets};
use super::{HEADER, LEAST_ROW, LOWER_ROWS, LOWER_RULER};
use crate::gui::theme;
use crate::gui::workspace::Workspace;

const SHADOWS_KEPT: usize = tabs::STACKS_MOST;
const TAB_BAR: f32 = 24.0;
const TAB_NAME: f32 = 140.0;

#[derive(Debug, Default)]
pub struct StackView {
    shadows: Lru<String, (Arc<Project>, Arc<Project>), SHADOWS_KEPT>,
    renaming: Option<(String, String, bool)>,
    picking: Option<(usize, usize)>,
    moving: Option<(usize, usize)>,
}

struct Bar<'a> {
    stack: usize,
    tabs: &'a TabStack,
    selected: bool,
    count: usize,
}

fn name(p: &Project, id: Option<&str>) -> String {
    id.and_then(|id| p.find_timeline(id))
        .map_or_else(|| "Select Timeline".to_string(), |t| t.name.clone())
}

impl Workspace {
    pub(crate) fn tabs_on(&self) -> bool {
        self.timeline.options.stacked
    }

    pub(crate) fn stacked(&self) -> bool {
        self.tabs_on() && self.effects_page.page == Page::Edit
    }

    pub(super) fn timeline_stacks(&mut self, ui: &mut egui::Ui, p: Arc<Project>) {
        let stacks = tabs::stacks(&p);
        if stacks.is_empty() {
            self.timeline_tracks(ui, p);
            return;
        }
        let selected = tabs::selected(&p);
        let full = ui.available_rect_before_wrap();
        let each = (full.height() / stacks.len() as f32).floor();
        for (k, s) in stacks.iter().enumerate() {
            let top = full.top() + each * k as f32;
            let rect = Rect::from_min_size(pos2(full.left(), top), vec2(full.width(), each));
            let bar = Rect::from_min_size(rect.min, vec2(rect.width(), TAB_BAR));
            let body = Rect::from_min_max(pos2(rect.left(), bar.bottom() + 1.0), rect.max);
            let b = Bar {
                stack: k,
                tabs: s,
                selected: selected == Some(k),
                count: stacks.len(),
            };
            self.tab_bar(ui, bar, &b, &p);
            let shown = s.shown.and_then(|i| s.tabs[i].as_deref());
            match b.selected {
                true => {
                    let mut child =
                        ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(("stack", k)));
                    self.timeline_tracks(&mut child, p.clone());
                }
                false => self.still_stack(ui, body, k, shown, &p),
            }
        }
        ui.allocate_rect(full, Sense::hover());
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui, bar: Rect, b: &Bar, p: &Project) {
        let c = theme::colors();
        ui.painter().rect_filled(bar, 0.0, c.panel_dark);
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar.shrink2(vec2(4.0, 2.0)))
                .id_salt(("tabs", b.stack))
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        let mut rects = Vec::with_capacity(b.tabs.tabs.len());
        for (i, tab) in b.tabs.tabs.iter().enumerate() {
            rects.push(self.tab(&mut row, b, i, tab.as_deref(), p));
        }
        let add = row.add(egui::Button::new(egui_phosphor::regular::PLUS).frame(false));
        if add.on_hover_text("Add Tab").clicked() {
            self.send("timeline.tab_add", json!({ "stack": b.stack }));
            self.timeline.stacks.picking = Some((b.stack, b.tabs.tabs.len()));
        }
        row.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if b.count > 1 {
                let close = ui.add(egui::Button::new(egui_phosphor::regular::MINUS).frame(false));
                if close.on_hover_text("Close Timeline").clicked() {
                    self.send("timeline.stack_close", json!({ "stack": b.stack }));
                }
            }
            let room = b.count < tabs::STACKS_MOST;
            let more = egui::Button::new(egui_phosphor::regular::ROWS_PLUS_BOTTOM).frame(false);
            if ui
                .add_enabled(room, more)
                .on_hover_text("Add Timeline")
                .clicked()
            {
                self.send("timeline.stack_add", json!({}));
                self.timeline.stacks.picking = Some((b.count, 0));
            }
        });
        self.tab_moved(ui, b, &rects);
    }

    fn tab(&mut self, ui: &mut egui::Ui, b: &Bar, i: usize, id: Option<&str>, p: &Project) -> Rect {
        let c = theme::colors();
        let shown = b.tabs.shown == Some(i);
        let fill = match shown {
            true => c.panel,
            false => c.panel_dark,
        };
        let frame = egui::Frame::new()
            .fill(fill)
            .corner_radius(3.0)
            .inner_margin(egui::Margin::symmetric(6, 1));
        let inner = frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                let typing = (self.timeline.stacks.renaming.as_mut())
                    .filter(|(t, _, _)| Some(t.as_str()) == id);
                let label = match typing {
                    Some((t, text, focused)) => {
                        let field =
                            ui.add(egui::TextEdit::singleline(text).desired_width(TAB_NAME));
                        if !*focused {
                            field.request_focus();
                            *focused = true;
                        }
                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        if enter && !text.trim().is_empty() {
                            let params = json!({ "timeline": t, "name": text.trim() });
                            self.send("timeline.rename", params);
                        }
                        if enter || escape || field.lost_focus() {
                            self.timeline.stacks.renaming = None;
                        }
                        field
                    }
                    None => {
                        let color = match shown && b.selected {
                            true => c.text,
                            false => c.text_dim,
                        };
                        let text = RichText::new(name(p, id)).color(color);
                        let label = egui::Label::new(text)
                            .truncate()
                            .sense(Sense::click_and_drag());
                        ui.add_sized(vec2(TAB_NAME, ui.available_height()), label)
                    }
                };
                self.tab_list(ui, b, i, id, p);
                let close =
                    egui::Button::new(RichText::new(egui_phosphor::regular::X).color(c.text_dim))
                        .frame(false)
                        .small();
                let close = ui.add(close).on_hover_text("Close Timeline");
                (label, close.clicked())
            })
            .inner
        });
        let (label, closed) = inner.inner;
        let rect = inner.response.rect;
        if shown && b.selected {
            let line = [rect.left_bottom(), rect.right_bottom()];
            ui.painter().line_segment(line, Stroke::new(2.0, c.accent));
        }
        let at = json!({ "stack": b.stack, "tab": i });
        if closed || label.middle_clicked() {
            self.send("timeline.tab_close", at.clone());
        }
        if label.clicked()
            && !(shown && b.selected)
            && let Some(id) = id
        {
            self.send("timeline.open", json!({ "timeline": id }));
        }
        if label.drag_started() {
            self.timeline.stacks.moving = Some((b.stack, i));
        }
        label.context_menu(|ui| self.tab_menu(ui, b, i, id, p));
        rect
    }

    fn tab_list(&mut self, ui: &mut egui::Ui, b: &Bar, i: usize, id: Option<&str>, p: &Project) {
        let caret = egui::Button::new(egui_phosphor::regular::CARET_DOWN)
            .frame(false)
            .small();
        let r = ui.add(caret).on_hover_text("Timelines");
        if self.timeline.stacks.picking == Some((b.stack, i)) {
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r));
            self.timeline.stacks.picking = None;
        }
        let elsewhere: HashSet<&str> = (p.stacks.iter().enumerate())
            .flat_map(|(k, s)| {
                (s.tabs.iter().enumerate())
                    .filter(move |&(t, _)| (k, t) != (b.stack, i))
                    .filter_map(|(_, t)| t.as_deref())
            })
            .collect();
        let mut all: Vec<(&str, &str)> = (p.timelines.iter())
            .map(|t| (t.id.as_str(), t.name.as_str()))
            .collect();
        all.sort_by_key(|&(_, n)| n.to_lowercase());
        egui::Popup::menu(&r).show(|ui| {
            for (t, n) in all {
                let free = !elsewhere.contains(t);
                let item = egui::Button::selectable(Some(t) == id, n);
                if ui.add_enabled(free, item).clicked() {
                    let params = json!({ "stack": b.stack, "tab": i, "timeline": t });
                    self.send("timeline.tab_set", params);
                    ui.close();
                }
            }
        });
    }

    fn tab_menu(&mut self, ui: &mut egui::Ui, b: &Bar, i: usize, id: Option<&str>, p: &Project) {
        let at = json!({ "stack": b.stack, "tab": i });
        if ui.button("Close Timeline").clicked() {
            self.send("timeline.tab_close", at.clone());
            ui.close();
        }
        let others = ui.add_enabled(id.is_some(), egui::Button::new("Close All Other Timelines"));
        if others.clicked() {
            self.send(
                "timeline.tab_close",
                json!({ "stack": b.stack, "tab": i, "others": true }),
            );
            ui.close();
        }
        let Some(id) = id else { return };
        ui.separator();
        if ui.button("Rename Timeline").clicked() {
            self.timeline.stacks.renaming = Some((id.to_string(), name(p, Some(id)), false));
            ui.close();
        }
        if ui.button("Find Timeline in Media Pool").clicked() {
            self.find_timeline(p, id);
            ui.close();
        }
        if ui.button("Duplicate Timeline").clicked() {
            self.send("timeline.duplicate", json!({ "timeline": id, "tab": true }));
            ui.close();
        }
    }

    fn tab_moved(&mut self, ui: &egui::Ui, b: &Bar, rects: &[Rect]) {
        let Some((stack, from)) = self.timeline.stacks.moving else {
            return;
        };
        if stack != b.stack || !ui.input(|i| i.pointer.any_released()) {
            return;
        }
        self.timeline.stacks.moving = None;
        let Some(x) = ui.input(|i| i.pointer.interact_pos()).map(|p| p.x) else {
            return;
        };
        let to = rects.iter().filter(|r| r.center().x < x).count();
        let to = match to > from {
            true => to - 1,
            false => to,
        };
        if to != from {
            let params = json!({ "stack": stack, "tab": from, "to": to });
            self.send("timeline.tab_move", params);
        }
    }

    fn shadow(&mut self, p: &Arc<Project>, id: &str) -> Option<Arc<Project>> {
        if let Some((from, q)) = self.timeline.stacks.shadows.get(id)
            && Arc::ptr_eq(from, p)
        {
            return Some(q.clone());
        }
        let mut q = (**p).clone();
        vidcut_core::ops::compound::close_all(&mut q).ok()?;
        q.open_timeline(id).ok()?;
        let q = Arc::new(q);
        let kept = (p.clone(), q.clone());
        self.timeline.stacks.shadows.insert(id.to_string(), kept);
        Some(q)
    }

    fn still_stack(
        &mut self,
        ui: &mut egui::Ui,
        body: Rect,
        k: usize,
        id: Option<&str>,
        p: &Arc<Project>,
    ) {
        let c = theme::colors();
        let painter = ui.painter_at(body);
        painter.rect_filled(body, 0.0, c.panel_dark);
        let Some(id) = id else {
            let font = FontId::proportional(13.0);
            painter.text(
                body.center(),
                Align2::CENTER_CENTER,
                "Select Timeline",
                font,
                c.text_dim,
            );
            return;
        };
        let Some(q) = self.shadow(p, id) else {
            return;
        };
        let ruler = Rect::from_min_size(
            pos2(body.left() + HEADER, body.top()),
            vec2(body.width() - HEADER, LOWER_RULER),
        );
        let area = Rect::from_min_max(pos2(body.left() + HEADER, ruler.bottom() + 2.0), body.max);
        let scale = match &self.timeline.layout {
            Some(l) => l.lower_scale,
            None => Scale::fit(ruler.left(), ruler.width(), q.end().max(1)),
        };
        let height = |_: &Track| LOWER_ROWS[2];
        let heights = Heights {
            of: &height,
            subtitle: None,
            fit: false,
        };
        let rows = Rows::layout(&q, area, heights, LEAST_ROW, 0.0, None, 0.0, false);
        let pool = q.pool();
        let snap = self.snap.clone();
        let none = HashMap::new();
        let titles = HashMap::new();
        let assets = Assets {
            waveforms: &snap.waveforms,
            tiles: None,
            missing: &snap.missing,
            transcribed: &snap.transcribed,
            pool: &pool,
            titles: &titles,
            keys: &[],
            audio_trim: &[],
            sync: &none,
            pointer: None,
            fading: None,
        };
        let look = self.look();
        paint::ruler(&painter, ruler, &scale, &q, None, None, false);
        let tracks = painter.with_clip_rect(
            area.union(Rect::from_min_max(pos2(body.left(), area.top()), area.max)),
        );
        for row in &rows.rows {
            let Some(t) = q.track(&row.track) else {
                continue;
            };
            paint::track(
                &tracks,
                &row.rect,
                &scale,
                &q,
                t,
                &HashSet::new(),
                &assets,
                look,
                &[],
                &rows.bands,
            );
            let at = pos2(body.left() + 8.0, row.rect.rect.center().y);
            tracks.text(
                at,
                Align2::LEFT_CENTER,
                &t.id,
                FontId::proportional(12.0),
                c.text_dim,
            );
        }
        let hit = ui.interact(body, ui.scope_id().with(("still-stack", k)), Sense::click());
        if hit.clicked() {
            self.send("timeline.open", json!({ "timeline": id }));
        }
    }

    fn find_timeline(&mut self, p: &Project, id: &str) {
        let Some(t) = p.find_timeline(id) else {
            return;
        };
        self.send("pool.set", json!({ "bin": t.bin }));
        self.timelines_found(id);
    }
}
