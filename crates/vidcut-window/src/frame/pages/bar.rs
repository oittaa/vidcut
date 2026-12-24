use crate::bridge;
use crate::controls::row::Row;
use crate::controls::theme::{self, Deco};
use crate::frame::workspace::Workspace;
use crate::pages::edit_page::EditLeft;
use eframe::egui::{self, RichText};
use vidcut_commands::{
    GuiPanel, GuiShow, Page, Request, ViewerFrame, ViewerFrameKey, WindowCommand,
    viewer_frame_after,
};

use crate::pages::bar::*;

impl Workspace {
    pub(crate) fn bar_buttons(&mut self, ui: &mut egui::Ui) {
        self.watch_jobs(ui.input(|i| i.time));
        let left: Vec<Item> = LEFT.into_iter().filter(|&i| self.bar_has(i)).collect();
        let right: Vec<Item> = RIGHT.into_iter().filter(|&i| self.bar_has(i)).collect();
        let row = Row {
            left: &left,
            fill: None,
            right: &right,
            leaving: &LEAVING,
            group: |i| u8::from(RIGHT.contains(&i)),
        };
        self.fit_row(ui, row, Self::bar_item);
    }

    pub(crate) fn second_bar(&mut self, ui: &mut egui::Ui, viewers: bool) {
        let items = if viewers { SECOND_VIEWERS } else { SECOND };
        let (left, right) = items.split_at(4);
        let row = Row {
            left,
            fill: None,
            right,
            leaving: &LEAVING,
            group: |i| u8::from(i == Item::Library),
        };
        egui::Panel::top("second-bar")
            .frame(theme::bar())
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Bar, |ui| {
                    ui.horizontal(|ui| self.fit_row(ui, row, Self::bar_item))
                })
            });
    }

    fn bar_has(&self, item: Item) -> bool {
        if self.desk.page == Page::Edit && self.pages.edit().dual && SECOND.contains(&item) {
            return false;
        }
        match item {
            Item::NoPreview => self.snap.preview_error.is_some(),
            Item::Jobs | Item::Help | Item::Palette | Item::Layout | Item::LayoutLock => true,
            Item::Media | Item::Inspector => {
                self.project().is_some() && matches!(self.desk.page, Page::Audio | Page::Edit)
            }
            Item::Meters | Item::Loudness => {
                self.project().is_some() && self.desk.page == Page::Audio
            }
            Item::Library | Item::Index | Item::Keyframes => {
                self.project().is_some() && self.desk.page == Page::Edit
            }
            _ => self.project().is_some(),
        }
    }

    fn bar_item(&mut self, ui: &mut egui::Ui, item: Item) -> egui::Response {
        match item {
            Item::QuickExport => {
                let r = ui.button("Quick Export");
                if r.clicked() {
                    self.open_quick_export(ui.ctx());
                }
                r
            }
            Item::NoPreview => ui.label(RichText::new("no preview").color(theme::colors().error)),
            Item::Jobs => self.jobs_button(ui),
            Item::Transcription => self.text.transcription_button(ui),
            Item::Media if self.desk.page == Page::Edit => {
                self.pages.left_button(ui, EditLeft::Media, "Media")
            }
            Item::Library => self.pages.left_button(ui, EditLeft::Effects, "Effects"),
            Item::Index => self.pages.left_button(ui, EditLeft::Index, "Index"),
            Item::Media => ui.toggle_value(&mut self.pages.audio_mut().media, "Media"),
            Item::Keyframes => {
                let page = self.pages.edit_mut();
                let r = ui.toggle_value(&mut page.keyframes, "Keyframes");
                if !page.keyframes {
                    page.key_window = false;
                }
                r
            }
            Item::Mixer if self.desk.page == Page::Audio => {
                ui.toggle_value(&mut self.pages.audio_mut().mixer, "Mixer")
            }
            Item::Mixer => ui.toggle_value(self.pages.mixer_mut(), "Mixer"),
            Item::Meters => ui.toggle_value(&mut self.pages.audio_mut().meters, "Meters"),
            Item::Loudness => {
                let on = self.pages.audio().loudness_history;
                let r = ui.selectable_label(on, "Loudness");
                if r.clicked() {
                    let panel = GuiPanel::LoudnessHistory;
                    self.send_request(Request::Window(match on {
                        true => WindowCommand::GuiClose { panel },
                        false => WindowCommand::GuiShow(GuiShow::new(panel)),
                    }));
                }
                r
            }
            Item::Inspector if self.desk.page == Page::Edit => {
                ui.toggle_value(&mut self.pages.edit_mut().inspector, "Inspector")
            }
            Item::Inspector => ui.toggle_value(&mut self.pages.audio_mut().inspector, "Inspector"),
            Item::Help => self.dialogs.help_button(ui),
            Item::Palette => {
                let r = ui
                    .selectable_label(
                        self.pages.palette().open,
                        egui_phosphor::regular::MAGNIFYING_GLASS,
                    )
                    .on_hover_text("Command Palette");
                if r.clicked() {
                    self.send_request(Request::Window(WindowCommand::GuiShow(GuiShow::new(
                        GuiPanel::CommandPalette,
                    ))));
                }
                r
            }
            Item::Layout => {
                let label = self.layout_button_label();
                let r = ui.menu_button(label, |ui| self.layout_menu_contents(ui));
                if r.response.clicked() {
                    self.pages.set_saved_layouts(bridge::ask().saved_layouts());
                }
                r.response
            }
            Item::LayoutLock => {
                let locked = self.pages.locked();
                let icon = if locked {
                    egui_phosphor::regular::LOCK
                } else {
                    egui_phosphor::regular::LOCK_OPEN
                };
                let tip = if locked {
                    "Unlock Layout"
                } else {
                    "Lock Layout"
                };
                let r = ui.selectable_label(locked, icon).on_hover_text(tip);
                if r.clicked() {
                    self.send_request(Request::Window(WindowCommand::GuiLayoutLock {
                        locked: Some(!locked),
                    }));
                }
                r
            }
            Item::FullScreen => {
                let now = self.snap.viewer_frame;
                let r = ui.selectable_label(now == ViewerFrame::FullScreen, "Full Screen");
                if r.clicked() {
                    self.send_frame(viewer_frame_after(now, ViewerFrameKey::FullScreen));
                }
                r
            }
        }
    }
}
