use vidcut_base::error::{Error, Result};
use vidcut_commands::{Answer, Request, TrackNames};
use vidcut_edit::ops;
use vidcut_project::model::{Project, SheetId};

use super::resolve::ctx;
use super::*;

pub(crate) fn query(
    p: &Project,
    history: &Labels,
    request: &Request,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(Answer, TrackNames)> {
    let sheet_id = &p.open_sheet();
    let swapped = ops::layers::swapped(p, sheet_id, request)?;
    let p = swapped.as_ref().unwrap_or(p);
    if let Some(res) = super::export::try_query(p, request) {
        return res
            .map(|(a, n)| (Answer::Export(a), n))
            .map_err(Missing::from);
    }
    if let Some(res) = super::sound::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res
            .map(|(a, n)| (Answer::Sound(a), n))
            .map_err(Missing::from);
    }
    if let Some(res) = super::subtitles::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res
            .map(|(a, n)| (Answer::Subtitles(a), n))
            .map_err(Missing::from);
    }
    if let Some(res) =
        super::media_cmd::try_query(p, sheet_id, request, env, calc, playhead, dry_run)
    {
        return res.map(|(a, n)| (Answer::Media(a), n));
    }
    if let Some(res) = super::project::try_query(p, sheet_id, history, request, env) {
        return res
            .map(|(a, n)| (Answer::Project(a), n))
            .map_err(Missing::from);
    }
    if let Some(res) =
        super::timeline::try_query(p, sheet_id, request, env, calc.settings, playhead, dry_run)
    {
        return res
            .map(|(a, n)| (Answer::Timeline(a), n))
            .map_err(Missing::from);
    }
    if let Some(res) = super::edit_cmd::try_query(p, request, playhead) {
        return res
            .map(|(a, n)| (Answer::Edit(a), n))
            .map_err(Missing::from);
    }
    if let Some(res) = super::picture::try_query(p, sheet_id, request, playhead) {
        return res
            .map(|(a, n)| (Answer::Picture(a), n))
            .map_err(Missing::from);
    }
    if let Some(res) =
        super::color::try_query(p, sheet_id, request, env, calc.settings, playhead, dry_run)
    {
        return res
            .map(|a| (Answer::Color(a), TrackNames::default()))
            .map_err(Missing::from);
    }
    if let Some(res) = super::window::try_query(request) {
        return res
            .map(|(a, n)| (Answer::Window(a), n))
            .map_err(Missing::from);
    }
    if request.is_live() {
        return Err(Error::no_instance(format!(
            "{} controls a running vidcut GUI; open the project with `vidcut -p FILE` \
             (the CLI forwards to it automatically)",
            request.method()
        ))
        .into());
    }
    Err(Error::internal(format!("{} is not a query", request.method())).into())
}

pub(super) fn measured_range(
    p: &Project,
    sheet_id: &SheetId,
    playhead: Option<i64>,
    range: Option<&vidcut_project::time::RangeSpec>,
) -> Result<(i64, i64)> {
    let (a, b) = match range {
        Some(r) => ctx(p, sheet_id, playhead).range(r)?,
        None => match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
            (Some(a), Some(b)) => (a, b),
            _ => (0, p.end(sheet_id)),
        },
    };
    if b <= a {
        return Err(Error::invalid("nothing to measure: the range is empty"));
    }
    Ok((a, b))
}
