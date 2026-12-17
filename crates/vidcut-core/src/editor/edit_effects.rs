use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{OneOrMany, PictureCommand, Request};
use vidcut_edit::ops::{self};
use vidcut_project::model::Project;

use super::looks::*;
use super::resolve::*;
use super::*;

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
            Request::Picture(PictureCommand::EffectsAdd { clips, kind }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::effect::add(p, sheet_id, &ids, *kind)?
            }
            Request::Picture(PictureCommand::EffectsSet {
                clip,
                effect,
                at,
                change,
            }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                let mask = change
                    .mask
                    .as_ref()
                    .map(|o| {
                        o.as_deref()
                            .map(|m| resolve_mask_set(p, sheet_id, m, playhead))
                            .transpose()
                    })
                    .transpose()?;
                let timeline = vidcut_plan::render::timeline_colors(p, sheet_id);
                ops::effect::set(
                    p,
                    sheet_id,
                    id,
                    *effect,
                    change,
                    mask.as_ref(),
                    at,
                    timeline,
                )?;
                Value::Null
            }
            Request::Picture(PictureCommand::EffectsKey {
                clip,
                effect,
                at,
                ease,
            }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let at = resolve(p, sheet_id, at, playhead)?;
                ops::effect::key(p, sheet_id, id, *effect, at, *ease)?
            }
            Request::Picture(PictureCommand::EffectsReset { clip, effect }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::effect::reset(p, sheet_id, id, *effect)?;
                Value::Null
            }
            Request::Picture(PictureCommand::EffectsRemove { clip, effect }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::effect::remove(p, sheet_id, id, *effect)?;
                Value::Null
            }
            Request::Picture(PictureCommand::EffectsMove { clip, effect, to }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::effect::shift(p, sheet_id, id, *effect, *to)?;
                Value::Null
            }
            Request::Picture(PictureCommand::PluginsAdd(vidcut_commands::PluginsAdd {
                clips,
                plugin,
                format,
                name,
                at,
            })) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let catalog = env.audio_plugins();
                let resolved = ops::plugins::resolve(&catalog, plugin, *format, name.as_deref())?;
                ops::plugins::add(p, sheet_id, &ids, &resolved, *at)?
            }
            Request::Picture(PictureCommand::PluginsSet {
                clip,
                plugin,
                change,
            }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::plugins::set(p, sheet_id, id, *plugin, change)?;
                Value::Null
            }
            Request::Picture(PictureCommand::PluginsReset { clip, plugin }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::plugins::reset(p, sheet_id, id, *plugin)?;
                Value::Null
            }
            Request::Picture(PictureCommand::PluginsRemove { clip, plugin }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::plugins::remove(p, sheet_id, id, *plugin)?;
                Value::Null
            }
            Request::Picture(PictureCommand::PluginsMove { clip, plugin, to }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::plugins::shift(p, sheet_id, id, *plugin, *to)?;
                Value::Null
            }
            Request::Picture(PictureCommand::CompAdd { clip, tool, after }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::comp::add(p, sheet_id, id, *tool, after.as_deref())?
            }
            Request::Picture(PictureCommand::CompSet {
                clip,
                node,
                frame,
                change,
            }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let frame = comp_frame(p, sheet_id, id, *frame, playhead);
                let timeline = vidcut_plan::render::timeline_colors(p, sheet_id);
                ops::comp::set(p, sheet_id, id, node, change, frame, timeline)?;
                Value::Null
            }
            Request::Picture(PictureCommand::CompConnect {
                clip,
                node,
                input,
                from,
            }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::comp::connect(p, sheet_id, id, node, *input, from.as_deref())?;
                Value::Null
            }
            Request::Picture(PictureCommand::CompRename { clip, node, to }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::comp::rename(p, sheet_id, id, node, to)?
            }
            Request::Picture(PictureCommand::CompRemove { clip, node }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::comp::remove(p, sheet_id, id, node)?;
                Value::Null
            }
            Request::Picture(PictureCommand::CompPaste(vidcut_commands::CompPaste {
                clip,
                node,
                from,
                after,
                place,
                replace,
                copy,
            })) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let to = match (after.as_deref(), place, replace.as_deref()) {
                    (Some(a), None, None) => ops::comp::Landing::After(a),
                    (None, Some(at), None) => ops::comp::Landing::At(*at),
                    (None, None, Some(r)) => ops::comp::Landing::Over(r),
                    (None, None, None) => ops::comp::Landing::Apart,
                    _ => {
                        return Err(Error::usage(
                            "comp.paste takes one of `after`, `place` and `replace`",
                        ));
                    }
                };
                let pasted = match (copy.as_slice(), node) {
                    ([_, ..], None) if from.is_none() => copy.clone(),
                    ([], Some(name)) => {
                        let source = match from {
                            Some(f) => resolve_clip(p, sheet_id, f, playhead)?,
                            None => id,
                        };
                        vec![ops::comp::copied(p, sheet_id, source, name)?]
                    }
                    _ => {
                        return Err(Error::usage(
                            "comp.paste takes a `node`, with `from` or without, or a `copy`",
                        ));
                    }
                };
                ops::comp::paste(p, sheet_id, id, pasted, to)?
            }
            Request::Picture(PictureCommand::CompKey(vidcut_commands::CompKey {
                clip,
                node,
                element,
                modifier,
                pattern,
                frame,
                value,
                ease,
            })) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let frame = comp_frame(p, sheet_id, id, *frame, playhead)
                    .ok_or_else(|| Error::usage("comp.key needs `frame`, or a playhead"))?;
                let part = match (modifier, element, pattern) {
                    (Some(_), _, Some(_)) | (_, Some(_), Some(_)) => {
                        return Err(Error::usage(
                            "comp.key cannot combine `pattern` with `element` or `modifier`",
                        ));
                    }
                    (Some(m), Some(e), None) => ops::comp::KeyPart::ModifierElement(*m, *e),
                    (Some(m), None, None) => ops::comp::KeyPart::Modifier(*m),
                    (None, Some(e), None) => ops::comp::KeyPart::Element(*e),
                    (None, None, Some(k)) => ops::comp::KeyPart::Pattern(*k),
                    (None, None, None) => ops::comp::KeyPart::Node,
                };
                ops::comp::key(p, sheet_id, id, (node, part), frame, (*value, *ease))?
            }
            Request::Picture(PictureCommand::CompReset { clip, node }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::comp::reset(p, sheet_id, id, node)?;
                Value::Null
            }
            Request::Picture(PictureCommand::CompLoop {
                clip,
                on,
                ping_pong,
            }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::comp::looping(p, sheet_id, id, *on, *ping_pong)?;
                Value::Null
            }
            Request::Picture(PictureCommand::MotionAdd {
                clip,
                node,
                name,
                samples,
            }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::motion::add(p, sheet_id, id, node, name.as_deref(), samples)?
            }
            Request::Picture(PictureCommand::MotionSet(vidcut_commands::MotionSet {
                clip,
                node,
                pattern,
                samples,
                clear,
                remove,
                bends,
            })) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let change = ops::motion::PathChange {
                    samples: samples.as_deref(),
                    clear: *clear,
                    remove: remove.as_deref(),
                    bends: bends.as_deref(),
                };
                ops::motion::set(p, sheet_id, id, (node, pattern.unwrap_or(1)), change)?;
                Value::Null
            }
            Request::Picture(PictureCommand::MotionRemove {
                clip,
                node,
                patterns,
            }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let patterns = patterns.as_ref().map(OneOrMany::to_vec);
                ops::motion::remove(p, sheet_id, id, node, patterns.as_deref())?;
                Value::Null
            }
            Request::Picture(PictureCommand::MotionFind(vidcut_commands::MotionFind {
                node,
                download,
                ..
            })) => {
                let f = find_plan(p, sheet_id, request, playhead)?;
                let found = env.subjects(&f.media, f.subject, f.look, *download)?;
                let tracks = vidcut_project::motion::joined(
                    &found,
                    f.media.origin(),
                    f.rate,
                    f.frames,
                    &f.rules,
                );
                let mut out = ops::motion::found(p, sheet_id, f.id, (f.subject, node), tracks)?;
                out["subject"] = json!(f.subject);
                out
            }
            Request::Picture(PictureCommand::MotionTrack(vidcut_commands::MotionTrack {
                clip,
                node,
                pattern,
                frame,
                way,
                length,
                download,
            })) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let k = pattern.unwrap_or(1);
                let on = (node.as_str(), k, *frame);
                let (media, start, plan, follow) =
                    track_start(p, sheet_id, id, on, playhead, (*way, *length))?;
                let found = env.tracked(&media, &plan, follow.clone(), *download)?;
                let (samples, score) =
                    vidcut_project::motion::followed(&found, start.base, &start.own, start.bounds);
                let ends = (start.frames.0 - start.base, start.frames.1 - start.base);
                let stop = |on: bool, reached: bool, edge: bool| match (on, reached, edge) {
                    (false, _, _) => "off",
                    (true, true, true) => "clip",
                    (true, true, false) => "length",
                    (true, false, _) => "stopped",
                };
                let stops = (
                    stop(
                        way.backward(),
                        found.first <= follow.frames.0,
                        follow.frames.0 <= ends.0,
                    ),
                    stop(
                        way.forward(),
                        found.end() >= follow.frames.1,
                        follow.frames.1 >= ends.1,
                    ),
                );
                let begun = (start.frame, start.select);
                let mut out = ops::motion::tracked(p, sheet_id, id, (node, k), samples, begun)?;
                out["clip"] = json!(id);
                out["score"] = json!(score);
                out["backward"] = json!(stops.0);
                out["forward"] = json!(stops.1);
                out
            }
            _ => {
                matched = false;
                Value::Null
            }
        })
    })();
    matched.then_some(out)
}
