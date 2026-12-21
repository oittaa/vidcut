use crate::bridge;
use crate::bridge::Screens;
use crate::frame::window::Separate;
use crate::frame::workspace::Workspace;
use eframe::egui::{self, ViewportId};
use vidcut_commands::{Page, Request, WindowCommand};
use vidcut_project::model::SheetId;

use crate::pages::screens::*;

pub(crate) const SECOND: Separate = Separate {
    title: SECOND_TITLE,
    file: "window-second-screen.json",
    size: [1280.0, 720.0],
};

impl Workspace {
    pub(crate) fn set_screens(&mut self, s: Screens, ctx: &egui::Context) -> Result<(), String> {
        if self.desk.page != Page::Edit {
            return Err("Dual Screen and Full Screen Timeline are on the Edit page".into());
        }
        let page = *self.pages.edit();
        let dual = s.dual.unwrap_or(page.dual);
        let timeline = s.timeline.unwrap_or(page.full_timeline);
        if timeline && !dual {
            return Err("Full Screen Timeline needs Dual Screen".into());
        }
        if timeline && s.display.is_some() {
            return Err("Primary Display is off while Full Screen Timeline is on".into());
        }
        let to = match &s.display {
            Some(name) => Some(self.find_display(name)?),
            None => None,
        };
        let windows = page.dual && dual && !split(ctx);
        self.pages.edit_mut().dual = dual;
        self.pages.edit_mut().full_timeline = timeline;
        let Some(to) = to else {
            return Ok(());
        };
        let on = |id| window_rect(ctx, id).is_some_and(|r| to.rect.contains(r.center()));
        if windows && on(second_id()) {
            swap_windows(ctx);
        } else if !on(ViewportId::ROOT) {
            move_window(ctx, ViewportId::ROOT, &to);
        }
        self.pages.set_primary_display(Some(to.name));
        Ok(())
    }

    fn find_display(&self, name: &str) -> Result<Display, String> {
        let all = displays();
        let names: Vec<String> = all.iter().map(|d| format!("{:?}", d.name)).collect();
        match all.into_iter().find(|d| d.name == name) {
            Some(d) => Ok(d),
            None if names.is_empty() => Err("This system lists no displays".into()),
            None => Err(format!(
                "There is no display {name:?}. The displays are {}",
                names.join(", ")
            )),
        }
    }

    pub(crate) fn workspace_menu(&mut self, ui: &mut egui::Ui) {
        let edit = self.desk.page == Page::Edit;
        let page = *self.pages.edit();
        let mut single = !page.source;
        let item = egui::Checkbox::new(&mut single, "Single Viewer Mode");
        if ui.add_enabled(edit, item).clicked() {
            self.pages.edit_mut().source = !single;
            ui.close();
        }
        ui.add_enabled_ui(edit, |ui| {
            ui.menu_button("Dual Screen", |ui| {
                let choices = [
                    ("On", page.dual, !page.full_timeline, Some(!page.dual), None),
                    (
                        "Full Screen Timeline",
                        page.full_timeline,
                        page.dual,
                        None,
                        Some(!page.full_timeline),
                    ),
                ];
                for (label, mut on, enabled, dual, timeline) in choices {
                    let item = egui::Checkbox::new(&mut on, label);
                    if ui.add_enabled(enabled, item).clicked() {
                        let s = Screens {
                            dual,
                            timeline,
                            display: None,
                        };
                        let ctx = ui.ctx().clone();
                        if let Err(e) = self.set_screens(s, &ctx) {
                            self.desk.flash = Some((e, std::time::Instant::now()));
                        }
                        ui.close();
                    }
                }
            });
            ui.add_enabled_ui(!page.full_timeline, |ui| self.display_menu(ui));
        });
        ui.separator();
        let mut locked = self.pages.locked();
        if ui.checkbox(&mut locked, "Lock Layout").changed() {
            self.send_request(Request::Window(WindowCommand::GuiLayoutLock {
                locked: Some(locked),
            }));
            ui.close();
        }
        let menu_id = ui.make_persistent_id("layout-presets-open");
        let was_open = ui.data(|d| d.get_temp::<bool>(menu_id)).unwrap_or(false);
        let r = ui.menu_button("Layout Presets", |ui| {
            if !was_open {
                self.pages.set_saved_layouts(bridge::ask().saved_layouts());
            }
            self.layout_menu_contents(ui);
        });
        ui.data_mut(|d| d.insert_temp(menu_id, r.inner.is_some()));
        if ui.button("Reset Layout").clicked() {
            self.send_request(Request::Window(WindowCommand::GuiLayoutReset {}));
            ui.close();
        }
    }

    fn display_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Primary Display", |ui| {
            let all = displays();
            if all.is_empty() {
                crate::controls::dialog::why(ui, "this system lists no displays");
            }
            for d in all {
                let now = self.pages.primary_display().as_deref() == Some(d.name.as_str());
                if ui.selectable_label(now, &d.name).clicked() {
                    let s = Screens {
                        dual: None,
                        timeline: None,
                        display: Some(d.name),
                    };
                    let ctx = ui.ctx().clone();
                    if let Err(e) = self.set_screens(s, &ctx) {
                        self.desk.flash = Some((e, std::time::Instant::now()));
                    }
                    ui.close();
                }
            }
        });
    }

    pub(crate) fn second_screen(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        screen: Screen,
    ) {
        let owner = self.desk.main_window;
        let mut window = std::mem::take(&mut self.desk.second_window);
        let mut open = true;
        self.desk.second_drawn = true;
        crate::frame::window::separate_window(ctx, &mut window, owner, &SECOND, &mut open, |ui| {
            let idle = self.timeline.drag().is_none();
            let mut hint = None;
            self.edit_screen(sheet_id, ui, screen, &mut hint);
            self.media_drag_overlay(ui.ctx());
            self.take_dropped(ui.ctx());
            if let Some(hint) = hint {
                self.drop_hint(ui.ctx(), hint);
            }
            if let Some(map) = Map::to_root(ui.ctx()) {
                self.hand_to_root(ui.ctx(), map, (idle, screen.has_viewers()));
            }
        });
        self.desk.second_window = window;
        if !open {
            self.pages.edit_mut().dual = false;
            self.pages.edit_mut().full_timeline = false;
        }
    }

    fn hand_to_root(&mut self, ctx: &egui::Context, map: Map, (idle, viewers): (bool, bool)) {
        self.pool.map_bins(|r| map.rect(r));
        if viewers {
            self.viewer.map_areas(|r| map.rect(r));
        }
        if self.timeline.drag().is_none() {
            return;
        }
        if idle {
            self.timeline.move_press(|p| map.pos(p));
        }
        let events: Vec<egui::Event> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::PointerMoved(p) => Some(egui::Event::PointerMoved(map.pos(*p))),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed: false,
                        modifiers,
                    } => Some(egui::Event::PointerButton {
                        pos: map.pos(*pos),
                        button: *button,
                        pressed: false,
                        modifiers: *modifiers,
                    }),
                    _ => None,
                })
                .collect()
        });
        if events.is_empty() {
            return;
        }
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Pointer>(pointer_id())
                .0
                .extend(events);
        });
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}
