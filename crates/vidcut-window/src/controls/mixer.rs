use eframe::egui::{self, Color32, RichText};
use vidcut_project::model::{TrackView, VcaLevel};

use crate::controls::theme;

pub(crate) fn fader_text(db: f64) -> String {
    if vidcut_project::fader::fader_silent(db) {
        "-∞ dB".into()
    } else {
        format!("{db:+.1} dB")
    }
}

pub(crate) fn shown_fader(own: f64, above: f64) -> f64 {
    let range = vidcut_project::fader::FADER;
    (own + above).clamp(*range.start(), *range.end())
}

pub(crate) fn own_fader(shown: f64, above: f64) -> f64 {
    let range = vidcut_project::fader::FADER;
    ((shown - above).clamp(*range.start(), *range.end()) * 100.0).round() / 100.0
}

pub(crate) fn solo_look(t: TrackView<'_>, vca: VcaLevel, text: RichText) -> egui::Button<'static> {
    if !(t.solo || vca.solo || t.solo_safe) {
        return egui::Button::selectable(false, text);
    }
    let fill = if t.solo_safe {
        theme::SOLO_SAFE
    } else {
        theme::colors().ok
    };
    egui::Button::selectable(true, text.color(Color32::BLACK)).fill(fill)
}
