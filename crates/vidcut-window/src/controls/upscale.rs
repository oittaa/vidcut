use vidcut_commands::{
    ColorCommand, EditCommand, MediaCommand, PictureCommand, ProjectCommand, Request, SoundCommand,
    SubtitlesCommand, TimelineCommand,
};
use vidcut_project::catalog::Need;
use vidcut_project::model::{
    Media, MediaUpscaler, ProjectUpscaler, Retime, Sharpness, TimelineSpace, Upscale, Upscaler,
};

use crate::bridge::{self, Model};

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
    media: impl IntoIterator<Item = &'a Media>,
    timeline: TimelineSpace,
) -> Option<String> {
    if !s.ai() {
        return None;
    }
    media
        .into_iter()
        .find_map(|m| bridge::ask().not_upscaled(m, s.upscaler, timeline))
        .map(|why| format!("{} can't take {why}", label_of(&NAMES, s.upscaler)))
}

pub(crate) fn needed(retimes: &[Retime], upscalers: &[Upscaler]) -> Vec<Need> {
    let retimes = retimes.iter().map(|r| Model::Retime(*r));
    let upscalers = upscalers.iter().map(|u| Model::Upscale(*u));
    retimes
        .chain(upscalers)
        .flat_map(|m| bridge::ask().missing(m))
        .collect()
}

pub(crate) fn with_download_request(request: &mut Request) {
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
