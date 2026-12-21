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

pub(crate) fn elide(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let head: String = s.chars().take(n.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

pub(crate) fn format_khz(rate: u32) -> String {
    if rate.is_multiple_of(1000) {
        format!("{}", rate / 1000)
    } else {
        let s = format!("{:.1}", f64::from(rate) / 1000.0);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub(crate) fn format_name(f: vidcut_project::model::SubtitleFileFormat) -> &'static str {
    match f {
        vidcut_project::model::SubtitleFileFormat::Srt => "SRT",
        vidcut_project::model::SubtitleFileFormat::Srtx => "SRTX",
        vidcut_project::model::SubtitleFileFormat::Vtt => "WebVTT",
        vidcut_project::model::SubtitleFileFormat::Ttml => "TTML",
    }
}

fn language_name(code: &str) -> &'static str {
    match code {
        "af" => "Afrikaans",
        "am" => "Amharic",
        "ar" => "Arabic",
        "as" => "Assamese",
        "az" => "Azerbaijani",
        "ba" => "Bashkir",
        "be" => "Belarusian",
        "bg" => "Bulgarian",
        "bn" => "Bengali",
        "bo" => "Tibetan",
        "br" => "Breton",
        "bs" => "Bosnian",
        "ca" => "Catalan",
        "cs" => "Czech",
        "cy" => "Welsh",
        "da" => "Danish",
        "de" => "German",
        "el" => "Greek",
        "en" => "English",
        "es" => "Spanish",
        "et" => "Estonian",
        "eu" => "Basque",
        "fa" => "Persian",
        "fi" => "Finnish",
        "fil" => "Filipino",
        "fo" => "Faroese",
        "fr" => "French",
        "gl" => "Galician",
        "gu" => "Gujarati",
        "ha" => "Hausa",
        "haw" => "Hawaiian",
        "he" => "Hebrew",
        "hi" => "Hindi",
        "hr" => "Croatian",
        "ht" => "Haitian Creole",
        "hu" => "Hungarian",
        "hy" => "Armenian",
        "id" => "Indonesian",
        "is" => "Icelandic",
        "it" => "Italian",
        "ja" => "Japanese",
        "jw" => "Javanese",
        "ka" => "Georgian",
        "kk" => "Kazakh",
        "km" => "Khmer",
        "kn" => "Kannada",
        "ko" => "Korean",
        "la" => "Latin",
        "lb" => "Luxembourgish",
        "ln" => "Lingala",
        "lo" => "Lao",
        "lt" => "Lithuanian",
        "lv" => "Latvian",
        "mg" => "Malagasy",
        "mi" => "Maori",
        "mk" => "Macedonian",
        "ml" => "Malayalam",
        "mn" => "Mongolian",
        "mr" => "Marathi",
        "ms" => "Malay",
        "mt" => "Maltese",
        "my" => "Burmese",
        "ne" => "Nepali",
        "nl" => "Dutch",
        "nn" => "Norwegian Nynorsk",
        "no" => "Norwegian",
        "oc" => "Occitan",
        "pa" => "Punjabi",
        "pl" => "Polish",
        "ps" => "Pashto",
        "pt" => "Portuguese",
        "ro" => "Romanian",
        "ru" => "Russian",
        "sa" => "Sanskrit",
        "sd" => "Sindhi",
        "si" => "Sinhala",
        "sk" => "Slovak",
        "sl" => "Slovenian",
        "sn" => "Shona",
        "so" => "Somali",
        "sq" => "Albanian",
        "sr" => "Serbian",
        "su" => "Sundanese",
        "sv" => "Swedish",
        "sw" => "Swahili",
        "ta" => "Tamil",
        "te" => "Telugu",
        "tg" => "Tajik",
        "th" => "Thai",
        "tk" => "Turkmen",
        "tl" => "Tagalog",
        "tr" => "Turkish",
        "tt" => "Tatar",
        "uk" => "Ukrainian",
        "ur" => "Urdu",
        "uz" => "Uzbek",
        "vi" => "Vietnamese",
        "yi" => "Yiddish",
        "yo" => "Yoruba",
        "yue" => "Cantonese",
        "zh" => "Chinese",
        _ => "",
    }
}

pub(crate) fn language_label(code: &str) -> String {
    match language_name(code.split('-').next().unwrap_or(code)) {
        "" => code.to_string(),
        name => format!("{name} ({code})"),
    }
}

pub(crate) fn anchor_buttons(
    ui: &mut egui::Ui,
    anchor: &mut Option<vidcut_project::model::TitleAnchor>,
    usual: vidcut_project::model::TitleAnchor,
) -> bool {
    let [across, down] = anchor.unwrap_or(usual).fractions();
    let at = |i: usize| i as f64 / 2.0;
    let mut changed = false;
    for (i, label) in ["Left", "Middle", "Right"].into_iter().enumerate() {
        if ui.radio(across == at(i), label).clicked() && across != at(i) {
            *anchor = Some(vidcut_project::model::TitleAnchor::at([at(i), down]));
            changed = true;
        }
    }
    ui.separator();
    for (i, label) in ["Top", "Middle", "Bottom"].into_iter().enumerate() {
        if ui.radio(down == at(i), label).clicked() && down != at(i) {
            *anchor = Some(vidcut_project::model::TitleAnchor::at([across, at(i)]));
            changed = true;
        }
    }
    changed
}

#[derive(Debug, Default)]
pub(crate) struct Hear(std::collections::HashMap<vidcut_project::model::TrackId, bool>);

impl Hear {
    pub(crate) fn heard(
        &self,
        p: &vidcut_project::model::Project,
        sheet_id: &vidcut_project::model::SheetId,
    ) -> Vec<vidcut_project::model::TrackId> {
        let solo = p.any_solo(sheet_id);
        p.tracks(sheet_id)
            .iter()
            .filter(|t| t.every_clip().any(|c| c.audio.is_some()))
            .filter(|t| self.0.get(&t.id).copied().unwrap_or(p.audible(*t, solo)))
            .map(|t| t.id)
            .collect()
    }

    pub(crate) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &vidcut_project::model::Project,
        sheet_id: &vidcut_project::model::SheetId,
    ) -> Vec<vidcut_project::model::TrackId> {
        let solo = p.any_solo(sheet_id);
        let mut heard = Vec::new();
        ui.horizontal_wrapped(|ui| {
            let sounding: Vec<_> = p
                .tracks(sheet_id)
                .iter()
                .filter(|t| t.every_clip().any(|c| c.audio.is_some()))
                .collect();
            if sounding.is_empty() {
                ui.label(crate::controls::theme::dim("No track has sound"));
            }
            for t in sounding {
                let mut on = self.0.get(&t.id).copied().unwrap_or(p.audible(t, solo));
                let label = match &t.name {
                    Some(name) => format!("{} {name}", t.place()),
                    None => t.place(),
                };
                if ui.checkbox(&mut on, label).changed() {
                    self.0.insert(t.id, on);
                }
                if on {
                    heard.push(t.id);
                }
            }
        });
        heard
    }
}
