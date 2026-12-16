use eframe::egui;
use serde_json::{Value, json};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    MediaId, MediaUpscaler, ProjectUpscaler, Retime, Sharpness, Upscale, Upscaler,
};

use crate::bridge::{self, Model};
use crate::workspace::Workspace;
use vidcut_project::catalog::Need;
use vidcut_project::lookup;

const NAMES: [(Upscaler, &str); 4] = [
    (Upscaler::Macos, "AI"),
    (Upscaler::AiSlow, "AI Slow"),
    (Upscaler::AiFast, "AI Fast"),
    (Upscaler::Classic, "Classic"),
];

#[cfg(target_os = "macos")]
pub(crate) const UPSCALERS: &[(MediaUpscaler, &str)] = &[
    (MediaUpscaler::Project, "Project Settings"),
    (MediaUpscaler::Macos, "AI"),
    (MediaUpscaler::Classic, "Classic"),
];

#[cfg(not(target_os = "macos"))]
pub(crate) const UPSCALERS: &[(MediaUpscaler, &str)] = &[
    (MediaUpscaler::Project, "Project Settings"),
    (MediaUpscaler::AiSlow, "AI Slow"),
    (MediaUpscaler::AiFast, "AI Fast"),
    (MediaUpscaler::Classic, "Classic"),
];

#[cfg(target_os = "macos")]
pub(crate) const PROJECT_UPSCALERS: &[(ProjectUpscaler, &str)] = &[
    (ProjectUpscaler::Auto, "Auto"),
    (ProjectUpscaler::Macos, "AI"),
    (ProjectUpscaler::Classic, "Classic"),
];

#[cfg(not(target_os = "macos"))]
pub(crate) const PROJECT_UPSCALERS: &[(ProjectUpscaler, &str)] = &[
    (ProjectUpscaler::Auto, "Auto"),
    (ProjectUpscaler::AiSlow, "AI Slow"),
    (ProjectUpscaler::AiFast, "AI Fast"),
    (ProjectUpscaler::Classic, "Classic"),
];

pub(crate) const SHARPNESS: [(Sharpness, &str); 3] = [
    (Sharpness::Low, "Low"),
    (Sharpness::Medium, "Medium"),
    (Sharpness::High, "High"),
];

pub(crate) fn label_of<T: PartialEq + Copy>(list: &[(T, &'static str)], value: T) -> &'static str {
    list.iter()
        .find(|(v, _)| *v == value)
        .map_or("", |(_, l)| *l)
}

pub(crate) fn upscaler_text(u: MediaUpscaler, label: &str, project: ProjectUpscaler) -> String {
    match u {
        MediaUpscaler::Project => {
            format!(
                "Project Settings ({})",
                label_of(&NAMES, project.upscaler())
            )
        }
        _ => label.into(),
    }
}

pub(crate) fn project_upscaler_text(u: ProjectUpscaler, label: &str) -> String {
    match u {
        ProjectUpscaler::Auto => format!("Auto ({})", label_of(&NAMES, u.upscaler())),
        _ => label.into(),
    }
}

pub(crate) fn described(s: Upscale) -> String {
    match s.upscaler {
        Upscaler::Classic => format!("Classic, Sharpness {}", label_of(&SHARPNESS, s.sharpness)),
        u => label_of(&NAMES, u).to_string(),
    }
}

pub(crate) fn choices() -> Vec<(&'static str, &'static str)> {
    UPSCALERS
        .iter()
        .filter_map(|&(m, name)| m.upscaler().map(|u| (name, does(u))))
        .collect()
}

fn does(u: Upscaler) -> &'static str {
    match u {
        Upscaler::Macos => "The scaler of macOS, for pictures up to 1920×1080.",
        Upscaler::AiSlow => {
            "Slow. Invents more detail, and can look better on low-quality sources."
        }
        Upscaler::AiFast => "Fast. Adds detail to SDR and HDR pictures of any size.",
        Upscaler::Classic => {
            "Lanczos, or bicubic at Low Sharpness. Adds no detail. Runs everywhere."
        }
    }
}

pub(crate) fn unfit<'a>(
    s: Upscale,
    media: impl IntoIterator<Item = &'a vidcut_project::model::Media>,
    timeline: vidcut_project::model::TimelineSpace,
) -> Option<String> {
    if !s.ai() {
        return None;
    }
    media
        .into_iter()
        .find_map(|m| bridge::ask().not_upscaled(m, s.upscaler, timeline))
        .map(|why| format!("{} can't take {why}", label_of(&NAMES, s.upscaler)))
}

pub(super) fn field<T: serde::de::DeserializeOwned>(params: &Value, key: &str) -> Option<T> {
    params
        .get(key)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
}

pub(crate) fn needed(retimes: &[Retime], upscalers: &[Upscaler]) -> Vec<Need> {
    let retimes = retimes.iter().map(|r| Model::Retime(*r));
    let upscalers = upscalers.iter().map(|u| Model::Upscale(*u));
    retimes
        .chain(upscalers)
        .flat_map(|m| bridge::ask().missing(m))
        .collect()
}

fn with_download(method: &str, params: &mut Value) {
    match params.get_mut("commands").and_then(Value::as_array_mut) {
        Some(commands) if method == "apply" => {
            for c in commands {
                c["params"]["download"] = json!(true);
            }
        }
        _ => params["download"] = json!(true),
    }
}

impl Workspace {
    fn models_of(&self, sheet_id: &SheetId, method: &str, params: &Value) -> bridge::Models {
        let Some(p) = self.project_shared() else {
            return Default::default();
        };
        if method == "media.set" {
            let media: Vec<MediaId> = field(params, "media").unwrap_or_default();
            let set = lookup::UpscaleSet {
                on: field(params, "upscale"),
                sharpness: None,
                upscaler: field(params, "upscaler"),
            };
            return (Vec::new(), lookup::ai_upscalers(&p, &media, &set));
        }
        serde_json::from_value(json!({ "method": method, "params": params }))
            .ok()
            .and_then(|r| bridge::ask().models_after(&p, sheet_id, &r).ok())
            .unwrap_or_default()
    }

    pub(crate) fn send_asking(&mut self, sheet_id: &SheetId, method: &'static str, params: Value) {
        let (retimes, upscalers) = self.models_of(sheet_id, method, &params);
        let needs = needed(&retimes, &upscalers);
        if needs.is_empty() {
            self.send(method, params);
        } else {
            self.inspector.models_asking = Some((method, params, needs));
        }
    }

    pub(crate) fn models_prompt(&mut self, ctx: &egui::Context) {
        let Some((method, params, needs)) = &self.inspector.models_asking else {
            return;
        };
        match crate::text::speech::ask_download(ctx, "models-download", needs, "Download") {
            Some(true) => {
                let (method, mut params) = (*method, params.clone());
                self.inspector.models_asking = None;
                with_download(method, &mut params);
                self.send(method, params);
            }
            Some(false) => self.inspector.models_asking = None,
            None => {}
        }
    }

    pub(crate) fn set_upscale(&mut self, sheet_id: &SheetId, media: &[MediaId], mut params: Value) {
        params["media"] = json!(media);
        self.send_asking(sheet_id, "media.set", params);
    }
}
