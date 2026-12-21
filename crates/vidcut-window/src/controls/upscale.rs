use vidcut_commands::{
    ColorCommand, EditCommand, MediaCommand, PictureCommand, ProjectCommand, Request, SoundCommand,
    SubtitlesCommand, TimelineCommand,
};
use vidcut_project::catalog::Need;
use vidcut_project::model::{
    ClipRetime, Media, MediaUpscaler, ProjectRetime, ProjectUpscaler, Retime, Sharpness,
    TimelineSpace, Upscale, Upscaler,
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

#[cfg(target_os = "macos")]
pub(crate) const PROCESSES: [ClipRetime; 4] = [
    ClipRetime::Project,
    ClipRetime::Nearest,
    ClipRetime::FrameBlend,
    ClipRetime::Macos,
];

#[cfg(not(target_os = "macos"))]
pub(crate) const PROCESSES: [ClipRetime; 5] = [
    ClipRetime::Project,
    ClipRetime::Nearest,
    ClipRetime::FrameBlend,
    ClipRetime::AiFast,
    ClipRetime::AiSlow,
];

#[cfg(target_os = "macos")]
pub(crate) const PROJECT_PROCESSES: [ProjectRetime; 4] = [
    ProjectRetime::Auto,
    ProjectRetime::Nearest,
    ProjectRetime::FrameBlend,
    ProjectRetime::Macos,
];

#[cfg(not(target_os = "macos"))]
pub(crate) const PROJECT_PROCESSES: [ProjectRetime; 5] = [
    ProjectRetime::Auto,
    ProjectRetime::Nearest,
    ProjectRetime::FrameBlend,
    ProjectRetime::AiFast,
    ProjectRetime::AiSlow,
];

pub(crate) fn clip_text(r: ClipRetime, project: Retime) -> String {
    match r {
        ClipRetime::Project => format!("Project Settings ({})", project.title()),
        r => r.title().into(),
    }
}

pub(crate) fn project_text(r: ProjectRetime) -> String {
    match r {
        ProjectRetime::Auto => format!("Auto ({} for slow motion)", Retime::ai_here().title()),
        r => r.title().into(),
    }
}

pub(crate) fn retime_choices() -> Vec<(&'static str, &'static str)> {
    PROCESSES
        .iter()
        .filter_map(|c| c.process().map(|r| (r.title(), retime_does(r))))
        .collect()
}

fn retime_does(r: Retime) -> &'static str {
    match r {
        Retime::Nearest => "Repeats or skips source frames. Makes no new frames.",
        Retime::FrameBlend => "Mixes the two source frames around each frame.",
        Retime::AiFast => "Makes new frames from the motion. Fast, also for UHD video.",
        Retime::AiSlow => "Slower than AI Fast, with frames nearer to the real ones.",
        Retime::Macos => "The frame rate conversion of macOS. Makes new frames from the motion.",
    }
}
