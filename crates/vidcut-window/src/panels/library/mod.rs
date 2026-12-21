pub(crate) mod effect_browser;
mod effects_search;
mod generator_browser;
pub(crate) mod look_tiles;
pub(crate) mod luts;
pub(crate) mod title_browser;
pub(crate) mod transition_browser;

use std::hash::Hash;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, pos2, vec2};
use vidcut_commands::{PictureCommand, Request};
use vidcut_project::model::{
    AudioTransition, EffectType, FadeGain, GeneratorKind, PictureTransition, PluginFormat,
};

use crate::controls::theme;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
use crate::pages::edit_page::EditLeft;

#[derive(Default)]
pub(crate) struct LibraryUi {
    titles: crate::panels::library::title_browser::Browser,
    effects_tab: crate::panels::library::effect_browser::EffectsTab,
    transitions_favorites: bool,
    effects_search: crate::panels::library::effects_search::EffectsSearch,
    luts: crate::panels::library::luts::Luts,
}

pub(super) const ADJUSTMENT_KEY: &str = "adjustment";
pub(super) const AUDIO_NR_KEY: &str = "audio:noise_reduction";
pub(super) const AUDIO_REVERB_KEY: &str = "audio:reverb";

const FAVORITE_GOLD: Color32 = Color32::from_rgb(240, 190, 50);

pub(crate) fn effect_key(kind: EffectType) -> &'static str {
    match kind {
        EffectType::GaussianBlur => "effect:gaussian_blur",
        EffectType::MosaicBlur => "effect:mosaic_blur",
        EffectType::Glow => "effect:glow",
        EffectType::FilmGrain => "effect:film_grain",
        EffectType::Vignette => "effect:vignette",
        EffectType::Sharpen => "effect:sharpen",
        EffectType::ColorSpaceTransform => "effect:color_space_transform",
    }
}

fn generator_key(kind: GeneratorKind) -> &'static str {
    match kind {
        GeneratorKind::SolidColor => "generator:solid_color",
        GeneratorKind::FourColorGradient => "generator:four_color_gradient",
        GeneratorKind::TenStep => "generator:10_step",
        GeneratorKind::HundredMvSteps => "generator:100mv_steps",
        GeneratorKind::GreyScale => "generator:grey_scale",
        GeneratorKind::YcbcrRamp => "generator:ycbcr_ramp",
        GeneratorKind::EbuColorBar => "generator:ebu_color_bar",
        GeneratorKind::SmpteColorBar => "generator:smpte_color_bar",
        GeneratorKind::Bt2111HlgNarrow => "generator:bt2111_hlg_narrow",
        GeneratorKind::Bt2111PqFull => "generator:bt2111_pq_full",
        GeneratorKind::Bt2111PqNarrow => "generator:bt2111_pq_narrow",
        GeneratorKind::Window => "generator:window",
    }
}

fn transition_key(kind: &PictureTransition) -> &'static str {
    match kind {
        PictureTransition::Dissolve => "transition:dissolve",
        PictureTransition::DipToColor { .. } => "transition:dip_to_color",
        PictureTransition::SmoothCut { .. } => "transition:smooth_cut",
        PictureTransition::Wipe { .. } => "transition:wipe",
        PictureTransition::Push { .. } => "transition:push",
        PictureTransition::Slide { .. } => "transition:slide",
    }
}

fn audio_transition_key(kind: AudioTransition) -> &'static str {
    match kind.curve() {
        FadeGain::Plus3Db => "audio_transition:cross_fade_plus_3db",
        FadeGain::Minus3Db => "audio_transition:cross_fade_minus_3db",
        FadeGain::ZeroDb => "audio_transition:cross_fade_0db",
    }
}

fn title_key(label: &str) -> String {
    format!("title:{label}")
}

fn plugin_key(format: PluginFormat, id: &str) -> String {
    format!("plugin:{}:{id}", format.label().to_lowercase())
}

pub(crate) fn favorite_star(
    ui: &mut egui::Ui,
    rect: Rect,
    card_hovered: bool,
    is_fav: bool,
    salt: impl Hash + std::fmt::Debug,
) -> bool {
    let spot = Rect::from_min_size(rect.min + vec2(2.0, 2.0), vec2(18.0, 18.0));
    let id = ui.make_persistent_id(("fav-star", salt));
    let resp = ui.interact(spot, id, Sense::click());
    if is_fav || card_hovered || resp.hovered() {
        let color = if is_fav {
            FAVORITE_GOLD
        } else {
            theme::colors().text_dim
        };
        ui.painter().text(
            spot.center(),
            Align2::CENTER_CENTER,
            egui_phosphor::regular::STAR,
            FontId::proportional(13.0),
            color,
        );
    }
    let tip = if is_fav {
        "Remove Favorite"
    } else {
        "Add Favorite"
    };
    resp.on_hover_text(tip).clicked()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bin {
    Toolbox,
    VideoTransitions,
    AudioTransitions,
    Titles,
    Generators,
    Effects,
    OpenFx,
    Filters,
    AudioFx,
    Favorites,
}

const BINS: [(Bin, &str, bool); 10] = [
    (Bin::Toolbox, "Toolbox", false),
    (Bin::VideoTransitions, "Video Transitions", true),
    (Bin::AudioTransitions, "Audio Transitions", true),
    (Bin::Titles, "Titles", true),
    (Bin::Generators, "Generators", true),
    (Bin::Effects, "Effects", true),
    (Bin::OpenFx, "OpenFX", false),
    (Bin::Filters, "Filters", true),
    (Bin::AudioFx, "Audio FX", false),
    (Bin::Favorites, "Favorites", false),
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
            Bin::Favorites => &[Bin::Favorites],
        }
    }
}

fn cards_area(ui: &mut egui::Ui, flat: bool, add: impl FnOnce(&mut egui::Ui)) {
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
    pub(crate) fn is_favorite_effect(&self, key: &str) -> bool {
        self.snap.favorite_effects.iter().any(|k| k == key)
    }

    pub(crate) fn toggle_favorite_effect(&self, key: &str) {
        self.send_request(Request::Picture(PictureCommand::EffectsFavorites {
            add: None,
            remove: None,
            toggle: Some(key.to_string()),
        }));
    }

    pub(crate) fn library_titles_shown(&self) -> bool {
        let e = self.pages.edit();
        self.desk.page == vidcut_commands::Page::Edit
            && e.visible(EditLeft::Effects)
            && (e.bin.parts().contains(&Bin::Titles) || e.bin == Bin::Favorites)
    }

    pub(crate) fn library_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        self.pool.unfocus();
        if self.project_shared().is_none() {
            ui.label(dim("Open a project to add effects"));
            return;
        }
        ui.horizontal(|ui| {
            let mut bins = self.pages.edit().bins;
            if ui.toggle_value(&mut bins, "Bins").clicked() {
                self.pages.show_bins(bins);
            }
            ui.label(RichText::new("Effects Library").strong());
        });
        ui.separator();
        let area = ui.available_rect_before_wrap();
        let split = match self.pages.edit().bins {
            true => (area.left() + BIN_LIST_WIDTH).min(area.right()),
            false => area.left(),
        };
        if self.pages.edit().bins {
            let list = Rect::from_min_max(area.min, pos2(split, area.bottom()));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list).id_salt("bins"));
            self.bin_list(&mut child);
        }
        let rest = Rect::from_min_max(pos2(split + 6.0, area.top()), area.max);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rest).id_salt("bin"));
        self.bin_cards(sheet_id, &mut child);
        ui.allocate_rect(area, egui::Sense::hover());
    }

    fn bin_list(&mut self, ui: &mut egui::Ui) {
        for (bin, label, child) in BINS {
            ui.horizontal(|ui| {
                if child {
                    ui.add_space(BIN_INDENT);
                }
                if ui
                    .selectable_label(self.pages.edit().bin == bin, label)
                    .clicked()
                {
                    self.pages.set_bin(bin);
                }
            });
        }
    }

    fn bin_cards(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let parts = self.pages.edit().bin.parts();
        if let [one] = parts {
            self.bin_part(sheet_id, ui, *one, false);
            return;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for part in parts {
                    self.bin_part(sheet_id, ui, *part, true);
                    ui.add_space(10.0);
                }
            });
    }

    fn bin_part(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, part: Bin, flat: bool) {
        match part {
            Bin::VideoTransitions => {
                if flat {
                    ui.label(RichText::new("Video Transitions").strong());
                }
                self.transitions_cards(sheet_id, ui, flat);
            }
            Bin::AudioTransitions => {
                if flat {
                    ui.label(RichText::new("Audio Transitions").strong());
                }
                self.audio_transitions_cards(sheet_id, ui, flat);
            }
            Bin::Titles => self.titles_cards(ui, flat),
            Bin::Generators => self.generators_cards(ui, flat),
            Bin::Effects => self.effect_cards(sheet_id, ui, flat, (true, false)),
            Bin::Filters => self.effect_cards(sheet_id, ui, flat, (false, true)),
            Bin::AudioFx => self.audio_plugin_cards(sheet_id, ui, flat),
            Bin::Favorites => self.favorites_cards(sheet_id, ui, flat),
            Bin::Toolbox | Bin::OpenFx => {}
        }
    }

    fn favorites_cards(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, flat: bool) {
        let mut any = false;
        cards_area(ui, flat, |ui| {
            any |= self.transitions_cards_filtered(sheet_id, ui, true, true);
            any |= self.audio_transitions_cards_filtered(sheet_id, ui, true, true);
            any |= self.titles_cards_filtered(ui, true, true);
            any |= self.generators_cards_filtered(ui, true, true);
            any |= self.effect_cards_filtered(sheet_id, ui, true, (true, true), true);
            any |= self.audio_plugin_cards_filtered(sheet_id, ui, true, true);
            if !any {
                ui.label(dim("No Favorites"));
            }
        });
    }
}

impl LibraryUi {
    pub(crate) fn show_effects(&mut self, tab: effect_browser::EffectsTab) {
        self.effects_tab = tab;
    }

    pub(crate) fn effects_shown(&self) -> bool {
        self.effects_tab == effect_browser::EffectsTab::Video
    }

    pub(crate) fn luts_frame(
        &mut self,
        snap: &crate::bridge::Snapshot,
        live: &crate::bridge::Bridge,
    ) -> bool {
        self.luts.frame(snap, live)
    }

    pub(crate) fn update_luts(&mut self, live: &crate::bridge::Bridge) {
        self.luts.update(live);
    }

    pub(crate) fn monitor_luts(
        snap: &crate::bridge::Snapshot,
        page: vidcut_commands::Page,
    ) -> [Option<std::path::PathBuf>; 2] {
        luts::Luts::monitor_luts(snap, page)
    }

    pub(crate) fn open_lut_folder(live: &crate::bridge::Bridge) -> Option<String> {
        luts::Luts::open_folder(live)
    }
}

#[cfg(test)]
mod tests {
    use vidcut_commands::GuiPanel;

    use super::Bin;
    use crate::pages::edit_page::EditPage;

    #[test]
    fn audio_transitions_panel_opens_its_bin_inside_toolbox() {
        assert!(Bin::Toolbox.parts().contains(&Bin::AudioTransitions));
        let mut page = EditPage::default();
        assert!(page.show(GuiPanel::AudioTransitions));
        assert_eq!(page.bin, Bin::AudioTransitions);
        assert_eq!(page.open(GuiPanel::AudioTransitions), Some(true));
        assert_eq!(page.open(GuiPanel::Transitions), Some(false));
    }

    #[test]
    fn audio_transition_keys_are_distinct_per_preset() {
        use super::audio_transition_key;
        use vidcut_project::model::{AudioTransition, FadeGain};

        assert_eq!(
            audio_transition_key(AudioTransition::cross_fade(FadeGain::Plus3Db)),
            "audio_transition:cross_fade_plus_3db"
        );
        assert_eq!(
            audio_transition_key(AudioTransition::cross_fade(FadeGain::Minus3Db)),
            "audio_transition:cross_fade_minus_3db"
        );
        assert_eq!(
            audio_transition_key(AudioTransition::cross_fade(FadeGain::ZeroDb)),
            "audio_transition:cross_fade_0db"
        );
    }
}
