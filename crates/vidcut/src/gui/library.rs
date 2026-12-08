use eframe::egui::{self, Rect, RichText, pos2};

use super::edit_page::EditLeft;
use super::workspace::{Workspace, dim};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bin {
    Toolbox,
    VideoTransitions,
    AudioTransitions,
    Titles,
    Generators,
    Effects,
    OpenFx,
    Filters,
    AudioFx,
}

const BINS: [(Bin, &str, bool); 9] = [
    (Bin::Toolbox, "Toolbox", false),
    (Bin::VideoTransitions, "Video Transitions", true),
    (Bin::AudioTransitions, "Audio Transitions", true),
    (Bin::Titles, "Titles", true),
    (Bin::Generators, "Generators", true),
    (Bin::Effects, "Effects", true),
    (Bin::OpenFx, "OpenFX", false),
    (Bin::Filters, "Filters", true),
    (Bin::AudioFx, "Audio FX", false),
];

const BIN_LIST_WIDTH: f32 = 140.0;
const BIN_INDENT: f32 = 14.0;

impl Bin {
    fn parts(self) -> &'static [Bin] {
        match self {
            Bin::Toolbox => &[
                Bin::VideoTransitions,
                Bin::AudioTransitions,
                Bin::Titles,
                Bin::Generators,
                Bin::Effects,
            ],
            Bin::OpenFx | Bin::Filters => &[Bin::Filters],
            Bin::VideoTransitions => &[Bin::VideoTransitions],
            Bin::AudioTransitions => &[Bin::AudioTransitions],
            Bin::Titles => &[Bin::Titles],
            Bin::Generators => &[Bin::Generators],
            Bin::Effects => &[Bin::Effects],
            Bin::AudioFx => &[Bin::AudioFx],
        }
    }
}

pub(super) fn cards_area(ui: &mut egui::Ui, flat: bool, add: impl FnOnce(&mut egui::Ui)) {
    match flat {
        true => add(ui),
        false => {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, add);
        }
    }
}

impl Workspace {
    pub(super) fn library_titles_shown(&self) -> bool {
        let e = &self.edit_page;
        self.effects_page.page == vidcut_core::request::Page::Edit
            && e.visible(EditLeft::Effects)
            && e.bin.parts().contains(&Bin::Titles)
    }

    pub(super) fn library_panel(&mut self, ui: &mut egui::Ui) {
        self.pool_focus = false;
        if self.project_shared().is_none() {
            ui.label(dim("Open a project to add effects"));
            return;
        }
        ui.horizontal(|ui| {
            ui.toggle_value(&mut self.edit_page.bins, "Bins");
            ui.label(RichText::new("Effects Library").strong());
        });
        ui.separator();
        let area = ui.available_rect_before_wrap();
        let split = match self.edit_page.bins {
            true => (area.left() + BIN_LIST_WIDTH).min(area.right()),
            false => area.left(),
        };
        if self.edit_page.bins {
            let list = Rect::from_min_max(area.min, pos2(split, area.bottom()));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list).id_salt("bins"));
            self.bin_list(&mut child);
        }
        let rest = Rect::from_min_max(pos2(split + 6.0, area.top()), area.max);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rest).id_salt("bin"));
        self.bin_cards(&mut child);
        ui.allocate_rect(area, egui::Sense::hover());
    }

    fn bin_list(&mut self, ui: &mut egui::Ui) {
        for (bin, label, child) in BINS {
            ui.horizontal(|ui| {
                if child {
                    ui.add_space(BIN_INDENT);
                }
                if ui
                    .selectable_label(self.edit_page.bin == bin, label)
                    .clicked()
                {
                    self.edit_page.bin = bin;
                }
            });
        }
    }

    fn bin_cards(&mut self, ui: &mut egui::Ui) {
        let parts = self.edit_page.bin.parts();
        if let [one] = parts {
            self.bin_part(ui, *one, false);
            return;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for part in parts {
                    self.bin_part(ui, *part, true);
                    ui.add_space(10.0);
                }
            });
    }

    fn bin_part(&mut self, ui: &mut egui::Ui, part: Bin, flat: bool) {
        match part {
            Bin::VideoTransitions => {
                if flat {
                    ui.label(RichText::new("Video Transitions").strong());
                }
                self.transitions_cards(ui, flat);
            }
            Bin::AudioTransitions => {
                if flat {
                    ui.label(RichText::new("Audio Transitions").strong());
                }
                self.audio_transitions_cards(ui, flat);
            }
            Bin::Titles => self.titles_cards(ui, flat),
            Bin::Generators => self.generators_cards(ui, flat),
            Bin::Effects => self.effect_cards(ui, flat, (true, false)),
            Bin::Filters => self.effect_cards(ui, flat, (false, true)),
            Bin::AudioFx => self.audio_plugin_cards(ui, flat),
            Bin::Toolbox | Bin::OpenFx => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use vidcut_core::request::GuiPanel;

    use super::Bin;
    use crate::gui::edit_page::EditPage;

    #[test]
    fn audio_transitions_panel_opens_its_bin_inside_toolbox() {
        assert!(Bin::Toolbox.parts().contains(&Bin::AudioTransitions));
        let mut page = EditPage::default();
        assert!(page.show(GuiPanel::AudioTransitions));
        assert_eq!(page.bin, Bin::AudioTransitions);
        assert_eq!(page.open(GuiPanel::AudioTransitions), Some(true));
        assert_eq!(page.open(GuiPanel::Transitions), Some(false));
    }
}
