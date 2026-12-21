use eframe::egui;

use crate::bridge::Fonts;

pub(crate) fn shown_fonts(ctx: &egui::Context) -> Fonts {
    ctx.data(|d| d.get_temp(egui::Id::unique("gui-fonts")))
        .unwrap_or_default()
}
