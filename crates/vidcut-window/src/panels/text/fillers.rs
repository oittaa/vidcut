use std::collections::BTreeMap;

use eframe::egui;
use vidcut_commands::{ProjectCommand, ProjectSet, Request};
use vidcut_project::transcript::{FILLER_LANGUAGES, built_in_fillers, filler_list};
use vidcut_settings::preferences::{PreferencesPatch, TranscriptsPatch};

use super::speech::language_label;
use crate::frame::workspace::dim;

pub(crate) type Lists = BTreeMap<String, Vec<String>>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Scope {
    Project,
    All,
}

#[derive(Debug)]
pub(crate) struct FillerEditor {
    pub(super) language: String,
    pub(crate) scope: Scope,
    text: String,
    loaded: Option<(String, Scope, Vec<String>)>,
}

impl Default for FillerEditor {
    fn default() -> Self {
        Self::new("en".into(), Scope::All)
    }
}

impl FillerEditor {
    pub(super) fn new(language: String, scope: Scope) -> Self {
        Self {
            language,
            scope,
            text: String::new(),
            loaded: None,
        }
    }
}

pub(crate) struct Change {
    pub(super) scope: Scope,
    language: String,
    words: Option<Vec<String>>,
}

impl Change {
    fn lists(&self) -> BTreeMap<String, Option<Vec<String>>> {
        let mut lists = BTreeMap::new();
        lists.insert(self.language.clone(), self.words.clone());
        lists
    }

    pub(crate) fn to_request(&self) -> Request {
        match self.scope {
            Scope::Project => Request::Project(ProjectCommand::ProjectSet(ProjectSet {
                fillers: Some(self.lists()),
                ..ProjectSet::default()
            })),
            Scope::All => {
                Request::Project(ProjectCommand::PreferencesSet(self.preferences_patch()))
            }
        }
    }

    pub(crate) fn preferences_patch(&self) -> PreferencesPatch {
        PreferencesPatch {
            transcripts: Some(TranscriptsPatch {
                fillers: Some(self.lists()),
            }),
            ..PreferencesPatch::default()
        }
    }
}

fn in_use(
    scope: Scope,
    language: &str,
    project: Option<&Lists>,
    preferred: &Lists,
) -> (Vec<String>, &'static str) {
    if scope == Scope::Project
        && let Some(words) = project.and_then(|p| p.get(language))
    {
        return (words.clone(), "this project's own list");
    }
    if let Some(words) = preferred.get(language) {
        return (words.clone(), "your list for all projects");
    }
    (built_in_fillers(language), "the built-in list")
}

pub(crate) fn editor(
    ui: &mut egui::Ui,
    e: &mut FillerEditor,
    project: Option<&Lists>,
    preferred: &Lists,
    busy: bool,
) -> Option<Change> {
    ui.horizontal(|ui| {
        ui.label("Language");
        egui::ComboBox::from_id_salt("filler-language")
            .selected_text(language_label(&e.language))
            .height(320.0)
            .show_ui(ui, |ui| {
                for code in FILLER_LANGUAGES {
                    ui.selectable_value(&mut e.language, code.to_string(), language_label(code));
                }
            });
    });
    if project.is_some() {
        ui.horizontal(|ui| {
            ui.label("For");
            ui.radio_value(&mut e.scope, Scope::Project, "This project");
            ui.radio_value(&mut e.scope, Scope::All, "All projects");
        });
    }
    let (words, from) = in_use(e.scope, &e.language, project, preferred);
    let now = (e.language.clone(), e.scope, words.clone());
    if e.loaded.as_ref() != Some(&now) {
        e.text = words.join(" ");
        e.loaded = Some(now);
    }
    ui.add_enabled(
        !busy,
        egui::TextEdit::multiline(&mut e.text)
            .desired_rows(3)
            .desired_width(f32::INFINITY),
    );
    ui.label(dim(format!(
        "Spaces or commas between words; case doesn't matter. In use: {from}."
    )));
    let typed: Vec<String> = e
        .text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect();
    let typed = filler_list(&typed).unwrap_or_default();
    let mut change = None;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!busy && typed != words, egui::Button::new("Save"))
            .clicked()
        {
            change = Some(Change {
                scope: e.scope,
                language: e.language.clone(),
                words: Some(typed.clone()),
            });
        }
        let (label, own) = match e.scope {
            Scope::Project => (
                "Use the List for All Projects",
                project.is_some_and(|p| p.contains_key(&e.language)),
            ),
            Scope::All => ("Use the Built-in List", preferred.contains_key(&e.language)),
        };
        if ui
            .add_enabled(!busy && own, egui::Button::new(label))
            .clicked()
        {
            change = Some(Change {
                scope: e.scope,
                language: e.language.clone(),
                words: None,
            });
        }
    });
    change
}
