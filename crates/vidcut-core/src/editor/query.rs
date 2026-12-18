use vidcut_base::error::{Error, Result};
use vidcut_commands::{Answer, Request, TrackNames};
use vidcut_edit::ops;
use vidcut_project::model::Project;

use super::*;

pub(crate) fn query(
    p: &Project,
    history: &Labels,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Result<(Answer, TrackNames)> {
    let sheet_id = &p.open_sheet();
    let swapped = ops::layers::swapped(p, sheet_id, request)?;
    let p = swapped.as_ref().unwrap_or(p);
    if let Some(res) = super::export::try_query(p, request) {
        return res.map(|(a, n)| (Answer::Export(a), n));
    }
    if let Some(res) = super::sound::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Sound(a), n));
    }
    if let Some(res) = super::subtitles::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Subtitles(a), n));
    }
    if let Some(res) = super::media_cmd::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Media(a), n));
    }
    if let Some(res) = super::project::try_query(p, sheet_id, history, request, env) {
        return res.map(|(a, n)| (Answer::Project(a), n));
    }
    if let Some(res) = super::timeline::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Timeline(a), n));
    }
    if let Some(res) = super::edit_cmd::try_query(p, request, playhead) {
        return res.map(|(a, n)| (Answer::Edit(a), n));
    }
    if let Some(res) = super::picture::try_query(p, sheet_id, request, playhead) {
        return res.map(|(a, n)| (Answer::Picture(a), n));
    }
    if let Some(res) = super::color::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    if let Some(res) = super::window::try_query(request) {
        return res.map(|(a, n)| (Answer::Window(a), n));
    }
    Err(Error::internal(format!(
        "{} is not a query",
        request.method()
    )))
}
