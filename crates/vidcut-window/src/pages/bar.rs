use eframe::egui::{self, RichText};

use vidcut_commands::{
    GuiPanel, GuiShow, Page, Request, ViewerFrame, ViewerFrameKey, WindowCommand,
    viewer_frame_after,
};

use crate::bridge;
use crate::controls::row::Row;
use crate::controls::theme::{self, Deco};
use crate::frame::workspace::Workspace;
use crate::pages::edit_page::EditLeft;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Media,
    Library,
    Index,
    Keyframes,
    QuickExport,
    NoPreview,
    Jobs,
    Transcription,
    Mixer,
    Meters,
    Inspector,
    Help,
    Palette,
    Layout,
    LayoutLock,
    FullScreen,
}

const LEFT: [Item; 5] = [
    Item::Media,
    Item::Library,
    Item::Index,
    Item::Keyframes,
    Item::QuickExport,
];

const RIGHT: [Item; 11] = [
    Item::NoPreview,
    Item::Jobs,
    Item::Transcription,
    Item::Mixer,
    Item::Meters,
    Item::Inspector,
    Item::Palette,
    Item::Help,
    Item::Layout,
    Item::LayoutLock,
    Item::FullScreen,
];

const SECOND: [Item; 5] = [
    Item::Media,
    Item::Keyframes,
    Item::Mixer,
    Item::Index,
    Item::Library,
];

const SECOND_VIEWERS: [Item; 5] = [
    Item::Index,
    Item::Mixer,
    Item::Media,
    Item::Keyframes,
    Item::Library,
];

const LEAVING: [Item; 16] = [
    Item::FullScreen,
    Item::Help,
    Item::Palette,
    Item::Layout,
    Item::LayoutLock,
    Item::Inspector,
    Item::Meters,
    Item::Mixer,
    Item::Keyframes,
    Item::Index,
    Item::Library,
    Item::Media,
    Item::Transcription,
    Item::QuickExport,
    Item::Jobs,
    Item::NoPreview,
];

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
        if self.desk.page == Page::Edit && self.pages.edit.dual && SECOND.contains(&item) {
            return false;
        }
        match item {
            Item::NoPreview => self.snap.preview_error.is_some(),
            Item::Jobs | Item::Help | Item::Palette | Item::Layout | Item::LayoutLock => true,
            Item::Media | Item::Inspector => {
                self.project().is_some() && matches!(self.desk.page, Page::Audio | Page::Edit)
            }
            Item::Meters => self.project().is_some() && self.desk.page == Page::Audio,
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
            Item::Media => ui.toggle_value(&mut self.pages.audio.media, "Media"),
            Item::Keyframes => {
                let page = &mut self.pages.edit;
                let r = ui.toggle_value(&mut page.keyframes, "Keyframes");
                if !page.keyframes {
                    page.key_window = false;
                }
                r
            }
            Item::Mixer if self.desk.page == Page::Audio => {
                ui.toggle_value(&mut self.pages.audio.mixer, "Mixer")
            }
            Item::Mixer => ui.toggle_value(&mut self.pages.mixer, "Mixer"),
            Item::Meters => ui.toggle_value(&mut self.pages.audio.meters, "Meters"),
            Item::Inspector if self.desk.page == Page::Edit => {
                ui.toggle_value(&mut self.pages.edit.inspector, "Inspector")
            }
            Item::Inspector => ui.toggle_value(&mut self.pages.audio.inspector, "Inspector"),
            Item::Help => self.dialogs.help_button(ui),
            Item::Palette => {
                let r = ui
                    .selectable_label(
                        self.pages.palette.open,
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
                    self.pages.saved_layouts = bridge::ask().saved_layouts();
                }
                r.response
            }
            Item::LayoutLock => {
                let locked = self.pages.layout_locked;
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

impl crate::pages::PagesUi {
    fn left_button(&mut self, ui: &mut egui::Ui, left: EditLeft, label: &str) -> egui::Response {
        let r = ui.selectable_label(self.edit.visible(left), label);
        if r.clicked() {
            self.edit.flip(left);
        }
        r
    }
}
