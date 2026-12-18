use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, Request};
use vidcut_edit::ops::{self};
use vidcut_project::model::Project;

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
