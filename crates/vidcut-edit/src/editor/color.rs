use std::path::PathBuf;

use crate::ops;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    ClipRef, ColorAnswer, ColorCommand, GalleryAppend, GalleryApply, GalleryExport,
    GalleryMemoryApply, GradeApply, GradeClear, GradeConnect, GradeKeysAdd, GradeKeysMove,
    GradeKeysRemove, GradeKeysSet, GradeNodeAdd, GradePalette, GradePrinter, GradeQualifierPick,
    GradeRipple, GradeSet, GradeSizingChange, GradeTarget, GradeTargets, GradeVersionSet,
    GradeWindowPaste, GradeWindowSet, OneOrMany, Request,
};
use vidcut_project::grade::{GradeLevel, GroupGrade};
use vidcut_project::lookup;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::model::{
    AlbumId, AlbumKind, ColorGroupId, Copied, CopiedNode, EffectType, GradeKeyKind, PowerGrades,
    PrinterColor, Project, SheetId, StillId, VersionKind, WindowKind, WindowTrack,
};
use vidcut_project::time::{Rational, TimeSpec};

use crate::describe::Words;

use super::looks::*;
use super::masks::*;
use super::media::*;
use super::resolve::*;
use super::*;

pub(super) fn try_query(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<ColorAnswer>> {
    let settings = calc.settings;
    let Request::Color(cmd) = request else {
        return None;
    };
    Some(match cmd {
        ColorCommand::GradeCopy { target, node } => {
            grade_copy(p, sheet_id, target, *node, playhead).map_err(Missing::from)
        }
        ColorCommand::GradeWindowCopy {
            target,
            node,
            window,
            at,
        } => grade_window_copy(p, sheet_id, target, (*node, *window), at.as_ref(), playhead)
            .map_err(Missing::from),
        ColorCommand::GradeGet { target, at } => {
            grade_get(p, sheet_id, target, at.as_ref(), playhead).map_err(Missing::from)
        }
        ColorCommand::GalleryGet {} => gallery_get(p, calc, settings),
        ColorCommand::GalleryExport(params) => gallery_export(p, calc, params, dry_run),
        ColorCommand::GalleryAlbumList {} => gallery_album_list(p, calc),
        ColorCommand::ColorGroupGet {} => Ok(color_group_get(p, sheet_id)),
        ColorCommand::GalleryMemoryList {} => Ok(gallery_memory_list(p, settings)),
        _ => return None,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<ColorAnswer>> {
    let settings = calc.settings;
    let Request::Color(cmd) = request else {
        return None;
    };
    match cmd {
        ColorCommand::GradeSet(params) => {
            return Some(grade_set(p, sheet_id, params, playhead).map_err(Missing::from));
        }
        ColorCommand::GradeClear(params) => {
            return Some(grade_clear(p, sheet_id, params, playhead).map_err(Missing::from));
        }
        ColorCommand::GradePrinter(params) => {
            return Some(
                grade_printer(p, sheet_id, params, settings, playhead).map_err(Missing::from),
            );
        }
        ColorCommand::GradeAutoColor {
            target,
            node,
            at,
            tool,
        } => {
            return Some(grade_auto_color(
                p,
                sheet_id,
                request,
                target,
                (*node, at.as_ref(), *tool),
                calc,
                settings,
                playhead,
            ));
        }
        ColorCommand::GradeQualifierPick(params) => {
            return Some(grade_qualifier_pick(
                p, sheet_id, request, params, calc, playhead,
            ));
        }
        ColorCommand::GradeAdd(params) => {
            return Some(grade_add(p, sheet_id, params, playhead).map_err(Missing::from));
        }
        ColorCommand::GradeEffectAdd { target, node, kind } => {
            return Some(
                grade_effect_add(p, sheet_id, target, *node, *kind, playhead)
                    .map_err(Missing::from),
            );
        }
        ColorCommand::GradeEffectSet {
            target,
            node,
            at,
            change,
        } => {
            return Some(grade_effect_set(
                p,
                sheet_id,
                target,
                *node,
                (at.as_ref(), playhead),
                change,
                calc,
            ));
        }
        ColorCommand::GradeEffectKey {
            target,
            node,
            at,
            ease,
        } => {
            return Some(
                grade_effect_key(p, sheet_id, target, *node, at, *ease, playhead)
                    .map_err(Missing::from),
            );
        }
        ColorCommand::GradeEffectReset { target, node } => {
            return Some(
                grade_effect_reset(p, sheet_id, target, *node, playhead).map_err(Missing::from),
            );
        }
        ColorCommand::GradeEffectRemove { target, node } => {
            return Some(
                grade_effect_remove(p, sheet_id, target, *node, playhead).map_err(Missing::from),
            );
        }
        ColorCommand::GalleryGrab {
            at,
            album,
            memory,
            grade,
        } => {
            return Some(gallery_grab(
                p,
                sheet_id,
                pg,
                request,
                (at.as_ref(), *album, *memory, *grade),
                calc,
                playhead,
                dry_run,
            ));
        }
        ColorCommand::GalleryLabel { still, label } => {
            return Some(gallery_label(p, pg, *still, label).map_err(Missing::from));
        }
        ColorCommand::GalleryMemoryCopy { still, memory } => {
            return Some(gallery_memory_copy(p, pg, *still, *memory, calc, dry_run));
        }
        ColorCommand::GalleryMemoryToStill { memory, album } => {
            return Some(gallery_memory_to_still(
                p, sheet_id, pg, *memory, *album, calc, dry_run,
            ));
        }
        ColorCommand::GalleryMemoryClear { memory } => {
            return Some(gallery_memory_clear(p, *memory).map_err(Missing::from));
        }
        ColorCommand::GalleryMemoryLoad {
            memory,
            clips,
            layer,
            grade,
        } => {
            return Some(
                gallery_memory_load(
                    p,
                    sheet_id,
                    *memory,
                    clips.as_ref(),
                    (*layer, *grade),
                    playhead,
                )
                .map_err(Missing::from),
            );
        }
        ColorCommand::GalleryMemoryApply(params) => {
            return Some(
                gallery_memory_apply(p, sheet_id, params, playhead).map_err(Missing::from),
            );
        }
        ColorCommand::GalleryRemove { stills } => {
            return Some(gallery_remove(p, pg, stills).map_err(Missing::from));
        }
        ColorCommand::GalleryMove { stills, album } => {
            return Some(gallery_move(p, pg, stills, *album, calc, dry_run));
        }
        ColorCommand::GalleryImport {
            paths,
            album,
            with_output_lut,
            output_lut,
        } => {
            return Some(gallery_import(
                p,
                pg,
                paths,
                *album,
                *with_output_lut,
                output_lut.as_deref(),
                calc,
                dry_run,
            ));
        }
        _ => {}
    }
    let tail: Result<ColorAnswer> = match cmd {
        ColorCommand::GalleryAlbumAdd { name, kind } => {
            gallery_album_add(p, pg, name.as_deref(), *kind)
        }
        ColorCommand::GalleryAlbumRename { album, name } => {
            gallery_album_rename(p, pg, *album, name)
        }
        ColorCommand::GalleryAlbumRemove { album } => gallery_album_remove(p, pg, *album),
        ColorCommand::GalleryApply(params) => gallery_apply(p, sheet_id, pg, params, playhead),
        ColorCommand::GalleryAppend(params) => gallery_append(p, sheet_id, pg, params, playhead),
        ColorCommand::ColorGroupAdd { clips, name } => {
            color_group_add(p, sheet_id, clips, name.as_deref(), playhead)
        }
        ColorCommand::ColorGroupAssign { group, clips } => {
            color_group_assign(p, sheet_id, *group, clips, playhead)
        }
        ColorCommand::ColorGroupUnassign { clips } => {
            color_group_unassign(p, sheet_id, clips, playhead)
        }
        ColorCommand::ColorGroupRename { group, name } => color_group_rename(p, *group, name),
        ColorCommand::ColorGroupRemove { group } => color_group_remove(p, *group),
        ColorCommand::ColorGroupCollapse { clips } => {
            color_group_collapse(p, sheet_id, clips, playhead)
        }
        ColorCommand::ColorGroupVersionAdd { group, name } => {
            color_group_version_add(p, *group, name.as_deref())
        }
        ColorCommand::ColorGroupVersionLoad { group, version } => {
            color_group_version_load(p, *group, *version)
        }
        ColorCommand::ColorGroupVersionRename {
            group,
            version,
            name,
        } => color_group_version_rename(p, *group, *version, name),
        ColorCommand::ColorGroupVersionRemove { group, version } => {
            color_group_version_remove(p, *group, *version)
        }
        ColorCommand::ColorGroupVersionNext { group } => color_group_version_next(p, *group),
        ColorCommand::ColorGroupVersionPrevious { group } => {
            color_group_version_previous(p, *group)
        }
        ColorCommand::GradeVersionAdd {
            clips,
            name,
            kind,
            first_mark_only,
        } => grade_version_add(
            p,
            sheet_id,
            clips,
            name.as_deref(),
            (*kind, *first_mark_only),
            playhead,
        ),
        ColorCommand::GradeVersionNext { clips } => {
            grade_version_next(p, sheet_id, clips, playhead)
        }
        ColorCommand::GradeVersionPrevious { clips } => {
            grade_version_previous(p, sheet_id, clips, playhead)
        }
        ColorCommand::GradeVersionLoad {
            clips,
            version,
            kind,
        } => grade_version_load(p, sheet_id, clips, *version, *kind, playhead),
        ColorCommand::GradeVersionRename {
            clips,
            version,
            name,
            kind,
        } => grade_version_rename(p, sheet_id, clips, *version, name, *kind, playhead),
        ColorCommand::GradeVersionRemove {
            clips,
            version,
            kind,
        } => grade_version_remove(p, sheet_id, clips, *version, *kind, playhead),
        ColorCommand::GradeVersionSet(params) => grade_version_set(p, sheet_id, params, playhead),
        ColorCommand::GradeVersionRemoveUnused { clips } => {
            grade_version_remove_unused(p, sheet_id, clips, playhead)
        }
        ColorCommand::GradeVersionToLocal { clips, version } => {
            grade_version_to_local(p, sheet_id, clips, *version, playhead)
        }
        ColorCommand::GradeVersionUse { kind } => grade_version_use(p, sheet_id, *kind),
        ColorCommand::GradeVersionCopy { to } => grade_version_copy(p, sheet_id, *to),
        ColorCommand::GradeRemove {
            target,
            node,
            extract,
        } => grade_remove(p, sheet_id, target, *node, *extract, playhead),
        ColorCommand::GradeConnect(params) => grade_connect(p, sheet_id, params, playhead),
        ColorCommand::GradeInputRemove { target, node } => {
            grade_input_remove(p, sheet_id, target, *node, playhead)
        }
        ColorCommand::GradeAlphaAdd { target } => grade_alpha_add(p, sheet_id, target, playhead),
        ColorCommand::GradeAlphaRemove { target } => {
            grade_alpha_remove(p, sheet_id, target, playhead)
        }
        ColorCommand::GradePaste {
            target,
            node,
            settings,
            fps,
        } => grade_paste(
            p,
            sheet_id,
            target,
            *node,
            settings.as_ref(),
            *fps,
            playhead,
        ),
        ColorCommand::GradeShare { target, node } => {
            grade_share(p, sheet_id, target, *node, playhead)
        }
        ColorCommand::GradeUnshare { target, node } => {
            grade_unshare(p, sheet_id, target, *node, playhead)
        }
        ColorCommand::GradeSharedAdd {
            target,
            node,
            shared,
        } => grade_shared_add(p, sheet_id, target, *node, *shared, playhead),
        ColorCommand::GradeSharedDelete { shared } => grade_shared_delete(p, *shared),
        ColorCommand::GradeRipple(params) => grade_ripple(p, sheet_id, params, playhead),
        ColorCommand::GradeAppendNode {
            clip,
            layer,
            node,
            clips,
        } => grade_append_node(p, sheet_id, clip, *layer, *node, clips, playhead),
        ColorCommand::GradeApply(params) => grade_apply(p, sheet_id, params, playhead, calc.now_ms),
        ColorCommand::GradeCleanup { target, area } => {
            grade_cleanup(p, sheet_id, target, *area, playhead)
        }
        ColorCommand::GradeSwap { target, node, with } => {
            grade_swap(p, sheet_id, target, *node, *with, playhead)
        }
        ColorCommand::GradeSizingSet { clip, at, change } => {
            grade_sizing_set(p, sheet_id, clip, at.as_ref(), change, playhead)
        }
        ColorCommand::GradeKeysAdd(params) => grade_keys_add(p, sheet_id, params, playhead),
        ColorCommand::GradeKeysSet(params) => grade_keys_set(p, sheet_id, params, playhead),
        ColorCommand::GradeKeysMove(params) => grade_keys_move(p, sheet_id, params, playhead),
        ColorCommand::GradeKeysRemove(params) => grade_keys_remove(p, sheet_id, params, playhead),
        ColorCommand::GradeWindowAdd {
            target,
            node,
            shape,
        } => grade_window_add(p, sheet_id, target, *node, *shape, playhead),
        ColorCommand::GradeWindowSet(params) => grade_window_set(p, sheet_id, params, playhead),
        ColorCommand::GradeWindowRemove {
            target,
            node,
            window,
        } => grade_window_remove(p, sheet_id, target, (*node, *window), playhead),
        ColorCommand::GradeWindowTrackSet {
            target,
            node,
            window,
            track,
        } => grade_window_track_set(p, sheet_id, target, (*node, *window), track, playhead),
        ColorCommand::GradeWindowMoveAdd {
            target,
            node,
            window,
            at,
        } => grade_window_move_add(p, sheet_id, target, (*node, *window), at.as_ref(), playhead),
        ColorCommand::GradeWindowMoveRemove {
            target,
            node,
            window,
            at,
        } => grade_window_move_remove(p, sheet_id, target, (*node, *window), at.as_ref(), playhead),
        ColorCommand::GradeWindowTrackClear {
            target,
            node,
            window,
            frames,
        } => grade_window_track_clear(p, sheet_id, target, (*node, *window), *frames, playhead),
        ColorCommand::GradeWindowTrackRun(_) => {
            return Some(grade_window_track_run(
                p, sheet_id, request, calc, playhead, dry_run,
            ));
        }
        ColorCommand::GradeWindowConvert {
            target,
            node,
            window,
        } => grade_window_convert(p, sheet_id, target, (*node, *window), playhead),
        ColorCommand::GradeMaskClick(_) => {
            return Some(grade_mask_click(
                p, sheet_id, request, calc, playhead, dry_run,
            ));
        }
        ColorCommand::GradeMaskPaint(_) => {
            return Some(grade_mask_paint(
                p, sheet_id, request, calc, playhead, dry_run,
            ));
        }
        ColorCommand::GradeMaskSet { .. } => {
            return Some(grade_mask_set(
                p, sheet_id, request, calc, playhead, dry_run,
            ));
        }
        ColorCommand::GradeMaskClear(_) => {
            return Some(grade_mask_clear(
                p, sheet_id, request, calc, playhead, dry_run,
            ));
        }
        ColorCommand::GradeMaskTrack { .. } => {
            return Some(grade_mask_track(
                p, sheet_id, request, calc, playhead, dry_run,
            ));
        }
        ColorCommand::GradeMaskRetrack { download } => {
            return Some(grade_mask_retrack(p, sheet_id, *download, calc, dry_run));
        }
        ColorCommand::GradeWindowPaste(params) => grade_window_paste(p, sheet_id, params, playhead),
        ColorCommand::GradeGet { .. }
        | ColorCommand::GradeCopy { .. }
        | ColorCommand::GradeWindowCopy { .. }
        | ColorCommand::GalleryGet {}
        | ColorCommand::GalleryExport(_)
        | ColorCommand::GalleryAlbumList {}
        | ColorCommand::ColorGroupGet {}
        | ColorCommand::GalleryMemoryList {} => return None,
        _ => return None,
    };
    Some(tail.map_err(Missing::from))
}

fn grade_copy(
    p: &Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: Option<u32>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    match node {
        Some(n) => {
            let of = target_of(p, sheet_id, target, playhead)?;
            let copied = lookup::grade::copy(p, sheet_id, &of, n)?;
            let fps = copied.fps();
            Ok(ColorAnswer::GradeCopy(Box::new(
                vidcut_commands::GradeCopyAnswer::Node {
                    settings: Box::new(copied.raw().clone()),
                    fps,
                },
            )))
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
            let copied = ops::grade::copy_whole(p, sheet_id, id)?;
            let fps = copied.fps();
            Ok(ColorAnswer::GradeCopy(Box::new(
                vidcut_commands::GradeCopyAnswer::Grade {
                    grade: copied.raw().clone(),
                    fps,
                    clip: id,
                },
            )))
        }
    }
}

fn grade_window_copy(
    p: &Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    slot: (u32, usize),
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    let at = time_or_playhead(p, sheet_id, at, playhead)?;
    Ok(ColorAnswer::GradeWindowCopy(Box::new(
        vidcut_commands::GradeWindowCopyAnswer {
            settings: ops::grade_windows::copy(p, sheet_id, &of, slot, at)?,
        },
    )))
}

fn grade_get(
    p: &Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    let at = at.map(|t| resolve(p, sheet_id, t, playhead)).transpose()?;
    Ok(ColorAnswer::GradeGet(Box::new(ops::grade::get(
        p, sheet_id, &of, at,
    )?)))
}

fn gallery_get(p: &Project, calc: &CalcCtx<'_>, settings: &EditSettings) -> Ask<ColorAnswer> {
    let pg = calc.powergrades()??;
    Ok(ColorAnswer::GalleryGet(ops::gallery::get(
        p,
        &pg,
        &settings.stills_dir,
        &settings.powergrades_dir,
    )))
}

fn gallery_export(
    p: &Project,
    calc: &mut CalcCtx<'_>,
    params: &GalleryExport,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    let settings = calc.settings;
    let pg = calc.powergrades()??;
    let out_is_dir = calc.is_dir(&params.path)?;
    let ids = params
        .stills
        .as_ref()
        .map(|s| s.to_vec())
        .unwrap_or_default();
    let out = ops::gallery::export_stills(
        p,
        &pg,
        ops::gallery::StillExportParams {
            stills: &ids,
            album: params.album,
            path: &params.path,
            format: params.format,
            prefix: params.prefix.as_deref(),
            use_labels: params.use_labels,
            with_display_lut: params.with_display_lut,
            stills_dir: &settings.stills_dir,
            powergrades_dir: &settings.powergrades_dir,
            out_is_dir,
        },
        dry_run,
    )?;
    calc.export_stills.extend(out.images);
    calc.write_sidecars.extend(out.sidecars);
    Ok(ColorAnswer::GalleryExport {
        exported: out.answers,
    })
}

fn gallery_album_list(p: &Project, calc: &CalcCtx<'_>) -> Ask<ColorAnswer> {
    let pg = calc.powergrades()??;
    Ok(ColorAnswer::GalleryAlbumList(ops::gallery::albums(p, &pg)))
}

fn color_group_get(p: &Project, sheet_id: &SheetId) -> ColorAnswer {
    ColorAnswer::ColorGroupGet(ops::color_groups::get(p, sheet_id))
}

fn gallery_memory_list(p: &Project, settings: &EditSettings) -> ColorAnswer {
    ColorAnswer::GalleryMemoryList(ops::gallery::memories(p, &settings.stills_dir))
}

fn grade_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeSet,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let (sheet, of) = targets_of(p, sheet_id, &params.target, playhead)?;
    let sheet_id = &sheet;
    let at = time_or_playhead(p, sheet_id, params.at.as_ref(), playhead)?;
    ops::grade::set(
        p,
        sheet_id,
        &of,
        params.node.unwrap_or(1),
        (&params.change, &params.node_change),
        at,
    )?;
    Ok(ColorAnswer::GradeSet)
}

fn grade_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeClear,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let GradeClear {
        target,
        node,
        keep_nodes,
        all_layers,
        palette,
        auto_color,
        at,
    } = params;
    if *palette == Some(GradePalette::Tracker) {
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
    if *palette == Some(GradePalette::Sizing) {
        if extra || node.is_some() {
            return Err(Error::usage(
                "the `sizing` palette takes only `clips` and `at`",
            ));
        }
        let (sheet, of) = grades_of(p, sheet_id, &target.clips, (false, None, None), playhead)?;
        let sheet_id = &sheet;
        let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
        for one in &of {
            if let GradeOf::Clip(id, _) = one {
                ops::input_sizing::reset(p, sheet_id, *id, at)?;
            }
        }
        return Ok(ColorAnswer::GradeClear);
    }
    if *palette == Some(GradePalette::CameraRaw) {
        if extra || node.is_some() {
            return Err(Error::usage("the `camera_raw` palette takes only `clips`"));
        }
        let ids = raw_targets(p, sheet_id, target.clips.as_ref(), playhead)?;
        for id in &ids {
            raw_reset_clip(p, sheet_id, *id)?;
        }
        return Ok(ColorAnswer::GradeClear);
    }
    if *all_layers {
        let others = target.timeline || node.is_some() || *keep_nodes || *auto_color;
        if others || target.layer.is_some() || target.group.is_some() {
            return Err(Error::usage(
                "`all_layers` goes alone: not with `timeline`, `group`, `node`, `keep_nodes`, `layer` or `auto_color`",
            ));
        }
        let (sheet, of) = grades_of(p, sheet_id, &target.clips, (false, None, None), playhead)?;
        let sheet_id = &sheet;
        ops::grade::clear_layers(p, sheet_id, &of)?;
        return Ok(ColorAnswer::GradeClear);
    }
    let (sheet, of) = targets_of(p, sheet_id, target, playhead)?;
    let sheet_id = &sheet;
    let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
    match auto_color {
        true => ops::grade::auto_color_removed(p, sheet_id, &of, (*node, *palette), at)?,
        false => ops::grade::clear(p, sheet_id, &of, (*node, *keep_nodes, *palette), at)?,
    }
    Ok(ColorAnswer::GradeClear)
}

fn grade_printer(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradePrinter,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let (sheet, of) = targets_of(p, sheet_id, &params.target, playhead)?;
    let sheet_id = &sheet;
    let lights = &settings.printer_lights;
    let at = time_or_playhead(p, sheet_id, params.at.as_ref(), playhead)?;
    let n = (params.node.unwrap_or(1), at);
    ops::grade::printer(p, sheet_id, &of, n, (params.color, params.points), lights)?;
    Ok(ColorAnswer::GradePrinter)
}

#[allow(clippy::too_many_arguments)]
fn grade_auto_color(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    target: &vidcut_commands::GradeGroupTarget,
    opts: (Option<u32>, Option<&TimeSpec>, bool),
    calc: &CalcCtx<'_>,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Ask<ColorAnswer> {
    let (node, at, tool) = opts;
    let of = target_of(p, sheet_id, target, playhead)?;
    let n = node.unwrap_or(1);
    let at = time_or_playhead(p, sheet_id, at, playhead)?;
    let legacy = !tool && settings.printer_lights.use_legacy_auto_color;
    let plan = auto_color_plan(p, sheet_id, &of, (n, legacy), at)?;
    let _ = request;
    ops::grade::auto_color(
        p,
        sheet_id,
        &of,
        (n, at),
        calc.auto_balance(p, &plan, legacy)??,
    )?;
    Ok(ColorAnswer::GradeAutoColor)
}

pub(super) fn picked_points(place: Option<[f64; 2]>, places: &[[f64; 2]]) -> Result<Vec<[f64; 2]>> {
    let points: Vec<_> = place.into_iter().chain(places.iter().copied()).collect();
    if points.is_empty() {
        return Err(Error::usage("give `place` or `places`"));
    }
    match points.iter().flatten().all(|v| (0.0..=1.0).contains(v)) {
        true => Ok(points),
        false => Err(Error::usage("`place` is from 0 to 1 across and down")),
    }
}

fn grade_qualifier_pick(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    params: &GradeQualifierPick,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<ColorAnswer> {
    let pts = picked_points(params.place, &params.places)?;
    let of = target_of(p, sheet_id, &params.target, playhead)?;
    let n = params.node.unwrap_or(1);
    let at = time_or_playhead(p, sheet_id, params.at.as_ref(), playhead)?;
    let plan = pick_plan(p, sheet_id, &of, n, at)?;
    let colors = calc.picked_colors(p, &plan, &pts)??;
    let _ = request;
    ops::grade::qualifier_pick(p, sheet_id, &of, (n, at), params.op, pts, &colors)?;
    Ok(ColorAnswer::GradeQualifierPick)
}

fn grade_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeNodeAdd,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, &params.target, playhead)?;
    let matte = params
        .matte
        .map(|m| ops::grade_mattes::node_of(p, sheet_id, &of, m))
        .transpose()?;
    Ok(ColorAnswer::GradeAdd {
        node: ops::grade::add(
            p,
            sheet_id,
            &of,
            params.add,
            (params.node, params.place),
            (params.window, matte, params.effect),
        )?,
    })
}

fn grade_effect_add(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: Option<u32>,
    kind: EffectType,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade::effect_add(p, sheet_id, &of, node.unwrap_or(1), kind)?;
    Ok(ColorAnswer::GradeEffectAdd)
}

fn grade_effect_set(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: Option<u32>,
    (at, playhead): (Option<&TimeSpec>, Option<i64>),
    change: &vidcut_commands::EffectChange,
    calc: &CalcCtx<'_>,
) -> Ask<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    let at = time_or_playhead(p, sheet_id, at, playhead)?;
    let timeline = calc.timeline_colors(p, sheet_id)?;
    ops::grade::effect_set(p, sheet_id, &of, node.unwrap_or(1), change, at, timeline)?;
    Ok(ColorAnswer::GradeEffectSet)
}

fn grade_effect_key(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: Option<u32>,
    at: &TimeSpec,
    ease: Option<vidcut_project::model::Ease>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    let at = resolve(p, sheet_id, at, playhead)?;
    let (node, frame, keyed) =
        ops::grade::effect_key(p, sheet_id, &of, node.unwrap_or(1), at, ease)?;
    Ok(ColorAnswer::GradeEffectKey { node, frame, keyed })
}

fn grade_effect_reset(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: Option<u32>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade::effect_reset(p, sheet_id, &of, node.unwrap_or(1))?;
    Ok(ColorAnswer::GradeEffectReset)
}

fn grade_effect_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: Option<u32>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade::effect_remove(p, sheet_id, &of, node.unwrap_or(1))?;
    Ok(ColorAnswer::GradeEffectRemove)
}

#[allow(clippy::too_many_arguments)]
fn gallery_grab(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    request: &Request,
    opts: (Option<&TimeSpec>, Option<AlbumId>, Option<char>, GradeLevel),
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    use ops::gallery::Holder;
    let settings = calc.settings;
    let (at, album, memory, grade) = opts;
    let _ = request;
    let t = time_or_playhead(p, sheet_id, at, playhead)?
        .ok_or_else(|| Error::usage("gallery.grab needs `at` (--at): there is no playhead"))?;
    let sheet_id = &need_timeline(p, sheet_id)?;
    ops::gallery::open_timeline(p)?;
    let (to, to_pg) = match (album, memory) {
        (Some(_), Some(_)) => {
            return Err(Error::usage("give `album` or `memory`, not both").into());
        }
        (_, Some(m)) => (Holder::Memory(ops::gallery::memory_slot(m)?), false),
        (a, None) => {
            let (id, is_pg) = ops::gallery::album_of(p, pg, a)?;
            (Holder::Album(id), is_pg)
        }
    };
    let clip = ops::gallery::graded_clip(p, sheet_id, t)?;
    if grade.group().is_some() {
        lookup::color_groups::of_clip(p, sheet_id, clip)?;
    }
    let plan = still_plan(p, sheet_id, t)?;
    let picture = calc.still(p, &plan, true)??;
    if !dry_run {
        calc.render_stills.push(RenderStillEffect {
            project: Box::new(p.clone()),
            spec: Box::new(plan),
        });
    }
    if to_pg && !dry_run {
        calc.copy_still(&settings.stills_dir, &settings.powergrades_dir, &picture);
    }
    Ok(ColorAnswer::GalleryGrab(ops::gallery::grab(
        p,
        sheet_id,
        pg,
        (clip, t, grade),
        (to, picture),
    )?))
}

fn gallery_label(
    p: &mut Project,
    pg: &mut PowerGrades,
    still: StillId,
    label: &str,
) -> Result<ColorAnswer> {
    ops::gallery::label(p, pg, still, label)?;
    Ok(ColorAnswer::GalleryLabel)
}

fn gallery_memory_copy(
    p: &mut Project,
    pg: &mut PowerGrades,
    still: StillId,
    memory: char,
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    let settings = calc.settings;
    if let Some(pic) = ops::gallery::copy_to_memory(p, pg, still, memory)?
        && !dry_run
    {
        calc.copy_still(&settings.powergrades_dir, &settings.stills_dir, &pic);
    }
    Ok(ColorAnswer::GalleryMemoryCopy)
}

#[allow(clippy::too_many_arguments)]
fn gallery_memory_to_still(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    memory: char,
    album: Option<AlbumId>,
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    let settings = calc.settings;
    let (still, copy_pic) = ops::gallery::copy_from_memory(p, sheet_id, pg, memory, album)?;
    if let Some(pic) = copy_pic
        && !dry_run
    {
        calc.copy_still(&settings.stills_dir, &settings.powergrades_dir, &pic);
    }
    Ok(ColorAnswer::GalleryMemoryToStill { still })
}

fn gallery_memory_clear(p: &mut Project, memory: char) -> Result<ColorAnswer> {
    ops::gallery::clear_memory(p, memory)?;
    Ok(ColorAnswer::GalleryMemoryClear)
}

fn gallery_memory_load(
    p: &mut Project,
    sheet_id: &SheetId,
    memory: char,
    clips: Option<&OneOrMany<ClipRef>>,
    opts: (Option<usize>, GradeLevel),
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let (layer, grade) = opts;
    let timeline = matches!(grade, GradeLevel::Timeline);
    let layer = layer_of(timeline, layer)?;
    let ids = gallery_targets(p, sheet_id, clips, grade, (None, playhead))?;
    ops::gallery::load_memory(p, sheet_id, memory, (grade, layer), &ids)?;
    Ok(ColorAnswer::GalleryMemoryLoad)
}

fn gallery_memory_apply(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GalleryMemoryApply,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let (keys, at) = gallery_keys(p, sheet_id, params.keyframes, params.at.as_ref(), playhead)?;
    let ids = gallery_targets(
        p,
        sheet_id,
        params.clips.as_ref(),
        params.grade,
        (at, playhead),
    )?;
    ops::gallery::apply_memory(
        p,
        sheet_id,
        params.memory,
        (params.grade, &ids, params.layer),
        (keys, at),
    )?;
    Ok(ColorAnswer::GalleryMemoryApply)
}

fn gallery_remove(
    p: &mut Project,
    pg: &mut PowerGrades,
    stills: &OneOrMany<StillId>,
) -> Result<ColorAnswer> {
    ops::gallery::remove(p, pg, &stills.to_vec())?;
    Ok(ColorAnswer::GalleryRemove)
}

fn gallery_move(
    p: &mut Project,
    pg: &mut PowerGrades,
    stills: &OneOrMany<StillId>,
    album: AlbumId,
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    let settings = calc.settings;
    let (copied, moved) = ops::gallery::move_stills(p, pg, &stills.to_vec(), album)?;
    if !dry_run {
        let (sd, pd) = (&settings.stills_dir, &settings.powergrades_dir);
        for (to_pg, pic) in copied {
            match to_pg {
                true => calc.copy_still(sd, pd, &pic),
                false => calc.copy_still(pd, sd, &pic),
            }
        }
    }
    Ok(ColorAnswer::GalleryMove { moved })
}

#[allow(clippy::too_many_arguments)]
fn gallery_import(
    p: &mut Project,
    pg: &mut PowerGrades,
    paths: &OneOrMany<PathBuf>,
    album: Option<AlbumId>,
    with_output_lut: bool,
    output_lut: Option<&std::path::Path>,
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    let settings = calc.settings;
    let paths = paths.to_vec();
    let (album_id, is_pg, groups) = ops::gallery::plan_import_stills(p, pg, &paths, album)?;
    if let Some(lut) = output_lut
        && !calc.exists(lut)?
    {
        return Err(Error::not_found(format!("output LUT not found: {}", lut.display())).into());
    }
    for path in &paths {
        if !calc.exists(path)? {
            return Err(Error::not_found(format!("{}: not found", path.display())).into());
        }
    }
    let dest_dir = match is_pg {
        true => &settings.powergrades_dir,
        false => &settings.stills_dir,
    };
    let mut prepared = Vec::with_capacity(groups.len());
    for g in groups {
        let drx = match g.drx {
            Some(path) => Some(path),
            None => {
                let sib = g.dir.join(format!("{}.drx", g.stem));
                calc.exists(&sib)?.then_some(sib)
            }
        };
        let image = match g.image {
            Some(path) => Some(path),
            None => {
                let mut found = None;
                for cand in ops::gallery::sibling_image_candidates(&g.dir, &g.stem) {
                    if calc.exists(&cand)? {
                        found = Some(cand);
                        break;
                    }
                }
                found
            }
        };
        let sidecar = match &drx {
            Some(path) => {
                let mut sc = calc.read_still_sidecar(path, p.fps())??;
                ops::gallery::validate_sidecar(&mut sc, path)?;
                Some(sc)
            }
            None => None,
        };
        let lut = match output_lut {
            Some(path) => Some(path.to_path_buf()),
            None if with_output_lut => {
                let mut found = None;
                for cand in ops::gallery::sibling_lut_candidates(&g.dir, &g.stem) {
                    if calc.exists(&cand)? {
                        found = Some(cand);
                        break;
                    }
                }
                found
            }
            None => None,
        };
        let picture = match dry_run {
            true => "dry-run.exr".to_string(),
            false => {
                let name =
                    calc.import_still_image(image.as_deref(), lut.as_deref(), dest_dir)??;
                calc.import_stills.push(ImportStillEffect {
                    image,
                    lut,
                    dest_dir: dest_dir.to_path_buf(),
                });
                name
            }
        };
        prepared.push((g.stem, picture, sidecar));
    }
    let stills = ops::gallery::finish_import_stills(p, pg, album_id, is_pg, prepared);
    Ok(ColorAnswer::GalleryImport { stills })
}

fn gallery_album_add(
    p: &mut Project,
    pg: &mut PowerGrades,
    name: Option<&str>,
    kind: AlbumKind,
) -> Result<ColorAnswer> {
    Ok(ColorAnswer::GalleryAlbumAdd {
        album: ops::gallery::add_album(p, pg, kind, name)?,
    })
}

fn gallery_album_rename(
    p: &mut Project,
    pg: &mut PowerGrades,
    album: AlbumId,
    name: &str,
) -> Result<ColorAnswer> {
    ops::gallery::rename_album(p, pg, album, name)?;
    Ok(ColorAnswer::GalleryAlbumRename)
}

fn gallery_album_remove(
    p: &mut Project,
    pg: &mut PowerGrades,
    album: AlbumId,
) -> Result<ColorAnswer> {
    ops::gallery::remove_album(p, pg, album)?;
    Ok(ColorAnswer::GalleryAlbumRemove)
}

fn gallery_apply(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    params: &GalleryApply,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let (keys, at) = gallery_keys(p, sheet_id, params.keyframes, params.at.as_ref(), playhead)?;
    let ids = gallery_targets(
        p,
        sheet_id,
        params.clips.as_ref(),
        params.grade,
        (at, playhead),
    )?;
    ops::gallery::apply(
        p,
        sheet_id,
        pg,
        params.still,
        (params.grade, &ids, params.layer),
        (keys, at),
    )?;
    Ok(ColorAnswer::GalleryApply)
}

fn gallery_append(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    params: &GalleryAppend,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let GalleryAppend {
        still,
        clips,
        layer,
        grade,
        to_node,
        to_input,
        compound,
    } = params;
    if to_input.is_some() && to_node.is_none() {
        return Err(Error::usage("`to_input` requires `to_node`"));
    }
    let timeline = matches!(grade, GradeLevel::Timeline);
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
            let t = playhead.ok_or_else(|| Error::usage("give `clips`: there is no playhead"))?;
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
    Ok(ColorAnswer::GalleryAppend)
}

fn color_group_add(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    name: Option<&str>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    Ok(ColorAnswer::ColorGroupAdd {
        group: ops::color_groups::add(p, sheet_id, &ids, name)?,
    })
}

fn color_group_assign(
    p: &mut Project,
    sheet_id: &SheetId,
    group: ColorGroupId,
    clips: &OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::color_groups::assign(p, sheet_id, group, &ids)?;
    Ok(ColorAnswer::ColorGroupAssign)
}

fn color_group_unassign(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::color_groups::unassign(p, sheet_id, &ids)?;
    Ok(ColorAnswer::ColorGroupUnassign)
}

fn color_group_rename(p: &mut Project, group: ColorGroupId, name: &str) -> Result<ColorAnswer> {
    ops::color_groups::rename(p, group, name)?;
    Ok(ColorAnswer::ColorGroupRename)
}

fn color_group_remove(p: &mut Project, group: ColorGroupId) -> Result<ColorAnswer> {
    ops::color_groups::remove(p, group)?;
    Ok(ColorAnswer::ColorGroupRemove)
}

fn color_group_collapse(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::color_groups::collapse(p, sheet_id, &ids)?;
    Ok(ColorAnswer::ColorGroupCollapse)
}

fn color_group_version_add(
    p: &mut Project,
    group: ColorGroupId,
    name: Option<&str>,
) -> Result<ColorAnswer> {
    ops::group_versions::add(p, group, name)?;
    Ok(ColorAnswer::ColorGroupVersionAdd)
}

fn color_group_version_load(
    p: &mut Project,
    group: ColorGroupId,
    version: usize,
) -> Result<ColorAnswer> {
    ops::group_versions::load(p, group, version)?;
    Ok(ColorAnswer::ColorGroupVersionLoad)
}

fn color_group_version_rename(
    p: &mut Project,
    group: ColorGroupId,
    version: usize,
    name: &str,
) -> Result<ColorAnswer> {
    ops::group_versions::rename(p, group, version, name)?;
    Ok(ColorAnswer::ColorGroupVersionRename)
}

fn color_group_version_remove(
    p: &mut Project,
    group: ColorGroupId,
    version: Option<usize>,
) -> Result<ColorAnswer> {
    ops::group_versions::remove(p, group, version)?;
    Ok(ColorAnswer::ColorGroupVersionRemove)
}

fn color_group_version_next(p: &mut Project, group: ColorGroupId) -> Result<ColorAnswer> {
    ops::group_versions::step(p, group, true)?;
    Ok(ColorAnswer::ColorGroupVersionNext)
}

fn color_group_version_previous(p: &mut Project, group: ColorGroupId) -> Result<ColorAnswer> {
    ops::group_versions::step(p, group, false)?;
    Ok(ColorAnswer::ColorGroupVersionPrevious)
}

fn grade_version_add(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    name: Option<&str>,
    opts: (Option<VersionKind>, bool),
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let (kind, first_mark_only) = opts;
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::grade_versions::add(p, sheet_id, &ids, name, kind, first_mark_only)?;
    Ok(ColorAnswer::GradeVersionAdd)
}

fn grade_version_next(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::grade_versions::step(p, sheet_id, &ids, true)?;
    Ok(ColorAnswer::GradeVersionNext)
}

fn grade_version_previous(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::grade_versions::step(p, sheet_id, &ids, false)?;
    Ok(ColorAnswer::GradeVersionPrevious)
}

fn grade_version_load(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    version: usize,
    kind: Option<VersionKind>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::grade_versions::load(p, sheet_id, &ids, version, kind)?;
    Ok(ColorAnswer::GradeVersionLoad)
}

fn grade_version_rename(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    version: usize,
    name: &str,
    kind: Option<VersionKind>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::grade_versions::rename(p, sheet_id, &ids, version, name, kind)?;
    Ok(ColorAnswer::GradeVersionRename)
}

fn grade_version_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    version: Option<usize>,
    kind: Option<VersionKind>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::grade_versions::remove(p, sheet_id, &ids, version, kind)?;
    Ok(ColorAnswer::GradeVersionRemove)
}

fn grade_version_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeVersionSet,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &params.clips.to_vec(), playhead)?;
    let flags = (params.render_disabled, params.flat_pass);
    ops::grade_versions::flag(p, sheet_id, &ids, (params.version, params.kind), flags)?;
    Ok(ColorAnswer::GradeVersionSet)
}

fn grade_version_remove_unused(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::grade_versions::remove_unused(p, sheet_id, &ids)?;
    Ok(ColorAnswer::GradeVersionRemoveUnused)
}

fn grade_version_to_local(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<ClipRef>,
    version: Option<usize>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::grade_versions::to_local(p, sheet_id, &ids, version)?;
    Ok(ColorAnswer::GradeVersionToLocal)
}

fn grade_version_use(
    p: &mut Project,
    sheet_id: &SheetId,
    kind: VersionKind,
) -> Result<ColorAnswer> {
    ops::grade_versions::use_kind(p, sheet_id, kind)?;
    Ok(ColorAnswer::GradeVersionUse)
}

fn grade_version_copy(p: &mut Project, sheet_id: &SheetId, to: VersionKind) -> Result<ColorAnswer> {
    ops::grade_versions::copy_all(p, sheet_id, to)?;
    Ok(ColorAnswer::GradeVersionCopy)
}

fn grade_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: u32,
    extract: bool,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade::remove(p, sheet_id, &of, node, extract)?;
    Ok(ColorAnswer::GradeRemove)
}

fn grade_connect(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeConnect,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, &params.target, playhead)?;
    ops::grade::connect(
        p,
        sheet_id,
        &of,
        (params.node, params.input),
        (params.from, params.key, params.output),
    )?;
    Ok(ColorAnswer::GradeConnect)
}

fn grade_input_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: u32,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade::remove_input(p, sheet_id, &of, node)?;
    Ok(ColorAnswer::GradeInputRemove)
}

fn grade_alpha_add(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::GradeClipTarget,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade::alpha_output(p, sheet_id, &of, true)?;
    Ok(ColorAnswer::GradeAlphaAdd)
}

fn grade_alpha_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::GradeClipTarget,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade::alpha_output(p, sheet_id, &of, false)?;
    Ok(ColorAnswer::GradeAlphaRemove)
}

fn grade_paste(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTargets,
    node: u32,
    settings: Option<&CopiedNode>,
    fps: Option<Rational>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let (sheet, of) = targets_of(p, sheet_id, target, playhead)?;
    let sheet_id = &sheet;
    let settings = settings
        .cloned()
        .ok_or_else(|| Error::usage("give `settings`: the clipboard has no node"))?;
    ops::grade::paste(p, sheet_id, &of, node, &Copied::sent(settings, fps, p))?;
    Ok(ColorAnswer::GradePaste)
}

fn grade_share(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: u32,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    Ok(ColorAnswer::GradeShare {
        shared: ops::shared::share(p, sheet_id, &of, node)?,
    })
}

fn grade_unshare(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::GradeTimelineTarget,
    node: u32,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::shared::unshare(p, sheet_id, &of, node)?;
    Ok(ColorAnswer::GradeUnshare)
}

fn grade_shared_add(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: u32,
    shared: u64,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    Ok(ColorAnswer::GradeSharedAdd {
        node: ops::shared::add(p, sheet_id, &of, node, shared)?,
    })
}

fn grade_shared_delete(p: &mut Project, shared: u64) -> Result<ColorAnswer> {
    ops::shared::remove(p, shared)?;
    Ok(ColorAnswer::GradeSharedDelete)
}

fn grade_ripple(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeRipple,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let layer = params.layer.unwrap_or(1);
    let from_id = resolve_clip(p, sheet_id, &params.clip, playhead)?;
    let ids = match (params.group, &params.clips) {
        (true, Some(_)) => {
            return Err(Error::usage("give `clips` or `group`, not both"));
        }
        (false, None) => return Err(Error::usage("give `clips` or set `group`")),
        (true, None) => lookup::color_groups::peers(p, sheet_id, from_id)?,
        (false, Some(refs)) => resolve_clips(p, sheet_id, &refs.to_vec(), playhead)?,
    };
    let from = GradeOf::Clip(from_id, layer);
    let to: Vec<GradeOf> = ids.into_iter().map(|id| GradeOf::Clip(id, layer)).collect();
    let before = Copied::sent(params.before.clone(), params.fps, p);
    Ok(ColorAnswer::GradeRipple {
        clips: ops::ripple::ripple(p, sheet_id, &from, params.node, &before, &to)?,
    })
}

fn grade_append_node(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    layer: Option<usize>,
    node: u32,
    clips: &OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let layer = layer.unwrap_or(1);
    let from = GradeOf::Clip(resolve_clip(p, sheet_id, clip, playhead)?, layer);
    let to: Vec<GradeOf> = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?
        .into_iter()
        .map(|id| GradeOf::Clip(id, layer))
        .collect();
    ops::grade::append_node(p, sheet_id, &from, node, &to)?;
    Ok(ColorAnswer::GradeAppendNode)
}

fn grade_apply(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeApply,
    playhead: Option<i64>,
    now_ms: u64,
) -> Result<ColorAnswer> {
    let GradeApply {
        from,
        prior,
        grade,
        fps,
        clips,
        level,
        exact,
    } = params;
    let grade = grade.clone().map(|g| Copied::sent(g, *fps, p));
    let at = || playhead.ok_or_else(|| Error::usage("give `clips`: there is no playhead"));
    if *exact {
        if from.is_some() || prior.is_some() {
            return Err(Error::usage(
                "give `grade` with `exact`, not `from` or `prior`",
            ));
        }
        let g = grade.ok_or_else(|| Error::usage("give `grade` with `exact`"))?;
        match level {
            GradeLevel::Timeline => {
                if clips.is_some() {
                    return Err(Error::usage("give `clips` or `timeline`, not both"));
                }
                let g = g.onto(p, None);
                ops::grade::store(p, sheet_id, &GradeOf::Timeline, &g)?;
                return Ok(ColorAnswer::GradeApply { clips: Vec::new() });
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
                return Ok(ColorAnswer::GradeApply { clips: to });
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
                return Ok(ColorAnswer::GradeApply { clips: to });
            }
        }
    }
    if *level != GradeLevel::Clip {
        return Err(Error::usage("`level` requires `exact`"));
    }
    let (given, to) = match (prior, clips) {
        (Some(_), Some(_)) => {
            return Err(Error::usage("give `prior` or `clips`, not both"));
        }
        (Some(back @ 1..=2), None) => {
            let (from, to) = ops::clip_filter::prior(p, sheet_id, at()?, *back, now_ms)?;
            (Some(ops::grade::copy_whole(p, sheet_id, from)?), vec![to])
        }
        (Some(_), None) => return Err(Error::usage("give `prior` 1 or 2")),
        (None, Some(refs)) => (None, resolve_clips(p, sheet_id, &refs.to_vec(), playhead)?),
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
    Ok(ColorAnswer::GradeApply { clips: to })
}

fn grade_cleanup(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    area: Option<[[f64; 2]; 2]>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade::cleanup(p, sheet_id, &of, area)?;
    Ok(ColorAnswer::GradeCleanup)
}

fn grade_swap(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: u32,
    with: u32,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade::swap(p, sheet_id, &of, node, with)?;
    Ok(ColorAnswer::GradeSwap)
}

fn grade_sizing_set(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &Option<ClipRef>,
    at: Option<&TimeSpec>,
    change: &GradeSizingChange,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let id = sizing_clip(p, sheet_id, clip, (false, None, None, None), playhead)?;
    let at = time_or_playhead(p, sheet_id, at, playhead)?;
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
    Ok(ColorAnswer::GradeSizingSet)
}

fn grade_keys_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeKeysAdd,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let GradeKeysAdd {
        target,
        node,
        at,
        kind,
        edl,
    } = params;
    if target.sizing {
        let id = keys_sizing(p, sheet_id, target, *node, playhead)?;
        if *edl {
            return Err(Error::usage("`edl` takes no `sizing`"));
        }
        let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?
            .ok_or_else(|| Error::usage("give `at`: there is no playhead"))?;
        let frame = ops::input_sizing::add_key(p, sheet_id, id, at, *kind)?;
        return Ok(ColorAnswer::GradeKeysAdd(
            vidcut_commands::GradeKeysAddAnswer::Sizing {
                frame,
                sizing: true,
            },
        ));
    }
    let of = target_of(p, sheet_id, target, playhead)?;
    if *edl && target.window.is_some() {
        return Err(Error::usage("`edl` takes no `window`"));
    }
    if *edl {
        if of != GradeOf::Timeline {
            return Err(Error::usage(
                "`edl` marks go on the timeline grade: give `timeline`",
            ));
        }
        if at.is_some() || *kind != GradeKeyKind::default() {
            return Err(Error::usage("`edl` takes no `at` or `kind`"));
        }
        let (frames, nodes) = ops::grade_keys::add_marks(p, sheet_id, *node)?;
        return Ok(ColorAnswer::GradeKeysAdd(
            vidcut_commands::GradeKeysAddAnswer::Marks { frames, nodes },
        ));
    }
    let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?
        .ok_or_else(|| Error::usage("give `at`: there is no playhead"))?;
    let (frame, nodes) = ops::grade_keys::add(p, sheet_id, &of, (*node, target.window), at, *kind)?;
    Ok(ColorAnswer::GradeKeysAdd(
        vidcut_commands::GradeKeysAddAnswer::Keys { frame, nodes },
    ))
}

fn grade_keys_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeKeysSet,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let GradeKeysSet {
        target,
        node,
        frames,
        at,
        kind,
        start,
        end,
    } = params;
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
            ops::grade_keys::set(p, sheet_id, &of, (*node, target.window), &pick, &change)?;
        }
    }
    Ok(ColorAnswer::GradeKeysSet)
}

fn grade_keys_move(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeKeysMove,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let GradeKeysMove {
        target,
        node,
        frames,
        at,
        by,
        to,
    } = params;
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
            ops::grade_keys::shift(p, sheet_id, &of, (*node, target.window), &pick, (*by, to))?;
        }
    }
    Ok(ColorAnswer::GradeKeysMove)
}

fn grade_keys_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeKeysRemove,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let GradeKeysRemove {
        target,
        node,
        frames,
        at,
        edl,
    } = params;
    if target.sizing {
        let id = keys_sizing(p, sheet_id, target, *node, playhead)?;
        if *edl {
            return Err(Error::usage("`edl` takes no `sizing`"));
        }
        let pick = key_pick(p, sheet_id, frames, at, playhead)?;
        ops::input_sizing::remove_keys(p, sheet_id, id, &pick)?;
        return Ok(ColorAnswer::GradeKeysRemove);
    }
    let of = target_of(p, sheet_id, target, playhead)?;
    if *edl {
        if frames.is_some() || at.is_some() || target.window.is_some() {
            return Err(Error::usage("`edl` takes no `frames`, `at` or `window`"));
        }
        ops::grade_keys::remove_marks(p, sheet_id, &of, *node)?;
        return Ok(ColorAnswer::GradeKeysRemove);
    }
    let pick = key_pick(p, sheet_id, frames, at, playhead)?;
    ops::grade_keys::remove(p, sheet_id, &of, (*node, target.window), &pick)?;
    Ok(ColorAnswer::GradeKeysRemove)
}

fn grade_window_add(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    node: u32,
    shape: WindowKind,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    let window = ops::grade_windows::add(p, sheet_id, &of, node, shape)?;
    Ok(ColorAnswer::GradeWindowAdd { window })
}

fn grade_window_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeWindowSet,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let GradeWindowSet {
        target,
        node,
        window,
        at,
        frame_mode,
        change,
    } = params;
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
        true => ops::grade_windows::set_frame(p, sheet_id, &of, (*node, *window), &change, at)?,
        false => ops::grade_windows::set(p, sheet_id, &of, (*node, *window), &change, at)?,
    }
    Ok(ColorAnswer::GradeWindowSet)
}

fn grade_window_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    slot: (u32, usize),
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade_windows::remove(p, sheet_id, &of, slot.0, slot.1)?;
    Ok(ColorAnswer::GradeWindowRemove)
}

fn grade_window_track_set(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::GradeTimelineTarget,
    slot: (u32, usize),
    track: &WindowTrack,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    ops::grade_windows::track(p, sheet_id, &of, slot, Some(track))?;
    Ok(ColorAnswer::GradeWindowTrackSet)
}

fn grade_window_move_add(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::GradeTimelineTarget,
    slot: (u32, usize),
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    let at = time_or_playhead(p, sheet_id, at, playhead)?;
    ops::grade_windows::move_add(p, sheet_id, &of, slot, at)?;
    Ok(ColorAnswer::GradeWindowMoveAdd)
}

fn grade_window_move_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::GradeTimelineTarget,
    slot: (u32, usize),
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    let at = time_or_playhead(p, sheet_id, at, playhead)?;
    ops::grade_windows::move_remove(p, sheet_id, &of, slot, at)?;
    Ok(ColorAnswer::GradeWindowMoveRemove)
}

fn grade_window_track_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::GradeTimelineTarget,
    slot: (u32, usize),
    frames: Option<[i64; 2]>,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    match frames {
        Some(f) => ops::grade_windows::track_cut(p, sheet_id, &of, slot, f)?,
        None => ops::grade_windows::track(p, sheet_id, &of, slot, None)?,
    }
    Ok(ColorAnswer::GradeWindowTrackClear)
}

fn grade_window_track_run(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    match dry_run {
        true => {
            window_run(p, sheet_id, request, playhead)?;
            Ok(ColorAnswer::GradeWindowTrackRun(None))
        }
        false => Ok(ColorAnswer::GradeWindowTrackRun(Some(window_tracked(
            p, sheet_id, request, calc, playhead,
        )?))),
    }
}

fn grade_window_convert(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &GradeTarget,
    slot: (u32, usize),
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, target, playhead)?;
    Ok(ColorAnswer::GradeWindowConvert {
        window: ops::grade_windows::convert(p, sheet_id, &of, slot.0, slot.1)?,
    })
}

fn grade_window_paste(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GradeWindowPaste,
    playhead: Option<i64>,
) -> Result<ColorAnswer> {
    let of = target_of(p, sheet_id, &params.target, playhead)?;
    let at = time_or_playhead(p, sheet_id, params.at.as_ref(), playhead)?;
    let copied = params
        .settings
        .as_ref()
        .ok_or_else(|| Error::usage("give `settings`, a window from `grade.window.copy`"))?;
    let to = ops::grade_windows::paste(
        p,
        sheet_id,
        &of,
        params.node,
        (params.window, params.append),
        copied,
        at,
    )?;
    Ok(ColorAnswer::GradeWindowPaste { window: to })
}

fn run_mask_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    let edit = mask_edit(
        p,
        sheet_id,
        request,
        playhead,
        &|n| calc.known.masks.has(n),
        &|n| calc.known.masks.get(n),
    )?;
    if !dry_run {
        for need in &edit.needs {
            mask_made_calc(p, calc, need)?;
        }
    }
    ops::grade_masks::put(p, sheet_id, &edit.of, edit.n, edit.mask)?;
    Ok(edit.out)
}

fn grade_mask_click(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    run_mask_edit(p, sheet_id, request, calc, playhead, dry_run)
}

fn grade_mask_paint(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    run_mask_edit(p, sheet_id, request, calc, playhead, dry_run)
}

fn grade_mask_set(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    run_mask_edit(p, sheet_id, request, calc, playhead, dry_run)
}

fn grade_mask_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    run_mask_edit(p, sheet_id, request, calc, playhead, dry_run)
}

fn grade_mask_track(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    let edit = mask_track(p, sheet_id, request, playhead, &|n| calc.known.masks.has(n))?;
    if !dry_run {
        for need in &edit.needs {
            mask_made_calc(p, calc, need)?;
        }
        if let Some(need) = &edit.need {
            mask_tracked_calc(p, calc, need)?;
        }
    }
    ops::grade_masks::put(p, sheet_id, &edit.of, edit.n, edit.mask)?;
    Ok(edit.out)
}

fn grade_mask_retrack(
    p: &mut Project,
    sheet_id: &SheetId,
    download: bool,
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<ColorAnswer> {
    let mut after = p.clone();
    let (frames, needs) =
        mask_retrack(&mut after, sheet_id, download, &|n| calc.known.masks.has(n))?;
    if !dry_run {
        for need in &needs {
            mask_tracked_calc(p, calc, need)?;
        }
    }
    *p = after;
    Ok(ColorAnswer::GradeMaskRetrack { frames })
}

fn group_word(group: Option<GroupGrade>) -> Option<&'static str> {
    match group {
        Some(GroupGrade::Pre) => Some("Pre-Clip"),
        Some(GroupGrade::Post) => Some("Post-Clip"),
        None => None,
    }
}

fn kind_word(kind: Option<VersionKind>) -> &'static str {
    match kind {
        Some(VersionKind::Local) => "local ",
        Some(VersionKind::Remote) => "remote ",
        None => "",
    }
}

fn printer_color(color: PrinterColor) -> &'static str {
    match color {
        PrinterColor::Red => "red",
        PrinterColor::Green => "green",
        PrinterColor::Blue => "blue",
        PrinterColor::Master => "master",
        PrinterColor::Cyan => "cyan",
        PrinterColor::Magenta => "magenta",
        PrinterColor::Yellow => "yellow",
    }
}

pub(crate) fn describe(d: &Words<'_>, sheet_id: &SheetId, cmd: &ColorCommand) -> String {
    let target_desc = |timeline: bool, clip: Option<&ClipRef>| match timeline {
        true => "the timeline grade".into(),
        false => format!(
            "the grade of {}",
            d.clips(
                sheet_id,
                clip.into_iter().cloned().collect::<Vec<_>>().as_slice()
            )
        ),
    };
    let targets_clips = |t: &GradeTargets| t.clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
    match cmd {
        ColorCommand::GradeMaskRetrack { .. } => "Track the red frames of the Magic Masks".into(),
        ColorCommand::GradeSet(GradeSet { target, .. }) => {
            let clips = targets_clips(target);
            if target.timeline {
                "Change the timeline grade".into()
            } else if let Some(g) = group_word(target.group) {
                format!(
                    "Change the {g} grade of the color group of {}",
                    d.clips(sheet_id, &clips)
                )
            } else {
                format!("Change the grade of {}", d.clips(sheet_id, &clips))
            }
        }
        ColorCommand::GradeSizingSet { clip, .. } => {
            let ids: Vec<ClipRef> = clip.as_ref().into_iter().cloned().collect();
            format!("Change the Input Sizing of {}", d.clips(sheet_id, &ids))
        }
        ColorCommand::GradeKeysAdd(GradeKeysAdd { target, edl, .. }) => {
            if target.sizing {
                let ids: Vec<ClipRef> = target.clip.as_ref().into_iter().cloned().collect();
                format!(
                    "Add an Input Sizing keyframe to {}",
                    d.clips(sheet_id, &ids)
                )
            } else if *edl {
                format!(
                    "Add EDL marks to {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            } else if target.window.is_some() {
                format!(
                    "Add a keyframe to a window of {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            } else {
                format!(
                    "Add a keyframe to {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            }
        }
        ColorCommand::GradeKeysSet(GradeKeysSet { target, .. }) => {
            if target.sizing {
                let ids: Vec<ClipRef> = target.clip.as_ref().into_iter().cloned().collect();
                format!(
                    "Change Input Sizing keyframes of {}",
                    d.clips(sheet_id, &ids)
                )
            } else if target.window.is_some() {
                format!(
                    "Change keyframes of a window of {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            } else {
                format!(
                    "Change keyframes of {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            }
        }
        ColorCommand::GradeKeysMove(GradeKeysMove { target, .. }) => {
            if target.sizing {
                let ids: Vec<ClipRef> = target.clip.as_ref().into_iter().cloned().collect();
                format!("Move Input Sizing keyframes of {}", d.clips(sheet_id, &ids))
            } else if target.window.is_some() {
                format!(
                    "Move keyframes of a window of {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            } else {
                format!(
                    "Move keyframes of {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            }
        }
        ColorCommand::GradeKeysRemove(GradeKeysRemove { target, edl, .. }) => {
            if target.sizing {
                let ids: Vec<ClipRef> = target.clip.as_ref().into_iter().cloned().collect();
                format!(
                    "Remove Input Sizing keyframes of {}",
                    d.clips(sheet_id, &ids)
                )
            } else if *edl {
                format!(
                    "Remove the EDL marks of {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            } else if target.window.is_some() {
                format!(
                    "Remove keyframes of a window of {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            } else {
                format!(
                    "Remove keyframes of {}",
                    target_desc(target.timeline, target.clip.as_ref())
                )
            }
        }
        ColorCommand::GradeClear(GradeClear {
            target,
            all_layers,
            palette,
            auto_color,
            ..
        }) => {
            let clips = targets_clips(target);
            match palette {
                Some(GradePalette::Sizing) => {
                    format!("Reset the Input Sizing of {}", d.clips(sheet_id, &clips))
                }
                Some(GradePalette::CameraRaw) => {
                    format!("Reset Camera Raw of {}", d.clips(sheet_id, &clips))
                }
                Some(GradePalette::Effects) if target.timeline => {
                    "Reset the effect of the timeline grade".into()
                }
                Some(GradePalette::Effects) if group_word(target.group).is_some() => {
                    format!(
                        "Reset the effect of the {} grade of the color group of {}",
                        group_word(target.group).unwrap_or_default(),
                        d.clips(sheet_id, &clips)
                    )
                }
                Some(GradePalette::Effects) => {
                    format!("Reset the effect of {}", d.clips(sheet_id, &clips))
                }
                _ if *auto_color => {
                    format!("Reset the Auto Color of {}", d.clips(sheet_id, &clips))
                }
                _ if *all_layers => {
                    format!(
                        "Reset all node stack layers of {}",
                        d.clips(sheet_id, &clips)
                    )
                }
                _ if target.timeline => "Reset the timeline grade".into(),
                _ if group_word(target.group).is_some() => format!(
                    "Reset the {} grade of the color group of {}",
                    group_word(target.group).unwrap_or_default(),
                    d.clips(sheet_id, &clips)
                ),
                _ => format!("Reset the grade of {}", d.clips(sheet_id, &clips)),
            }
        }
        ColorCommand::GradeAutoColor { target, .. } => {
            let ids: Vec<ClipRef> = target.clip.as_ref().into_iter().cloned().collect();
            format!("Auto Color on {}", d.clips(sheet_id, &ids))
        }
        ColorCommand::GradeQualifierPick(GradeQualifierPick { target, .. }) => {
            let ids: Vec<ClipRef> = target.clip.as_ref().into_iter().cloned().collect();
            format!("Pick the qualifier range of {}", d.clips(sheet_id, &ids))
        }
        ColorCommand::GalleryGrab { at, memory, .. } => match memory {
            Some(m) => format!("Save Memory {m} at {}", d.time(sheet_id, at.as_ref())),
            None => format!("Grab Still at {}", d.time(sheet_id, at.as_ref())),
        },
        ColorCommand::GalleryLabel { still, .. } => format!("Change the label of still {still}"),
        ColorCommand::GalleryMemoryCopy { still, memory } => {
            format!("Copy still {still} to memory {memory}")
        }
        ColorCommand::GalleryMemoryToStill { memory, .. } => {
            format!("Copy memory {memory} to Gallery")
        }
        ColorCommand::GalleryMemoryClear { memory } => format!("Clear memory {memory}"),
        ColorCommand::GalleryMemoryLoad {
            memory,
            clips,
            grade,
            ..
        } => {
            if *grade == GradeLevel::Timeline {
                format!("Load the timeline grade of memory {memory}")
            } else {
                let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
                format!("Load Memory {memory} to {}", d.clips(sheet_id, &ids))
            }
        }
        ColorCommand::GalleryMemoryApply(GalleryMemoryApply {
            memory,
            clips,
            grade,
            layer,
            ..
        }) => {
            if *grade == GradeLevel::Timeline {
                format!("Apply the timeline grade of memory {memory}")
            } else if let Some(layer) = layer {
                let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
                format!(
                    "Apply layer {layer} of memory {memory} to {}",
                    d.clips(sheet_id, &ids)
                )
            } else {
                let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
                format!(
                    "Apply the grade of memory {memory} to {}",
                    d.clips(sheet_id, &ids)
                )
            }
        }
        ColorCommand::GalleryMove { stills, album } => match stills.to_vec().as_slice() {
            [one] => format!("Move still {one} to album {album}"),
            many => format!("Move {} stills to album {album}", many.len()),
        },
        ColorCommand::GalleryImport { paths, .. } => match paths.to_vec().len() {
            1 => "Import still".into(),
            n => format!("Import {n} stills"),
        },
        ColorCommand::GalleryExport(_) => "Export stills".into(),
        ColorCommand::GalleryAlbumAdd { kind, .. } => match kind {
            AlbumKind::Powergrade => "Add PowerGrade Album".into(),
            AlbumKind::Still => "Add Still Album".into(),
        },
        ColorCommand::ColorGroupAdd { clips, .. } => {
            format!(
                "Add {} into a new color group",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        ColorCommand::ColorGroupAssign { clips, group } => format!(
            "Assign {} to color group {group}",
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::ColorGroupUnassign { clips } => {
            format!(
                "Remove {} from its color group",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        ColorCommand::ColorGroupRename { group, .. } => format!("Rename color group {group}"),
        ColorCommand::ColorGroupRemove { group } => format!("Delete color group {group}"),
        ColorCommand::ColorGroupCollapse { clips } => format!(
            "Collapse the group grades of {}",
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::ColorGroupVersionAdd { group, .. } => {
            format!("Add a version to color group {group}")
        }
        ColorCommand::ColorGroupVersionLoad { group, version } => {
            format!("Load version {version} of color group {group}")
        }
        ColorCommand::ColorGroupVersionRename { group, version, .. } => {
            format!("Rename version {version} of color group {group}")
        }
        ColorCommand::ColorGroupVersionRemove { group, version } => match version {
            None => format!("Delete the other versions of color group {group}"),
            Some(n) => format!("Delete version {n} of color group {group}"),
        },
        ColorCommand::ColorGroupVersionNext { group } => {
            format!("Load the next version of color group {group}")
        }
        ColorCommand::ColorGroupVersionPrevious { group } => {
            format!("Load the previous version of color group {group}")
        }
        ColorCommand::GradeVersionAdd { clips, kind, .. } => format!(
            "Add a {}grade version to {}",
            kind_word(*kind),
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::GradeVersionLoad {
            clips,
            version,
            kind,
        } => format!(
            "Load {}grade version {version} of {}",
            kind_word(*kind),
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::GradeVersionRename {
            clips,
            version,
            kind,
            ..
        } => format!(
            "Rename {}grade version {version} of {}",
            kind_word(*kind),
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::GradeVersionSet(GradeVersionSet {
            clips,
            version,
            kind,
            ..
        }) => format!(
            "Set the render flags of {}grade version {version} of {}",
            kind_word(*kind),
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::GradeVersionRemove {
            clips,
            version,
            kind,
        } => {
            let ids = clips.to_vec();
            match version {
                None => format!(
                    "Delete the other {}grade versions of {}",
                    kind_word(*kind),
                    d.clips(sheet_id, &ids)
                ),
                Some(n) => format!(
                    "Delete {}grade version {n} of {}",
                    kind_word(*kind),
                    d.clips(sheet_id, &ids)
                ),
            }
        }
        ColorCommand::GradeVersionNext { clips } => format!(
            "Load the next grade version of {}",
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::GradeVersionPrevious { clips } => format!(
            "Load the previous grade version of {}",
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::GradeVersionRemoveUnused { clips } => format!(
            "Delete the unused grade versions of {}",
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::GradeVersionToLocal { clips, .. } => format!(
            "Copy a remote grade version of {} to local",
            d.clips(sheet_id, &clips.to_vec())
        ),
        ColorCommand::GradeVersionUse { kind } => match kind {
            VersionKind::Remote => "Use remote grades".to_string(),
            VersionKind::Local => "Use local grades".to_string(),
        },
        ColorCommand::GradeVersionCopy { to } => match to {
            VersionKind::Remote => "Copy local grades to remote".to_string(),
            VersionKind::Local => "Copy remote grades to local".to_string(),
        },
        ColorCommand::GalleryAlbumRename { album, .. } => format!("Rename album {album}"),
        ColorCommand::GalleryAlbumRemove { album } => format!("Remove album {album}"),
        ColorCommand::GalleryRemove { stills } => match stills.to_vec().as_slice() {
            [one] => format!("Delete still {one}"),
            many => format!("Delete {} stills", many.len()),
        },
        ColorCommand::GalleryApply(GalleryApply {
            still,
            clips,
            grade,
            layer,
            ..
        }) => {
            if *grade == GradeLevel::Timeline {
                format!("Apply the timeline grade of still {still}")
            } else if let Some(layer) = layer {
                let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
                format!(
                    "Apply layer {layer} of still {still} to {}",
                    d.clips(sheet_id, &ids)
                )
            } else {
                let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
                format!(
                    "Apply the grade of still {still} to {}",
                    d.clips(sheet_id, &ids)
                )
            }
        }
        ColorCommand::GalleryAppend(GalleryAppend {
            still,
            clips,
            grade,
            compound,
            ..
        }) => {
            if *grade == GradeLevel::Timeline {
                format!("Append the nodes of still {still} to the timeline grade")
            } else if *compound {
                let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
                format!(
                    "Append still {still} as a compound node to {}",
                    d.clips(sheet_id, &ids)
                )
            } else {
                let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
                format!(
                    "Append the nodes of still {still} to {}",
                    d.clips(sheet_id, &ids)
                )
            }
        }
        ColorCommand::GradePaste { target, .. } => {
            if target.timeline {
                "Paste a node into the timeline grade".into()
            } else {
                format!(
                    "Paste a node into the grade of {}",
                    d.clips(sheet_id, &targets_clips(target))
                )
            }
        }
        ColorCommand::GradeShare { target, .. } => {
            let ids: Vec<ClipRef> = target.clip.as_ref().into_iter().cloned().collect();
            format!(
                "Save a node of {} as a shared node",
                d.clips(sheet_id, &ids)
            )
        }
        ColorCommand::GradeUnshare { target, .. } => {
            let ids: Vec<ClipRef> = target.clip.as_ref().into_iter().cloned().collect();
            format!(
                "Convert a shared node of {} to a corrector",
                d.clips(sheet_id, &ids)
            )
        }
        ColorCommand::GradeSharedAdd { target, shared, .. } => {
            let ids: Vec<ClipRef> = target.clip.as_ref().into_iter().cloned().collect();
            format!("Add shared node {shared} to {}", d.clips(sheet_id, &ids))
        }
        ColorCommand::GradeSharedDelete { shared } => format!("Delete shared node {shared}"),
        ColorCommand::GradeRipple(GradeRipple { group: true, .. }) => {
            "Ripple Node Changes to Current Group".into()
        }
        ColorCommand::GradeRipple(GradeRipple {
            clips,
            group: false,
            ..
        }) => {
            let list = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
            format!("Ripple Node Changes to {}", d.clips(sheet_id, &list))
        }
        ColorCommand::GradeAppendNode { clips, .. } => {
            format!("Append Node to {}", d.clips(sheet_id, &clips.to_vec()))
        }
        ColorCommand::GradeApply(GradeApply { prior: Some(1), .. }) => {
            "Apply Grade From One Clip Prior".into()
        }
        ColorCommand::GradeApply(GradeApply { prior: Some(2), .. }) => {
            "Apply Grade From Two Clips Prior".into()
        }
        ColorCommand::GradeApply(GradeApply { clips: None, .. }) => "Apply Grade".into(),
        ColorCommand::GradeApply(GradeApply {
            clips: Some(clips), ..
        }) => format!("Apply Grade to {}", d.clips(sheet_id, &clips.to_vec())),
        ColorCommand::GradeAdd(GradeNodeAdd { target, .. }) => {
            format!(
                "Add a node to {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeRemove { target, .. } => {
            format!(
                "Remove a node from {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeConnect(GradeConnect { target, .. }) => {
            format!(
                "Link the nodes of {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeInputRemove { target, .. } => format!(
            "Remove a mixer input from {}",
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GradeAlphaAdd { target, .. } => format!(
            "Add an Alpha Output to {}",
            target_desc(false, target.clip.as_ref())
        ),
        ColorCommand::GradeAlphaRemove { target, .. } => format!(
            "Remove the Alpha Output of {}",
            target_desc(false, target.clip.as_ref())
        ),
        ColorCommand::GradeSwap { target, .. } => {
            format!(
                "Swap two nodes of {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeCleanup { target, .. } => {
            format!(
                "Clean up the nodes of {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeWindowAdd { target, .. } => {
            format!(
                "Add a window to {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeWindowSet(GradeWindowSet {
            target, frame_mode, ..
        }) => format!(
            "{} {}",
            if *frame_mode {
                "Change a window on one frame of"
            } else {
                "Change a window of"
            },
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GradeWindowMoveAdd { target, .. } => format!(
            "Add a Frame mode keyframe to a window of {}",
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GradeWindowMoveRemove { target, .. } => format!(
            "Delete a Frame mode keyframe of a window of {}",
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GradeWindowRemove { target, .. } => {
            format!(
                "Remove a window from {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeWindowConvert { target, .. } => format!(
            "Turn a window into a curve in {}",
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GradeWindowPaste(GradeWindowPaste { target, .. }) => {
            format!(
                "Paste a window into {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeWindowTrackSet { target, .. } => {
            format!(
                "Track a window of {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeWindowTrackClear { target, frames, .. } => format!(
            "{} {}",
            if frames.is_some() {
                "Clear frames of the track of a window of"
            } else {
                "Clear the track of a window of"
            },
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GradeWindowTrackRun(vidcut_commands::GradeWindowTrackRun {
            clip, ..
        }) => {
            format!(
                "Run the tracker on a window of {}",
                target_desc(false, clip.as_ref())
            )
        }
        ColorCommand::GradeMaskClick(vidcut_commands::GradeMaskClick {
            target, negative, ..
        }) => format!(
            "{} {}",
            if *negative {
                "Take a part away from the Magic Mask of"
            } else {
                "Add to the Magic Mask of"
            },
            target_desc(false, target.clip.as_ref())
        ),
        ColorCommand::GradeMaskPaint(vidcut_commands::GradeMaskPaint {
            target, subtract, ..
        }) => format!(
            "{} {}",
            if *subtract {
                "Paint a part away from the Magic Mask of"
            } else {
                "Paint on the Magic Mask of"
            },
            target_desc(false, target.clip.as_ref())
        ),
        ColorCommand::GradeMaskSet { target, reset, .. } => format!(
            "{} {}",
            if *reset {
                "Reset the Mask Settings of"
            } else {
                "Change the Magic Mask of"
            },
            target_desc(false, target.clip.as_ref())
        ),
        ColorCommand::GradeMaskClear(vidcut_commands::GradeMaskClear {
            target, click, at, ..
        }) => {
            let verb = if click.is_some() {
                "Delete a Magic Mask click of"
            } else if at.is_some() {
                "Delete the Magic Mask clicks and strokes of a frame of"
            } else {
                "Clear the Magic Mask of"
            };
            format!("{verb} {}", target_desc(false, target.clip.as_ref()))
        }
        ColorCommand::GradeMaskTrack { target, .. } => {
            format!(
                "Track the Magic Mask of {}",
                target_desc(false, target.clip.as_ref())
            )
        }
        ColorCommand::GradeEffectAdd { target, .. } => {
            format!(
                "Add an effect to {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeEffectSet { target, .. } => {
            format!(
                "Change an effect of {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeEffectKey { target, .. } => format!(
            "Change an effect keyframe of {}",
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GradeEffectReset { target, .. } => {
            format!(
                "Reset an effect of {}",
                target_desc(target.timeline, target.clip.as_ref())
            )
        }
        ColorCommand::GradeEffectRemove { target, .. } => format!(
            "Remove an effect from {}",
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GradePrinter(GradePrinter {
            target,
            color,
            points,
            ..
        }) => {
            let dest = if target.timeline {
                "the timeline grade".into()
            } else {
                d.clips(sheet_id, &targets_clips(target))
            };
            format!(
                "Printer points {} {:+} on {dest}",
                printer_color(*color),
                points
            )
        }
        ColorCommand::GradeGet { target, .. } => format!(
            "Show {}",
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GradeCopy { target, node } => match node {
            Some(_) => format!(
                "Copy a node of {}",
                target_desc(target.timeline, target.clip.as_ref())
            ),
            None => format!(
                "Copy {}",
                target_desc(target.timeline, target.clip.as_ref())
            ),
        },
        ColorCommand::GradeWindowCopy { target, .. } => format!(
            "Copy a window of {}",
            target_desc(target.timeline, target.clip.as_ref())
        ),
        ColorCommand::GalleryGet {} => "List Gallery stills".into(),
        ColorCommand::GalleryAlbumList {} => "List Gallery albums".into(),
        ColorCommand::ColorGroupGet {} => "List color groups".into(),
        ColorCommand::GalleryMemoryList {} => "List Gallery memories".into(),
    }
}
