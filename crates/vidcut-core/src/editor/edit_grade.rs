use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{ColorCommand, MediaCommand, PictureCommand, Request};
use vidcut_edit::ops::{self};
use vidcut_project::model::{Copied, Project};

use super::looks::*;
use super::masks::*;
use super::media::*;
use super::resolve::*;
use super::*;
use vidcut_project::lookup;
use vidcut_project::lookup::grade::GradeOf;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut vidcut_project::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let mut matched = true;
    let out = (|| -> Result<Value> {
        Ok(match request {
            Request::Picture(PictureCommand::PictureSet { clips, at, change }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let follow = resolve_follow_opt(p, sheet_id, &change.follow, playhead)?;
                let change = ops::picture::PictureChange {
                    dynamic_zoom: change.dynamic_zoom,
                    stabilization: change.stabilization,
                    position: change
                        .position
                        .as_deref()
                        .map(|at| ops::picture::point("position", at))
                        .transpose()?,
                    zoom: change
                        .zoom
                        .as_ref()
                        .map(|z| ops::picture::zoom(&z.to_vec(), "picture"))
                        .transpose()?,
                    zoom_link: change.zoom_link,
                    rotation: change.rotation,
                    anchor: change
                        .anchor
                        .as_deref()
                        .map(|at| ops::picture::point("anchor", at))
                        .transpose()?,
                    pitch: change.pitch,
                    yaw: change.yaw,
                    flip_horizontal: change.flip_horizontal,
                    flip_vertical: change.flip_vertical,
                    transform_off: change.transform_off,
                    crop: [
                        change.crop_left,
                        change.crop_right,
                        change.crop_top,
                        change.crop_bottom,
                    ],
                    crop_off: change.crop_off,
                    crop_softness: change.crop_softness,
                    distortion: change.distortion,
                    lens_correction_off: change.lens_correction_off,
                    composite_mode: change.composite_mode,
                    opacity: change.opacity,
                    scaling: change.scaling,
                    resize_filter: change.resize_filter,
                    follow,
                };
                ops::picture::set(p, sheet_id, &ids, &change, at)?;
                Value::Null
            }
            Request::Picture(PictureCommand::PictureClear { clips, tool }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::picture::clear(p, sheet_id, &ids, *tool)?;
                Value::Null
            }
            Request::Picture(PictureCommand::PictureStabilize(_)) => {
                let s = stabilize_plan(p, sheet_id, request, playhead)?;
                let shake = env.shake(&s.media, &s.plan, s.look)?;
                let made =
                    vidcut_project::stabilize::steadied(&shake, &s.stabilization.values, s.shot);
                ops::picture::stabilized(p, sheet_id, s.id, s.stabilization, made)?
            }
            Request::Picture(PictureCommand::PictureReframe(_)) => {
                let mut done = Vec::new();
                for r in reframe_plans(p, sheet_id, request, playhead)? {
                    let moved = reframe_move(env, &r)?;
                    done.push(ops::picture::reframed(p, sheet_id, r.id, moved)?);
                }
                json!({ "clips": done })
            }
            Request::Picture(PictureCommand::PictureAnalyzeLens { .. }) => {
                let mut done = Vec::new();
                for plan in lens_plans(p, sheet_id, request, playhead)? {
                    let d = env.lens_distortion(&plan.media, &plan.plan, plan.frame)?;
                    done.push(ops::picture::lens_analyzed(
                        p, sheet_id, plan.id, d, plan.at,
                    )?);
                }
                json!({ "clips": done })
            }
            Request::Media(MediaCommand::RawSet { clips, raw }) => {
                let ids = raw_targets(p, sheet_id, clips.as_ref(), playhead)?;
                for id in &ids {
                    raw_set_clip(p, sheet_id, *id, raw)?;
                }
                Value::Null
            }
            Request::Media(MediaCommand::RawReset { clips }) => {
                let ids = raw_targets(p, sheet_id, clips.as_ref(), playhead)?;
                for id in &ids {
                    raw_reset_clip(p, sheet_id, *id)?;
                }
                Value::Null
            }
            Request::Media(MediaCommand::RawSidecar { clip, action }) => {
                let id = raw_target(p, sheet_id, clip.as_ref(), playhead)?;
                raw_sidecar(p, sheet_id, id, *action, env, dry_run)?
            }
            Request::Color(ColorCommand::GradeSet(vidcut_commands::GradeSet {
                target,
                node,
                at,
                node_change,
                change,
            })) => {
                let (sheet, of) = targets_of(p, sheet_id, target, playhead)?;
                let sheet_id = &sheet;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                ops::grade::set(
                    p,
                    sheet_id,
                    &of,
                    node.unwrap_or(1),
                    (change, node_change),
                    at,
                )?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeClear(vidcut_commands::GradeClear {
                target,
                node,
                keep_nodes,
                all_layers,
                palette,
                auto_color,
                at,
            })) => {
                if *palette == Some(vidcut_commands::GradePalette::Tracker) {
                    return Err(Error::usage(
                        "the `tracker` palette has no values to clear: grade.window.track.clear takes off a track",
                    ));
                }
                let extra = target.timeline
                    || target.layer.is_some()
                    || target.group.is_some()
                    || *keep_nodes
                    || *all_layers
                    || *auto_color;
                if *palette == Some(vidcut_commands::GradePalette::Sizing) {
                    if extra || node.is_some() {
                        return Err(Error::usage(
                            "the `sizing` palette takes only `clips` and `at`",
                        ));
                    }
                    let (sheet, of) =
                        grades_of(p, sheet_id, &target.clips, (false, None, None), playhead)?;
                    let sheet_id = &sheet;
                    let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                    for one in &of {
                        if let lookup::grade::GradeOf::Clip(id, _) = one {
                            ops::input_sizing::reset(p, sheet_id, *id, at)?;
                        }
                    }
                    return Ok(Value::Null);
                }
                if *palette == Some(vidcut_commands::GradePalette::CameraRaw) {
                    if extra || node.is_some() {
                        return Err(Error::usage("the `camera_raw` palette takes only `clips`"));
                    }
                    let ids = raw_targets(p, sheet_id, target.clips.as_ref(), playhead)?;
                    for id in &ids {
                        raw_reset_clip(p, sheet_id, *id)?;
                    }
                    return Ok(Value::Null);
                }
                if *all_layers {
                    let others = target.timeline || node.is_some() || *keep_nodes || *auto_color;
                    if others || target.layer.is_some() || target.group.is_some() {
                        return Err(Error::usage(
                            "`all_layers` goes alone: not with `timeline`, `group`, `node`, `keep_nodes`, `layer` or `auto_color`",
                        ));
                    }
                    let (sheet, of) =
                        grades_of(p, sheet_id, &target.clips, (false, None, None), playhead)?;
                    let sheet_id = &sheet;
                    ops::grade::clear_layers(p, sheet_id, &of)?;
                    return Ok(Value::Null);
                }
                let (sheet, of) = targets_of(p, sheet_id, target, playhead)?;
                let sheet_id = &sheet;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                match auto_color {
                    true => {
                        ops::grade::auto_color_removed(p, sheet_id, &of, (*node, *palette), at)?
                    }
                    false => {
                        ops::grade::clear(p, sheet_id, &of, (*node, *keep_nodes, *palette), at)?
                    }
                }
                Value::Null
            }
            Request::Color(ColorCommand::GradePrinter(vidcut_commands::GradePrinter {
                target,
                node,
                at,
                color,
                points,
            })) => {
                let (sheet, of) = targets_of(p, sheet_id, target, playhead)?;
                let sheet_id = &sheet;
                let lights = env.printer_lights();
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let n = (node.unwrap_or(1), at);
                ops::grade::printer(p, sheet_id, &of, n, (*color, *points), &lights)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeAutoColor {
                target,
                node,
                at,
                tool,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let n = node.unwrap_or(1);
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let legacy = !*tool && env.printer_lights().use_legacy_auto_color;
                let plan = auto_color_plan(p, sheet_id, &of, (n, legacy), at)?;
                ops::grade::auto_color(
                    p,
                    sheet_id,
                    &of,
                    (n, at),
                    env.auto_balance(&plan, legacy)?,
                )?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeQualifierPick(
                vidcut_commands::GradeQualifierPick {
                    target,
                    node,
                    at,
                    place,
                    places,
                    op,
                },
            )) => {
                let mut pts = Vec::new();
                if let Some(p0) = place {
                    pts.push(*p0);
                }
                pts.extend_from_slice(places);
                if pts.is_empty() {
                    return Err(Error::usage("give `place` or `places`"));
                }
                if !pts
                    .iter()
                    .all(|pt| pt.iter().all(|v| (0.0..=1.0).contains(v)))
                {
                    return Err(Error::usage("`place` is from 0 to 1 across and down"));
                }
                let of = target_of(p, sheet_id, target, playhead)?;
                let n = node.unwrap_or(1);
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let plan = pick_plan(p, sheet_id, &of, n, at)?;
                let colors = env.picked_colors(&plan, &pts)?;
                ops::grade::qualifier_pick(p, sheet_id, &of, (n, at), *op, pts, &colors)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeAdd(vidcut_commands::GradeNodeAdd {
                target,
                add,
                node,
                place,
                window,
                matte,
                effect,
            })) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let matte = (*matte)
                    .map(|m| ops::grade_mattes::node_of(p, sheet_id, &of, m))
                    .transpose()?;
                ops::grade::add(
                    p,
                    sheet_id,
                    &of,
                    *add,
                    (*node, *place),
                    (*window, matte, *effect),
                )?
            }
            Request::Color(ColorCommand::GradeEffectAdd { target, node, kind }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::effect_add(p, sheet_id, &of, node.unwrap_or(1), *kind)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeEffectSet {
                target,
                node,
                at,
                change,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let timeline = vidcut_plan::render::timeline_colors(p, sheet_id);
                ops::grade::effect_set(p, sheet_id, &of, node.unwrap_or(1), change, at, timeline)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeEffectKey {
                target,
                node,
                at,
                ease,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = resolve(p, sheet_id, at, playhead)?;
                ops::grade::effect_key(p, sheet_id, &of, node.unwrap_or(1), at, *ease)?
            }
            Request::Color(ColorCommand::GradeEffectReset { target, node }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::effect_reset(p, sheet_id, &of, node.unwrap_or(1))?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeEffectRemove { target, node }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::effect_remove(p, sheet_id, &of, node.unwrap_or(1))?;
                Value::Null
            }
            Request::Color(ColorCommand::GalleryGrab {
                at,
                album,
                memory,
                grade,
            }) => {
                use ops::gallery::Holder;
                let t = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?.ok_or_else(|| {
                    Error::usage("gallery.grab needs `at` (--at): there is no playhead")
                })?;
                let sheet_id = &need_timeline(p, sheet_id)?;
                ops::gallery::open_timeline(p)?;
                let (to, to_pg) = match (album, memory) {
                    (Some(_), Some(_)) => {
                        return Err(Error::usage("give `album` or `memory`, not both"));
                    }
                    (_, Some(m)) => (Holder::Memory(ops::gallery::memory_slot(*m)?), false),
                    (a, None) => {
                        let (id, is_pg) = ops::gallery::album_of(p, pg, *a)?;
                        (Holder::Album(id), is_pg)
                    }
                };
                let clip = ops::gallery::graded_clip(p, sheet_id, t)?;
                if grade.group().is_some() {
                    lookup::color_groups::of_clip(p, sheet_id, clip)?;
                }
                let plan = still_plan(p, sheet_id, t)?;
                let picture = env.still(&plan, dry_run)?;
                if to_pg && !dry_run {
                    env.copy_still(&env.stills_dir(), &env.powergrades_dir(), &picture)?;
                }
                ops::gallery::grab(p, sheet_id, pg, (clip, t, *grade), (to, picture))?
            }
            Request::Color(ColorCommand::GalleryLabel { still, label }) => {
                ops::gallery::label(p, pg, *still, label)?;
                Value::Null
            }
            Request::Color(ColorCommand::GalleryMemoryCopy { still, memory }) => {
                if let Some(pic) = ops::gallery::copy_to_memory(p, pg, *still, *memory)?
                    && !dry_run
                {
                    env.copy_still(&env.powergrades_dir(), &env.stills_dir(), &pic)?;
                }
                Value::Null
            }
            Request::Color(ColorCommand::GalleryMemoryToStill { memory, album }) => {
                let (out, copy_pic) =
                    ops::gallery::copy_from_memory(p, sheet_id, pg, *memory, *album)?;
                if let Some(pic) = copy_pic
                    && !dry_run
                {
                    env.copy_still(&env.stills_dir(), &env.powergrades_dir(), &pic)?;
                }
                out
            }
            Request::Color(ColorCommand::GalleryMemoryClear { memory }) => {
                ops::gallery::clear_memory(p, *memory)?;
                Value::Null
            }
            Request::Color(ColorCommand::GalleryMemoryLoad {
                memory,
                clips,
                layer,
                grade,
            }) => {
                let timeline = matches!(grade, vidcut_project::grade::GradeLevel::Timeline);
                let layer = layer_of(timeline, *layer)?;
                let ids = gallery_targets(p, sheet_id, clips.as_ref(), *grade, (None, playhead))?;
                ops::gallery::load_memory(p, sheet_id, *memory, (*grade, layer), &ids)?;
                Value::Null
            }
            Request::Color(ColorCommand::GalleryMemoryApply(
                vidcut_commands::GalleryMemoryApply {
                    memory,
                    clips,
                    grade,
                    layer,
                    keyframes,
                    at,
                },
            )) => {
                let (keys, at) = gallery_keys(p, sheet_id, *keyframes, at.as_ref(), playhead)?;
                let ids = gallery_targets(p, sheet_id, clips.as_ref(), *grade, (at, playhead))?;
                ops::gallery::apply_memory(
                    p,
                    sheet_id,
                    *memory,
                    (*grade, &ids, *layer),
                    (keys, at),
                )?;
                Value::Null
            }
            Request::Color(ColorCommand::GalleryRemove { stills }) => {
                ops::gallery::remove(p, pg, &stills.to_vec())?;
                Value::Null
            }
            Request::Color(ColorCommand::GalleryMove { stills, album }) => {
                let (copied, moved) = ops::gallery::move_stills(p, pg, &stills.to_vec(), *album)?;
                if !dry_run {
                    let (sd, pd) = (env.stills_dir(), env.powergrades_dir());
                    for (to_pg, pic) in copied {
                        match to_pg {
                            true => env.copy_still(&sd, &pd, &pic)?,
                            false => env.copy_still(&pd, &sd, &pic)?,
                        }
                    }
                }
                json!({ "moved": moved })
            }
            Request::Color(ColorCommand::GalleryAlbumAdd { name, kind }) => {
                json!({ "album": ops::gallery::add_album(p, pg, *kind, name.as_deref())? })
            }
            Request::Color(ColorCommand::GalleryAlbumRename { album, name }) => {
                ops::gallery::rename_album(p, pg, *album, name)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupAdd { clips, name }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                json!({ "group": ops::color_groups::add(p, sheet_id, &ids, name.as_deref())? })
            }
            Request::Color(ColorCommand::ColorGroupAssign { group, clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::color_groups::assign(p, sheet_id, *group, &ids)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupUnassign { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::color_groups::unassign(p, sheet_id, &ids)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupRename { group, name }) => {
                ops::color_groups::rename(p, *group, name)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupRemove { group }) => {
                ops::color_groups::remove(p, *group)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupCollapse { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::color_groups::collapse(p, sheet_id, &ids)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupVersionAdd { group, name }) => {
                ops::group_versions::add(p, *group, name.as_deref())?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupVersionLoad { group, version }) => {
                ops::group_versions::load(p, *group, *version)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupVersionRename {
                group,
                version,
                name,
            }) => {
                ops::group_versions::rename(p, *group, *version, name)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupVersionRemove { group, version }) => {
                ops::group_versions::remove(p, *group, *version)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupVersionNext { group }) => {
                ops::group_versions::step(p, *group, true)?;
                Value::Null
            }
            Request::Color(ColorCommand::ColorGroupVersionPrevious { group }) => {
                ops::group_versions::step(p, *group, false)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionAdd {
                clips,
                name,
                kind,
                first_mark_only,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::grade_versions::add(
                    p,
                    sheet_id,
                    &ids,
                    name.as_deref(),
                    *kind,
                    *first_mark_only,
                )?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionNext { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::grade_versions::step(p, sheet_id, &ids, true)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionPrevious { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::grade_versions::step(p, sheet_id, &ids, false)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionLoad {
                clips,
                version,
                kind,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::grade_versions::load(p, sheet_id, &ids, *version, *kind)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionRename {
                clips,
                version,
                name,
                kind,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::grade_versions::rename(p, sheet_id, &ids, *version, name, *kind)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionRemove {
                clips,
                version,
                kind,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::grade_versions::remove(p, sheet_id, &ids, *version, *kind)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionSet(vidcut_commands::GradeVersionSet {
                clips,
                version,
                kind,
                render_disabled,
                flat_pass,
            })) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let flags = (*render_disabled, *flat_pass);
                ops::grade_versions::flag(p, sheet_id, &ids, (*version, *kind), flags)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionRemoveUnused { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::grade_versions::remove_unused(p, sheet_id, &ids)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionToLocal { clips, version }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::grade_versions::to_local(p, sheet_id, &ids, *version)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionUse { kind }) => {
                ops::grade_versions::use_kind(p, sheet_id, *kind)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeVersionCopy { to }) => {
                ops::grade_versions::copy_all(p, sheet_id, *to)?;
                Value::Null
            }
            Request::Color(ColorCommand::GalleryAlbumRemove { album }) => {
                ops::gallery::remove_album(p, pg, *album)?;
                Value::Null
            }
            Request::Color(ColorCommand::GalleryApply(vidcut_commands::GalleryApply {
                still,
                clips,
                grade,
                layer,
                keyframes,
                at,
            })) => {
                let (keys, at) = gallery_keys(p, sheet_id, *keyframes, at.as_ref(), playhead)?;
                let ids = gallery_targets(p, sheet_id, clips.as_ref(), *grade, (at, playhead))?;
                ops::gallery::apply(p, sheet_id, pg, *still, (*grade, &ids, *layer), (keys, at))?;
                Value::Null
            }
            Request::Color(ColorCommand::GalleryAppend(vidcut_commands::GalleryAppend {
                still,
                clips,
                layer,
                grade,
                to_node,
                to_input,
                compound,
            })) => {
                if to_input.is_some() && to_node.is_none() {
                    return Err(Error::usage("`to_input` requires `to_node`"));
                }
                let timeline = matches!(grade, vidcut_project::grade::GradeLevel::Timeline);
                let side = grade.group();
                let layer = layer_of(timeline, *layer)?;
                let ids = match (clips, timeline) {
                    (Some(_), true) => {
                        return Err(Error::usage(
                            "the timeline grade goes to the open timeline: leave out `clips`",
                        ));
                    }
                    (None, true) => Vec::new(),
                    (Some(refs), false) => resolve_clips(p, sheet_id, &refs.to_vec(), playhead)?,
                    (None, false) => {
                        let t = playhead
                            .ok_or_else(|| Error::usage("give `clips`: there is no playhead"))?;
                        vec![ops::gallery::graded_clip(p, sheet_id, t)?]
                    }
                };
                let to = match side {
                    _ if timeline => vec![GradeOf::Timeline],
                    Some(_) if layer > 1 => {
                        return Err(Error::usage(
                            "a group grade has no node stack layers: leave out `layer`",
                        ));
                    }
                    Some(side) => ops::color_groups::grades_of(p, sheet_id, &ids, side)?,
                    None => ids.into_iter().map(|id| GradeOf::Clip(id, layer)).collect(),
                };
                let target = to_node.map(|n| (n, to_input.unwrap_or(0)));
                ops::gallery::append(p, sheet_id, pg, *still, &to, target, *compound)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeRemove {
                target,
                node,
                extract,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::remove(p, sheet_id, &of, *node, *extract)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeConnect(vidcut_commands::GradeConnect {
                target,
                node,
                input,
                from,
                key,
                output,
            })) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::connect(p, sheet_id, &of, (*node, *input), (*from, *key, *output))?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeInputRemove { target, node }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::remove_input(p, sheet_id, &of, *node)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeAlphaAdd { target }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::alpha_output(p, sheet_id, &of, true)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeAlphaRemove { target }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::alpha_output(p, sheet_id, &of, false)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradePaste {
                target,
                node,
                settings,
                fps,
            }) => {
                let (sheet, of) = targets_of(p, sheet_id, target, playhead)?;
                let sheet_id = &sheet;
                let settings = settings
                    .clone()
                    .ok_or_else(|| Error::usage("give `settings`: the clipboard has no node"))?;
                ops::grade::paste(p, sheet_id, &of, *node, &Copied::sent(settings, *fps, p))?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeShare { target, node }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                json!({ "shared": ops::shared::share(p, sheet_id, &of, *node)? })
            }
            Request::Color(ColorCommand::GradeUnshare { target, node }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::shared::unshare(p, sheet_id, &of, *node)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeSharedAdd {
                target,
                node,
                shared,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                json!({ "node": ops::shared::add(p, sheet_id, &of, *node, *shared)? })
            }
            Request::Color(ColorCommand::GradeSharedDelete { shared }) => {
                ops::shared::remove(p, *shared)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeRipple(vidcut_commands::GradeRipple {
                clip,
                layer,
                node,
                before,
                fps,
                clips,
                group,
            })) => {
                let layer = layer.unwrap_or(1);
                let from_id = resolve_clip(p, sheet_id, clip, playhead)?;
                let ids = match (*group, clips) {
                    (true, Some(_)) => {
                        return Err(Error::usage("give `clips` or `group`, not both"));
                    }
                    (false, None) => return Err(Error::usage("give `clips` or set `group`")),
                    (true, None) => lookup::color_groups::peers(p, sheet_id, from_id)?,
                    (false, Some(refs)) => resolve_clips(p, sheet_id, &refs.to_vec(), playhead)?,
                };
                let from = GradeOf::Clip(from_id, layer);
                let to: Vec<GradeOf> = ids.into_iter().map(|id| GradeOf::Clip(id, layer)).collect();
                let before = Copied::sent(before.clone(), *fps, p);
                json!({ "clips": ops::ripple::ripple(p, sheet_id, &from, *node, &before, &to)? })
            }
            Request::Color(ColorCommand::GradeAppendNode {
                clip,
                layer,
                node,
                clips,
            }) => {
                let layer = layer.unwrap_or(1);
                let from = GradeOf::Clip(resolve_clip(p, sheet_id, clip, playhead)?, layer);
                let to: Vec<GradeOf> = (resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?
                    .into_iter())
                .map(|id| GradeOf::Clip(id, layer))
                .collect();
                ops::grade::append_node(p, sheet_id, &from, *node, &to)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeApply(vidcut_commands::GradeApply {
                from,
                prior,
                grade,
                fps,
                clips,
                level,
                exact,
            })) => {
                let grade = grade.clone().map(|g| Copied::sent(g, *fps, p));
                let at =
                    || playhead.ok_or_else(|| Error::usage("give `clips`: there is no playhead"));
                if *exact {
                    if from.is_some() || prior.is_some() {
                        return Err(Error::usage(
                            "give `grade` with `exact`, not `from` or `prior`",
                        ));
                    }
                    let g = grade.ok_or_else(|| Error::usage("give `grade` with `exact`"))?;
                    match level {
                        vidcut_project::grade::GradeLevel::Timeline => {
                            if clips.is_some() {
                                return Err(Error::usage("give `clips` or `timeline`, not both"));
                            }
                            let g = g.onto(p, None);
                            ops::grade::store(p, sheet_id, &lookup::grade::GradeOf::Timeline, &g)?;
                            return Ok(json!({ "clips": [] }));
                        }
                        l if l.group().is_some() => {
                            let side = l.group().expect("checked");
                            let to = match clips {
                                Some(refs) => resolve_clips(p, sheet_id, &refs.to_vec(), playhead)?,
                                None => vec![ops::gallery::graded_clip(p, sheet_id, at()?)?],
                            };
                            let g = g.onto(p, None);
                            for of in ops::color_groups::grades_of(p, sheet_id, &to, side)? {
                                ops::grade::store(p, sheet_id, &of, &g)?;
                            }
                            return Ok(json!({ "clips": to }));
                        }
                        _ => {
                            let to = match clips {
                                Some(refs) => resolve_clips(p, sheet_id, &refs.to_vec(), playhead)?,
                                None => vec![ops::gallery::graded_clip(p, sheet_id, at()?)?],
                            };
                            for clip in &to {
                                let g = g.onto(p, ops::grade::file_of(p, sheet_id, *clip));
                                ops::grade::put_whole(p, sheet_id, *clip, g.into_owned())?;
                            }
                            return Ok(json!({ "clips": to }));
                        }
                    }
                }
                if *level != vidcut_project::grade::GradeLevel::Clip {
                    return Err(Error::usage("`level` requires `exact`"));
                }
                let (given, to) = match (prior, clips) {
                    (Some(_), Some(_)) => {
                        return Err(Error::usage("give `prior` or `clips`, not both"));
                    }
                    (Some(back @ 1..=2), None) => {
                        let (from, to) = ops::clip_filter::prior(p, sheet_id, at()?, *back)?;
                        (Some(ops::grade::copy_whole(p, sheet_id, from)?), vec![to])
                    }
                    (Some(_), None) => return Err(Error::usage("give `prior` 1 or 2")),
                    (None, Some(refs)) => {
                        (None, resolve_clips(p, sheet_id, &refs.to_vec(), playhead)?)
                    }
                    (None, None) => (None, vec![ops::gallery::graded_clip(p, sheet_id, at()?)?]),
                };
                let grade = match (given, from, grade) {
                    (Some(g), None, None) => g,
                    (None, Some(r), None) => {
                        let id = resolve_clip(p, sheet_id, r, playhead)?;
                        ops::grade::copy_whole(p, sheet_id, id)?
                    }
                    (None, None, Some(g)) => g,
                    (None, None, None) => {
                        return Err(Error::usage(
                            "give `from`, `prior` or `grade`: the clipboard has no grade",
                        ));
                    }
                    _ => return Err(Error::usage("give one of `from`, `prior` and `grade`")),
                };
                ops::grade::apply(p, sheet_id, &grade, &to)?;
                json!({ "clips": to })
            }
            Request::Color(ColorCommand::GradeCleanup { target, area }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::cleanup(p, sheet_id, &of, *area)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeSwap { target, node, with }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade::swap(p, sheet_id, &of, *node, *with)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeSizingSet { clip, at, change }) => {
                let id = sizing_clip(p, sheet_id, clip, (false, None, None, None), playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let change = ops::input_sizing::SizingChange {
                    pan: change.pan,
                    tilt: change.tilt,
                    zoom: change.zoom,
                    rotate: change.rotate,
                    width: change.width,
                    height: change.height,
                    pitch: change.pitch,
                    yaw: change.yaw,
                    flip_horizontal: change.flip_horizontal,
                    flip_vertical: change.flip_vertical,
                };
                ops::input_sizing::set(p, sheet_id, id, at, &change)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeKeysAdd(vidcut_commands::GradeKeysAdd {
                target,
                node,
                at,
                kind,
                edl,
            })) => {
                if target.sizing {
                    let id = keys_sizing(p, sheet_id, target, *node, playhead)?;
                    if *edl {
                        return Err(Error::usage("`edl` takes no `sizing`"));
                    }
                    let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?
                        .ok_or_else(|| Error::usage("give `at`: there is no playhead"))?;
                    return ops::input_sizing::add_key(p, sheet_id, id, at, *kind);
                }
                let of = target_of(p, sheet_id, target, playhead)?;
                if *edl && target.window.is_some() {
                    return Err(Error::usage("`edl` takes no `window`"));
                }
                if *edl {
                    if of != lookup::grade::GradeOf::Timeline {
                        return Err(Error::usage(
                            "`edl` marks go on the timeline grade: give `timeline`",
                        ));
                    }
                    if at.is_some() || *kind != vidcut_project::model::GradeKeyKind::default() {
                        return Err(Error::usage("`edl` takes no `at` or `kind`"));
                    }
                    return ops::grade_keys::add_marks(p, sheet_id, *node);
                }
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?
                    .ok_or_else(|| Error::usage("give `at`: there is no playhead"))?;
                ops::grade_keys::add(p, sheet_id, &of, (*node, target.window), at, *kind)?
            }
            Request::Color(ColorCommand::GradeKeysSet(vidcut_commands::GradeKeysSet {
                target,
                node,
                frames,
                at,
                kind,
                start,
                end,
            })) => {
                let pick = key_pick(p, sheet_id, frames, at, playhead)?;
                let change = ops::grade_keys::KindChange {
                    kind: *kind,
                    start: *start,
                    end: *end,
                };
                match target.sizing {
                    true => {
                        let id = keys_sizing(p, sheet_id, target, *node, playhead)?;
                        ops::input_sizing::set_keys(p, sheet_id, id, &pick, &change)?;
                    }
                    false => {
                        let of = target_of(p, sheet_id, target, playhead)?;
                        ops::grade_keys::set(
                            p,
                            sheet_id,
                            &of,
                            (*node, target.window),
                            &pick,
                            &change,
                        )?;
                    }
                }
                Value::Null
            }
            Request::Color(ColorCommand::GradeKeysMove(vidcut_commands::GradeKeysMove {
                target,
                node,
                frames,
                at,
                by,
                to,
            })) => {
                let pick = key_pick(p, sheet_id, frames, at, playhead)?;
                let to = to
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                match target.sizing {
                    true => {
                        let id = keys_sizing(p, sheet_id, target, *node, playhead)?;
                        ops::input_sizing::shift_keys(p, sheet_id, id, &pick, (*by, to))?;
                    }
                    false => {
                        let of = target_of(p, sheet_id, target, playhead)?;
                        ops::grade_keys::shift(
                            p,
                            sheet_id,
                            &of,
                            (*node, target.window),
                            &pick,
                            (*by, to),
                        )?;
                    }
                }
                Value::Null
            }
            Request::Color(ColorCommand::GradeKeysRemove(vidcut_commands::GradeKeysRemove {
                target,
                node,
                frames,
                at,
                edl,
            })) => {
                if target.sizing {
                    let id = keys_sizing(p, sheet_id, target, *node, playhead)?;
                    if *edl {
                        return Err(Error::usage("`edl` takes no `sizing`"));
                    }
                    let pick = key_pick(p, sheet_id, frames, at, playhead)?;
                    ops::input_sizing::remove_keys(p, sheet_id, id, &pick)?;
                    return Ok(Value::Null);
                }
                let of = target_of(p, sheet_id, target, playhead)?;
                if *edl {
                    if frames.is_some() || at.is_some() || target.window.is_some() {
                        return Err(Error::usage("`edl` takes no `frames`, `at` or `window`"));
                    }
                    ops::grade_keys::remove_marks(p, sheet_id, &of, *node)?;
                    return Ok(Value::Null);
                }
                let pick = key_pick(p, sheet_id, frames, at, playhead)?;
                ops::grade_keys::remove(p, sheet_id, &of, (*node, target.window), &pick)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeWindowAdd {
                target,
                node,
                shape,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let window = ops::grade_windows::add(p, sheet_id, &of, *node, *shape)?;
                json!({ "window": window })
            }
            Request::Color(ColorCommand::GradeWindowSet(vidcut_commands::GradeWindowSet {
                target,
                node,
                window,
                at,
                frame_mode,
                change,
            })) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let follow = resolve_follow_opt(p, sheet_id, &change.follow, playhead)?;
                let change = ops::grade_windows::WindowChange {
                    on: change.on,
                    name: change.name.clone(),
                    invert: change.invert,
                    mask: change.mask,
                    size: change.size,
                    aspect: change.aspect,
                    pan: change.pan,
                    tilt: change.tilt,
                    rotate: change.rotate,
                    opacity: change.opacity,
                    soft: change.soft.clone(),
                    inside: change.inside,
                    outside: change.outside,
                    points: change.points.clone(),
                    inner: change.inner.clone(),
                    outer: change.outer.clone(),
                    auto_key: change.auto_key,
                    follow,
                };
                match frame_mode {
                    true => ops::grade_windows::set_frame(
                        p,
                        sheet_id,
                        &of,
                        (*node, *window),
                        &change,
                        at,
                    )?,
                    false => {
                        ops::grade_windows::set(p, sheet_id, &of, (*node, *window), &change, at)?
                    }
                }
                Value::Null
            }
            Request::Color(ColorCommand::GradeWindowRemove {
                target,
                node,
                window,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade_windows::remove(p, sheet_id, &of, *node, *window)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeWindowTrackSet {
                target,
                node,
                window,
                track,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                ops::grade_windows::track(p, sheet_id, &of, (*node, *window), Some(track))?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeWindowMoveAdd {
                target,
                node,
                window,
                at,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                ops::grade_windows::move_add(p, sheet_id, &of, (*node, *window), at)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeWindowMoveRemove {
                target,
                node,
                window,
                at,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                ops::grade_windows::move_remove(p, sheet_id, &of, (*node, *window), at)?;
                Value::Null
            }
            Request::Color(ColorCommand::GradeWindowTrackClear {
                target,
                node,
                window,
                frames,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                match frames {
                    Some(f) => {
                        ops::grade_windows::track_cut(p, sheet_id, &of, (*node, *window), *f)?
                    }
                    None => ops::grade_windows::track(p, sheet_id, &of, (*node, *window), None)?,
                }
                Value::Null
            }
            Request::Color(ColorCommand::GradeWindowTrackRun(_)) => match dry_run {
                true => {
                    window_run(p, sheet_id, request, playhead)?;
                    Value::Null
                }
                false => window_tracked(p, sheet_id, request, env, playhead)?,
            },
            Request::Color(ColorCommand::GradeWindowConvert {
                target,
                node,
                window,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                json!({ "window": ops::grade_windows::convert(p, sheet_id, &of, *node, *window)? })
            }
            Request::Color(
                ColorCommand::GradeMaskClick(_)
                | ColorCommand::GradeMaskPaint(_)
                | ColorCommand::GradeMaskSet { .. }
                | ColorCommand::GradeMaskClear(_),
            ) => {
                let edit = mask_edit(p, sheet_id, request, playhead)?;
                if !dry_run {
                    for need in &edit.needs {
                        mask_made(env, need)?;
                    }
                }
                ops::grade_masks::put(p, sheet_id, &edit.of, edit.n, edit.mask)?;
                edit.out
            }
            Request::Color(ColorCommand::GradeMaskTrack { .. }) => {
                let edit = mask_track(p, sheet_id, request, playhead)?;
                if !dry_run {
                    for need in &edit.needs {
                        mask_made(env, need)?;
                    }
                    if let Some(need) = &edit.need {
                        mask_tracked(env, need)?;
                    }
                }
                ops::grade_masks::put(p, sheet_id, &edit.of, edit.n, edit.mask)?;
                edit.out
            }
            Request::Color(ColorCommand::GradeMaskRetrack { download }) => {
                let mut after = p.clone();
                let (frames, needs) = mask_retrack(&mut after, sheet_id, *download)?;
                if !dry_run {
                    for need in &needs {
                        mask_tracked(env, need)?;
                    }
                }
                *p = after;
                json!({ "frames": frames })
            }
            Request::Color(ColorCommand::GradeWindowPaste(vidcut_commands::GradeWindowPaste {
                target,
                node,
                window,
                append,
                settings,
                at,
            })) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let copied = settings.as_ref().ok_or_else(|| {
                    Error::usage("give `settings`, a window from `grade.window.copy`")
                })?;
                let to = ops::grade_windows::paste(
                    p,
                    sheet_id,
                    &of,
                    *node,
                    (*window, *append),
                    copied,
                    at,
                )?;
                json!({ "window": to })
            }
            _ => {
                matched = false;
                Value::Null
            }
        })
    })();
    matched.then_some(out)
}
