use eframe::egui::{self, RichText};
use egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE;

use crate::controls::theme;

pub(crate) fn label(ui: &mut egui::Ui, text: &str, set: bool) {
    let c = theme::colors();
    ui.label(RichText::new(text).color(if set { c.accent } else { c.text_dim }));
}

pub(crate) fn reset(ui: &mut egui::Ui, shown: bool) -> bool {
    let r = ui.add_visible(
        shown,
        egui::Button::new(ARROW_COUNTER_CLOCKWISE).frame(false),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, shown, "Reset"));
    r.clicked()
}

pub(crate) fn group<R>(
    ui: &mut egui::Ui,
    name: &str,
    header: impl FnOnce(&mut egui::Ui) -> R,
    rows: impl FnOnce(&mut egui::Ui),
) -> R {
    switched_group(ui, name, None, header, rows).1
}

pub(crate) fn switched_group<R>(
    ui: &mut egui::Ui,
    name: &str,
    switch: Option<bool>,
    header: impl FnOnce(&mut egui::Ui) -> R,
    rows: impl FnOnce(&mut egui::Ui),
) -> (Option<bool>, R) {
    switched_fold(ui, name, switch, header, |ui| {
        egui::Grid::new(("inspector-rows", name))
            .num_columns(3)
            .min_col_width(84.0)
            .spacing([8.0, 6.0])
            .show(ui, rows);
    })
}

pub(crate) fn switched_fold<R>(
    ui: &mut egui::Ui,
    name: &str,
    switch: Option<bool>,
    header: impl FnOnce(&mut egui::Ui) -> R,
    body: impl FnOnce(&mut egui::Ui),
) -> (Option<bool>, R) {
    let id = ui.make_persistent_id(("inspector", name));
    let (_, header, _) =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
            .show_header(ui, |ui| {
                let flipped = switch.and_then(|now| {
                    let mut on = now;
                    ui.checkbox(&mut on, "").clicked().then_some(on)
                });
                ui.label(RichText::new(name).strong());
                (flipped, header(ui))
            })
            .body(body);
    header.inner
}
