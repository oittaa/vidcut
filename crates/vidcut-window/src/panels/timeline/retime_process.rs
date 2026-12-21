use vidcut_commands::{ClipRef, ClipSet, EditCommand, OneOrMany, Request};
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, ClipRetime, ProjectRetime, Retime};

use crate::frame::workspace::Workspace;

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

pub(crate) fn choices() -> Vec<(&'static str, &'static str)> {
    PROCESSES
        .iter()
        .filter_map(|c| c.process().map(|r| (r.title(), does(r))))
        .collect()
}

fn does(r: Retime) -> &'static str {
    match r {
        Retime::Nearest => "Repeats or skips source frames. Makes no new frames.",
        Retime::FrameBlend => "Mixes the two source frames around each frame.",
        Retime::AiFast => "Makes new frames from the motion. Fast, also for UHD video.",
        Retime::AiSlow => "Slower than AI Fast, with frames nearer to the real ones.",
        Retime::Macos => "The frame rate conversion of macOS. Makes new frames from the motion.",
    }
}

impl Workspace {
    pub(crate) fn set_retime(&mut self, sheet_id: &SheetId, clips: &[ClipId], retime: ClipRetime) {
        let clips = clips.iter().copied().map(ClipRef::Id).collect();
        self.send_asking_request(
            sheet_id,
            Request::Edit(EditCommand::ClipSet(ClipSet {
                retime: Some(retime),
                ..ClipSet::new(OneOrMany::Many(clips))
            })),
        );
    }
}
