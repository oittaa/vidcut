use eframe::egui;
use serde_json::{Value, json};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    MediaId, MediaUpscaler, ProjectUpscaler, Retime, Sharpness, Upscale, Upscaler,
};

use crate::bridge::{self, Model};
use crate::workspace::Workspace;
use vidcut_commands::{
    ColorCommand, EditCommand, MediaCommand, MediaSet, OneOrMany, PictureCommand, ProjectCommand,
    Request, SoundCommand, SubtitlesCommand, TimelineCommand,
};
use vidcut_project::catalog::Need;
use vidcut_project::lookup;

pub(super) enum AskingCommand {
    Request(Box<Request>),
    Json(&'static str, Value),
}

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

pub(super) fn with_download_request(request: &mut Request) {
    match request {
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            for c in commands {
                with_download_request(c);
            }
        }
        Request::Project(ProjectCommand::ProjectSet(p)) => p.download = true,
        Request::Project(ProjectCommand::ModelsCheck { download, .. }) => *download = true,
        Request::Media(MediaCommand::VoicesSave(p)) => p.download = true,
        Request::Media(MediaCommand::MediaSet(p)) => p.download = true,
        Request::Media(MediaCommand::AnalyzeSilence(p)) => p.download = true,
        Request::Timeline(TimelineCommand::MulticamSmartSwitch(p)) => p.download = true,
        Request::Timeline(TimelineCommand::TrackSet(p)) => p.download = true,
        Request::Edit(EditCommand::EditCloseUp { download, .. }) => *download = true,
        Request::Edit(EditCommand::EditDissolve(p)) => p.download = true,
        Request::Edit(EditCommand::EditTransition(p)) => p.download = true,
        Request::Edit(EditCommand::EditRippleDeleteSilence(p)) => p.download = true,
        Request::Edit(EditCommand::EditChangeSpeed(p)) => p.download = true,
        Request::Edit(EditCommand::SpeedSet(p)) => p.download = true,
        Request::Edit(EditCommand::ClipSet(p)) => p.download = true,
        Request::Picture(PictureCommand::PictureReframe(p)) => p.download = true,
        Request::Picture(PictureCommand::MotionFind(p)) => p.download = true,
        Request::Picture(PictureCommand::MotionTrack(p)) => p.download = true,
        Request::Color(ColorCommand::GradeMaskClick(p)) => p.download = true,
        Request::Color(ColorCommand::GradeMaskSet { download, .. })
        | Request::Color(ColorCommand::GradeMaskTrack { download, .. })
        | Request::Color(ColorCommand::GradeMaskRetrack { download, .. }) => *download = true,
        Request::Color(ColorCommand::GradeMaskClear(p)) => p.download = true,
        Request::Sound(SoundCommand::SpeakersMatch(p)) => p.download = true,
        Request::Subtitles(SubtitlesCommand::SubtitlesRetime(p)) => p.download = true,
        Request::Subtitles(SubtitlesCommand::SubtitlesTimeWords(p)) => p.download = true,
        _ => {}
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

    fn models_of_request(&self, sheet_id: &SheetId, request: &Request) -> bridge::Models {
        let Some(p) = self.project_shared() else {
            return Default::default();
        };
        if let Request::Media(MediaCommand::MediaSet(s)) = request {
            let set = lookup::UpscaleSet {
                on: s.upscale,
                sharpness: None,
                upscaler: s.upscaler,
            };
            let media = s.media.to_vec();
            return (Vec::new(), lookup::ai_upscalers(&p, &media, &set));
        }
        bridge::ask()
            .models_after(&p, sheet_id, request)
            .unwrap_or_default()
    }

    pub(crate) fn send_asking(&mut self, sheet_id: &SheetId, method: &'static str, params: Value) {
        let (retimes, upscalers) = self.models_of(sheet_id, method, &params);
        let needs = needed(&retimes, &upscalers);
        if needs.is_empty() {
            self.send(method, params);
        } else {
            self.inspector.models_asking = Some((AskingCommand::Json(method, params), needs));
        }
    }

    pub(crate) fn send_asking_request(&mut self, sheet_id: &SheetId, request: Request) {
        let (retimes, upscalers) = self.models_of_request(sheet_id, &request);
        let needs = needed(&retimes, &upscalers);
        if needs.is_empty() {
            self.send_request(request);
        } else {
            self.inspector.models_asking = Some((AskingCommand::Request(Box::new(request)), needs));
        }
    }

    pub(crate) fn models_prompt(&mut self, ctx: &egui::Context) {
        let Some((_, needs)) = &self.inspector.models_asking else {
            return;
        };
        match crate::text::speech::ask_download(ctx, "models-download", needs, "Download") {
            Some(true) => match self.inspector.models_asking.take() {
                Some((AskingCommand::Request(mut request), _)) => {
                    with_download_request(&mut request);
                    self.send_request(*request);
                }
                Some((AskingCommand::Json(method, mut params), _)) => {
                    with_download(method, &mut params);
                    self.send(method, params);
                }
                None => {}
            },
            Some(false) => self.inspector.models_asking = None,
            None => {}
        }
    }

    pub(crate) fn set_upscale(&mut self, sheet_id: &SheetId, media: &[MediaId], mut params: Value) {
        params["media"] = json!(media);
        self.send_asking(sheet_id, "media.set", params);
    }

    pub(crate) fn set_upscale_request(
        &mut self,
        sheet_id: &SheetId,
        media: &[MediaId],
        mut set: MediaSet,
    ) {
        set.media = OneOrMany::Many(media.to_vec());
        self.send_asking_request(sheet_id, Request::Media(MediaCommand::MediaSet(set)));
    }
}
