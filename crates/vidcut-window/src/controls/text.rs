use std::sync::Arc;

use eframe::egui::{self, Color32, FontId};

pub(crate) fn full_on_hover(r: &egui::Response, shown: &egui::Galley, full: &str) {
    if shown.elided {
        r.clone().on_hover_text(full.to_owned());
    }
}

pub(crate) fn one_line(
    ui: &egui::Ui,
    text: &str,
    width: f32,
    font: FontId,
    color: Color32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping {
        max_width: width.max(8.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.painter().layout_job(job)
}
