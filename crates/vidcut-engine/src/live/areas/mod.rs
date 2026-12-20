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

use std::time::Duration;
use vidcut_base::Result;
use vidcut_commands::{Envelope, Request, Response};

use super::handle::WAIT_LIMIT;
use super::{Job, Live, Step};

pub(in crate::live) enum PreCheck {
    Handled,
    Proceed(Box<Envelope>, Box<Job>, Option<Duration>),
}

pub(crate) fn runs_headless_now(request: &Request) -> bool {
    if request.is_projectless() || request.is_live() {
        return true;
    }
    match request {
        Request::Export(_) => false,
        Request::Window(cmd) => !window::is_frame_render(cmd),
        Request::Media(cmd) => !media::is_storyboard_render(cmd),
        Request::Project(cmd) => !project::is_cache_render(cmd),
        _ => true,
    }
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
    if let Request::Project(cmd) = request {
        project::after_answered(live, cmd, result);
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
