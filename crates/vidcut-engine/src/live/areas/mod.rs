pub(crate) mod color;
pub(crate) mod edit;
pub(crate) mod export;
pub(crate) mod media;
pub(crate) mod picture;
pub(crate) mod project;
pub(crate) mod sound;
pub(crate) mod subtitles;
pub(crate) mod timeline;
pub(crate) mod window;

use std::path::Path;
use std::time::Duration;
use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, Request, Response};
use vidcut_project::Project;
use vidcut_project::model::SheetId;

use super::handle::WAIT_LIMIT;
use super::{Job, Live, LocalPieces, Step};

pub(in crate::live) enum PreCheck {
    Handled,
    Proceed(Box<Envelope>, Box<Job>, Option<Duration>),
}

pub(in crate::live) fn pre_check(live: &mut Live, envelope: Envelope, job: Job) -> PreCheck {
    match &envelope.request {
        Request::Export(_) => export::pre_check(live, envelope, job),
        _ => PreCheck::Proceed(Box::new(envelope), Box::new(job), Some(WAIT_LIMIT)),
    }
}

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    match &envelope.request {
        Request::Color(_) => color::dispatch(live, envelope, job),
        Request::Edit(_) => edit::dispatch(live, envelope, job),
        Request::Export(_) => export::dispatch(live, envelope, job),
        Request::Media(_) => media::dispatch(live, envelope, job),
        Request::Picture(_) => picture::dispatch(live, envelope, job),
        Request::Project(_) => project::dispatch(live, envelope, job),
        Request::Sound(_) => sound::dispatch(live, envelope, job),
        Request::Subtitles(_) => subtitles::dispatch(live, envelope, job),
        Request::Timeline(_) => timeline::dispatch(live, envelope, job),
        Request::Window(_) => window::dispatch(live, envelope, job),
    }
}

pub(in crate::live) fn bind_envelope(
    live: &mut Live,
    envelope: &mut Envelope,
    playhead: i64,
) -> Result<()> {
    match &mut envelope.request {
        Request::Color(cmd) => color::bind_envelope(live, cmd, playhead),
        Request::Edit(cmd) => edit::bind_envelope(live, cmd),
        Request::Media(cmd) => media::bind_envelope(live, cmd),
        Request::Picture(cmd) => picture::bind_envelope(live, cmd),
        Request::Sound(cmd) => sound::bind_envelope(live, cmd),
        Request::Timeline(cmd) => timeline::bind_envelope(live, cmd),
        Request::Export(_) | Request::Project(_) | Request::Subtitles(_) | Request::Window(_) => {
            Ok(())
        }
    }
}

pub(in crate::live) fn after_edit_before_diff(
    live: &mut Live,
    request: &Request,
    result: &Result<Response>,
    changed: bool,
) {
    match request {
        Request::Edit(cmd) => edit::after_edit_before_diff(live, cmd, changed),
        Request::Media(cmd) => media::after_edit_before_diff(live, cmd, result, changed),
        _ => {}
    }
}

pub(in crate::live) fn after_edit_after_diff(
    live: &mut Live,
    request: &Request,
    response: &Response,
) -> Option<Option<i64>> {
    match request {
        Request::Edit(cmd) => {
            edit::after_edit_after_diff(live, cmd, response);
            None
        }
        Request::Color(cmd) => {
            color::after_edit_after_diff(live, cmd, response);
            None
        }
        Request::Picture(cmd) => {
            picture::after_edit_after_diff(live, cmd, response);
            None
        }
        Request::Sound(cmd) => {
            sound::after_edit_after_diff(live, cmd, response);
            None
        }
        Request::Project(cmd) => project::playhead_override(cmd, response),
        _ => None,
    }
}

pub(in crate::live) fn after_answered(
    live: &mut Live,
    request: &Request,
    result: &Result<Response>,
) {
    match request {
        Request::Project(cmd) => project::after_answered(live, cmd, result),
        Request::Media(_) => media::after_answered(live, result),
        _ => {}
    }
}

pub(in crate::live) fn summary(
    request: &Request,
    result: &Result<Response>,
    said: String,
) -> String {
    match request {
        Request::Project(cmd) => project::summary(cmd, result, said),
        _ => said,
    }
}

pub(in crate::live) fn tool_notice(
    live: &Live,
    request: &Request,
    response: &Response,
) -> Option<String> {
    match request {
        Request::Edit(cmd) => edit::tool_notice(live, cmd, response),
        Request::Picture(cmd) => picture::tool_notice(cmd, response),
        Request::Media(cmd) => media::tool_notice(cmd, response),
        Request::Project(cmd) => project::tool_notice(cmd, response),
        Request::Timeline(cmd) => timeline::tool_notice(cmd, response),
        _ => None,
    }
}

pub(in crate::live) fn run_projectless(
    envelope: Envelope,
    prefs: &std::sync::Arc<vidcut_settings::preferences::Preferences>,
    caches: &std::sync::Arc<crate::caches::EngineCaches>,
    load_error: Option<&Error>,
    pieces: &mut LocalPieces,
) -> Result<Response> {
    let dry_run = envelope.dry_run;
    let mut r = match &envelope.request {
        Request::Media(_) => media::run_projectless(envelope, pieces),
        Request::Picture(_) => {
            picture::run_projectless(envelope, prefs, caches, load_error, pieces)
        }
        Request::Project(_) => {
            project::run_projectless(envelope, prefs, caches, load_error, pieces)
        }
        Request::Sound(_) => sound::run_projectless(envelope, pieces),
        _ => Err(Error::internal("command is not projectless")),
    }?;
    r.dry_run |= dry_run;
    Ok(r)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::live) fn run_project_task(
    project: &Project,
    path: &Path,
    envelope: &Envelope,
    sheet_id: &SheetId,
    prefs: &std::sync::Arc<vidcut_settings::preferences::Preferences>,
    caches: &std::sync::Arc<crate::caches::EngineCaches>,
    load_error: Option<&Error>,
    hooks: &mut crate::session::Hooks<'_>,
    pieces: &mut LocalPieces,
) -> Result<Response> {
    match &envelope.request {
        Request::Export(_) => export::run_project_task(
            project, path, envelope, sheet_id, prefs, caches, hooks, pieces,
        ),
        Request::Media(_) => media::run_project_task(
            project,
            envelope,
            sheet_id,
            &crate::system::GpuDecoding::of(&prefs.gpu),
            caches,
            pieces,
        ),
        Request::Timeline(_) => {
            timeline::run_project_task(project, path, envelope, prefs, caches, pieces)
        }
        Request::Window(_) => window::run_project_task(
            project, path, envelope, sheet_id, prefs, caches, load_error, pieces,
        ),
        _ => Err(Error::internal("command is not a project task")),
    }
}
