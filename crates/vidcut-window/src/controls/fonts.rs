use eframe::egui;

use crate::bridge::{self, FontNames, Fonts};

pub(crate) fn shown_fonts(ctx: &egui::Context) -> Fonts {
    ctx.data(|d| d.get_temp(egui::Id::unique("gui-fonts")))
        .unwrap_or_default()
}

pub(crate) fn show_fonts(ctx: &egui::Context, fonts: Fonts) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("gui-fonts"), fonts));
}

pub(crate) fn percent(v: Option<f64>) -> String {
    let Some(n) = v else {
        return String::new();
    };
    let p = n * 100.0;
    let s = format!("{p:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn number(raw: &str, what: &str) -> Result<Option<f64>, String> {
    let t = raw.trim().trim_end_matches('%').trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<f64>()
        .map(|n| Some(n / 100.0))
        .map_err(|_| format!("{what} is a percent, such as 5.5"))
}

pub(crate) fn field(raw: &str) -> Option<String> {
    let t = raw.trim();
    (!t.is_empty()).then(|| t.to_string())
}

pub(crate) fn kept_number(
    shown: &str,
    stored: Option<f64>,
    what: &str,
) -> Result<Option<f64>, String> {
    if shown.trim() == percent(stored) {
        Ok(stored)
    } else {
        number(shown, what)
    }
}

pub(crate) fn filled(shown: &str, stored: Option<f64>) -> String {
    if shown.trim().is_empty() {
        percent(stored)
    } else {
        shown.to_string()
    }
}

pub(crate) fn swatch(ui: &mut egui::Ui, text: &mut String, usual: [u8; 3]) -> bool {
    let mut rgb = vidcut_project::subtitles::color(text)
        .and_then(|c| vidcut_project::subtitles::rgb(&c))
        .unwrap_or(usual);
    let changed = ui.color_edit_button_srgb(&mut rgb).changed();
    if changed {
        let [r, g, b] = rgb;
        *text = format!("#{r:02x}{g:02x}{b:02x}");
    }
    changed
}

#[derive(Debug)]
pub(crate) struct FontChoices {
    fonts: Fonts,
    names: FontNames,
}

impl std::ops::Deref for FontChoices {
    type Target = FontNames;

    fn deref(&self) -> &FontNames {
        &self.names
    }
}

impl FontChoices {
    fn of(fonts: Fonts) -> Self {
        Self {
            names: bridge::ask().font_names(&fonts),
            fonts,
        }
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.known.contains(&name.trim().to_lowercase())
    }
}

pub(crate) fn cached_font_choices(ctx: &egui::Context) -> std::sync::Arc<FontChoices> {
    let key = egui::Id::unique("gui-font-choices");
    let fonts = shown_fonts(ctx);
    if let Some(cached) = ctx.data(|d| d.get_temp::<std::sync::Arc<FontChoices>>(key))
        && !cached.all.is_empty()
        && cached.fonts == fonts
    {
        return cached;
    }
    let next = std::sync::Arc::new(FontChoices::of(fonts));
    ctx.data_mut(|d| d.insert_temp(key, next.clone()));
    next
}

pub(crate) fn font_list_hover(
    ui: &mut egui::Ui,
    salt: &str,
    font: &mut String,
    choices: &FontChoices,
) -> (bool, Option<String>) {
    let mut changed = false;
    let mut hovered = None;
    if choices.all.is_empty() && choices.project.is_empty() {
        return (changed, hovered);
    }
    let mut pick_from = |ui: &mut egui::Ui, names: &[String]| {
        let needle = font.trim().to_lowercase();
        for name in names {
            let r = ui.selectable_label(name.trim().to_lowercase() == needle, name);
            if r.hovered() {
                hovered = Some(name.clone());
            }
            if r.clicked() {
                *font = name.clone();
                changed = true;
            }
        }
    };
    egui::ComboBox::from_id_salt(salt)
        .selected_text("")
        .width(0.0)
        .show_ui(ui, |ui| {
            if !choices.project.is_empty() {
                ui.label("Project Fonts");
                pick_from(ui, &choices.project);
                ui.separator();
            }
            pick_from(ui, &choices.all);
        });
    (changed, hovered)
}

pub(crate) fn font_list(
    ui: &mut egui::Ui,
    salt: &str,
    font: &mut String,
    choices: &FontChoices,
) -> bool {
    font_list_hover(ui, salt, font, choices).0
}
