use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, PictureCommand, Request};
use vidcut_edit::ops::{self};
use vidcut_project::model::{Project, Title};

use super::resolve::*;
use super::*;
use vidcut_project::lookup;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    _pg: &mut vidcut_project::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    _dry_run: bool,
) -> Option<Result<Value>> {
    let mut matched = true;
    let out = (|| -> Result<Value> {
        Ok(match request {
            Request::Edit(EditCommand::InsertAdd(vidcut_commands::InsertAdd {
                track,
                effect,
                plugin,
                format,
                name,
                at,
            })) => {
                if *effect == vidcut_project::model::InsertEffect::Plugin {
                    let query = plugin
                        .as_deref()
                        .ok_or_else(|| Error::usage("give `plugin` with `effect: plugin`"))?;
                    let catalog = env.audio_plugins();
                    let resolved =
                        ops::plugins::resolve(&catalog, query, *format, name.as_deref())?;
                    let strip = resolve_bus_or_track(p, sheet_id, track)?;
                    ops::inserts::add_plugin(p, sheet_id, strip, resolved, *at)?;
                } else {
                    let strip = resolve_bus_or_track(p, sheet_id, track)?;
                    ops::inserts::add(p, sheet_id, strip, *effect, *at)?;
                }
                Value::Null
            }
            Request::Edit(EditCommand::InsertSet(vidcut_commands::InsertSet {
                track,
                insert,
                on,
                effect,
                noise_reduction,
                reverb,
                plugin,
            })) => {
                let change = ops::inserts::InsertChange {
                    on: *on,
                    effect: *effect,
                    noise_reduction: noise_reduction.clone(),
                    reverb: reverb.clone(),
                    plugin: plugin.as_deref().cloned(),
                };
                let catalog = if *effect == Some(vidcut_project::model::InsertEffect::Plugin) {
                    env.audio_plugins()
                } else {
                    vidcut_project::plugins::PluginCatalog::default()
                };
                let strip = resolve_bus_or_track(p, sheet_id, track)?;
                ops::inserts::set(p, sheet_id, strip, *insert, &change, &catalog)?;
                Value::Null
            }
            Request::Edit(EditCommand::InsertRemove { track, insert }) => {
                let strip = resolve_bus_or_track(p, sheet_id, track)?;
                ops::inserts::remove(p, sheet_id, strip, *insert)?;
                Value::Null
            }
            Request::Edit(EditCommand::InsertMove(vidcut_commands::InsertMove {
                track,
                insert,
                to_track,
                to,
                copy,
            })) => {
                let strip = resolve_bus_or_track(p, sheet_id, track)?;
                let dest = to_track
                    .as_ref()
                    .map(|t| resolve_bus_or_track(p, sheet_id, t))
                    .transpose()?;
                ops::inserts::moved(p, sheet_id, strip, *insert, (dest, *to), *copy)?;
                Value::Null
            }
            Request::Picture(PictureCommand::TitlesAdd(vidcut_commands::TitlesAdd {
                text,
                kind,
                align,
                anchor,
                style,
                position,
                zoom,
                rotation,
                opacity,
                look,
                at,
                duration,
                track,
                gap,
            })) => {
                let start = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                let frames = match duration {
                    Some(d) => length(p, sheet_id, d)?,
                    None => lookup::titles::default_length(p),
                };
                let look = look
                    .as_deref()
                    .map(|l| {
                        vidcut_edit::ops::looks::title_look(
                            env.looks(vidcut_settings::looks::LookKind::Titles),
                            l,
                        )
                    })
                    .transpose()?;
                let base = match &look {
                    Some(l) => l.on(text),
                    None => Title::new(text.clone()),
                };
                let faded = opacity.or_else(|| look.and_then(|l| l.opacity));
                let title = ops::titles::changed(
                    &base,
                    &ops::titles::TitleChange {
                        text: None,
                        kind: *kind,
                        align: *align,
                        anchor: *anchor,
                        style: style.clone(),
                        position: position.map(Some),
                        zoom: zoom
                            .as_ref()
                            .map(|z| ops::picture::zoom(&z.to_vec(), "title"))
                            .transpose()?,
                        zoom_link: None,
                        rotation: *rotation,
                        look: None,
                        line: None,
                    },
                );
                let slot = track
                    .as_ref()
                    .map(|t| resolve_track_slot(p, sheet_id, t))
                    .transpose()?;
                let (id, track) =
                    ops::titles::add(p, sheet_id, slot, start, frames, &title, faded, *gap)?;
                json!({ "clip": id, "track": track })
            }
            Request::Picture(PictureCommand::TitlesSet { clip, at, change }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let change = ops::titles::TitleChange {
                    text: change.text.clone(),
                    kind: change.kind,
                    align: change.align,
                    anchor: change.anchor,
                    style: change.style.clone(),
                    position: change
                        .position
                        .as_deref()
                        .map(ops::titles::position)
                        .transpose()?,
                    zoom: change
                        .zoom
                        .as_ref()
                        .map(|z| ops::picture::zoom(&z.to_vec(), "title"))
                        .transpose()?,
                    zoom_link: change.zoom_link,
                    rotation: change.rotation,
                    look: change
                        .look
                        .as_deref()
                        .map(|l| {
                            vidcut_edit::ops::looks::title_look(
                                env.looks(vidcut_settings::looks::LookKind::Titles),
                                l,
                            )
                        })
                        .transpose()?,
                    line: change.line,
                };
                ops::titles::set(p, sheet_id, id, &change, at)?;
                Value::Null
            }
            Request::Picture(PictureCommand::GeneratorsAdd(vidcut_commands::GeneratorsAdd {
                kind,
                settings,
                at,
                duration,
                track,
                gap,
            })) => {
                let start = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                let frames = match duration {
                    Some(d) => length(p, sheet_id, d)?,
                    None => lookup::titles::default_length(p),
                };
                let made = ops::generators::made(*kind, settings)?;
                let slot = track
                    .as_ref()
                    .map(|t| resolve_track_slot(p, sheet_id, t))
                    .transpose()?;
                let (id, track) =
                    ops::generators::add(p, sheet_id, slot, start, frames, made, *gap)?;
                json!({ "clip": id, "track": track })
            }
            Request::Picture(PictureCommand::GeneratorsSet { clip, settings, at }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                ops::generators::set(p, sheet_id, id, settings, at)?;
                Value::Null
            }
            Request::Edit(EditCommand::AdjustmentAdd {
                at,
                duration,
                track,
                gap,
            }) => {
                let start = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                let frames = match duration {
                    Some(d) => length(p, sheet_id, d)?,
                    None => lookup::titles::default_length(p),
                };
                let slot = track
                    .as_ref()
                    .map(|t| resolve_track_slot(p, sheet_id, t))
                    .transpose()?;
                let (id, track) =
                    ops::titles::add_adjustment(p, sheet_id, slot, start, frames, *gap)?;
                json!({ "clip": id, "track": track })
            }
            _ => {
                matched = false;
                Value::Null
            }
        })
    })();
    matched.then_some(out)
}
