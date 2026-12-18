use vidcut_base::error::{Error, Result};
use vidcut_commands::{Answer, ColorCommand, PictureCommand, Request, TrackNames, WindowCommand};
use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use vidcut_base::error::{Error, Result};
use vidcut_commands::{Answer, ColorCommand, Request, TrackNames};
use vidcut_edit::ops::{self};
use vidcut_project::model::Project;

use super::resolve::*;
use super::*;
use vidcut_project::lookup;

}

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
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    if let Some(res) = super::picture::try_query(p, sheet_id, request, playhead) {
        return res.map(|(a, n)| (Answer::Picture(a), n));
    }
    if let Some(res) = super::window::try_query(request) {
        return res.map(|(a, n)| (Answer::Window(a), n));
    }
    let value = (|| -> Result<Value> {
        Ok(match request {
            Request::Color(ColorCommand::GradeCopy { target, node }) => match node {
                Some(n) => {
                    let of = target_of(p, sheet_id, target, playhead)?;
                    lookup::grade::copy(p, sheet_id, &of, *n)?.reply("settings")
                }
                None => {
                    let r = match (&target.clip, target.timeline, target.layer, target.group) {
                        (Some(r), false, None, None) => r,
                        _ => {
                            return Err(Error::usage(
                                "give `node`, or only `clip` to copy the whole clip grade",
                            ));
                        }
                    };
                    let id = resolve_clip(p, sheet_id, r, playhead)?;
                    let mut out = ops::grade::copy_whole(p, sheet_id, id)?.reply("grade");
                    out["clip"] = json!(id);
                    out
                }
            },
            Request::Color(ColorCommand::GradeWindowCopy {
                target,
                node,
                window,
                at,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                json!({ "settings": ops::grade_windows::copy(p, sheet_id, &of, (*node, *window), at)? })
            }
            Request::Color(ColorCommand::GradeGet { target, at }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = at
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                ops::grade::get(p, sheet_id, &of, at)?
            }
            Request::Color(ColorCommand::GalleryGet {}) => {
                let pg = env.load_powergrades()?;
                ops::gallery::get(p, &pg, &env.stills_dir(), &env.powergrades_dir())
            }
            Request::Color(ColorCommand::GalleryExport(vidcut_commands::GalleryExport {
                stills,
                album,
                path,
                format,
                prefix,
                use_labels,
                with_display_lut,
            })) => {
                let pg = env.load_powergrades()?;
                let ids = stills.as_ref().map(|s| s.to_vec()).unwrap_or_default();
                ops::gallery::export_stills(
                    p,
                    &pg,
                    env,
                    ops::gallery::StillExportParams {
                        stills: &ids,
                        album: *album,
                        path,
                        format: *format,
                        prefix: prefix.as_deref(),
                        use_labels: *use_labels,
                        with_display_lut: *with_display_lut,
                    },
                    dry_run,
                )?
            }
            Request::Color(ColorCommand::GalleryAlbumList {}) => {
                let pg = env.load_powergrades()?;
                ops::gallery::albums(p, &pg)
            }
            Request::Color(ColorCommand::ColorGroupGet {}) => ops::color_groups::get(p, sheet_id),
            Request::Color(ColorCommand::GalleryMemoryList {}) => {
                ops::gallery::memories(p, &env.stills_dir())
            }
            live if live.is_live() => {
                return Err(Error::no_instance(format!(
                    "{} controls a running vidcut GUI; open the project with `vidcut -p FILE` \
                 (the CLI forwards to it automatically)",
                    live.method()
                )));
            }
            other => {
                return Err(Error::internal(format!(
                    "{} is not a query",
                    other.method()
                )));
            }
        })
    })()?;
    Ok((Answer::Json(value), TrackNames::default()))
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
