use vidcut_commands::Envelope;

use crate::live::{Job, Live, Step};

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    live.default_step(envelope, job)
}
