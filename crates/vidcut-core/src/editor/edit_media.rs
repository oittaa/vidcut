use std::collections::HashSet;
use vidcut_project::model::{MediaId, SheetId};

use serde_json::{Value, json};

use crate::transcripts;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, MediaCommand, ProjectCommand, Request, TimelineCommand};
use vidcut_edit::ops::{self};
use vidcut_project::conform::Retimed;
use vidcut_project::model::{ClipId, Media, Project, TrackView, WordsChange};
use vidcut_project::time::{Rational, TimeContext};
use vidcut_project::transcript::{self};

use super::import::*;
use super::media::*;
use super::resolve::*;
use super::speech::*;
use super::*;
use vidcut_project::lookup;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    _pg: &mut vidcut_project::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let mut matched = true;
    let out = (|| -> Result<Value> {
        Ok(match request {
            Request::Project(ProjectCommand::ProjectSet(set)) => {
                let open = (p.open_sheet(), p.fps());
                let retimed = project_set(p, set, env)?;
                if set.download && !dry_run {
                    let ids: Vec<ClipId> = p.tracks(sheet_id).every_clip().map(|c| c.id).collect();
                    ready_retimes(env, p, sheet_id, &ids)?;
                    let media = p.files_played(
                        (p.tracks(sheet_id).iter().flat_map(TrackView::every_clip)).map(|c| c.clip),
                    );
                    let set = lookup::UpscaleSet::default();
                    for upscaler in lookup::ai_upscalers(p, &media, &set) {
                        env.ai_upscaler(upscaler, true)?;
                    }
                }
                rate_answer(p, open, retimed, playhead)
            }
            Request::Media(MediaCommand::MediaAdd(vidcut_commands::MediaAdd {
                paths,
                bin,
                sequence,
                fps,
                matte,
            })) => {
                if fps.is_some() && !sequence {
                    return Err(Error::usage(
                        "fps is the frame rate of image sequences: add them with sequence",
                    ));
                }
                matte_target(p, matte.as_ref(), bin.is_some())?;
                let (mut ids, mut named) = (Vec::new(), HashSet::new());
                let mut files = PoolFiles::of(p);
                for path in paths {
                    let probed = match sequence {
                        true => env.probe_sequence(path, fps.unwrap_or(p.fps()))?,
                        false => env.probe(path)?,
                    };
                    if matte.is_some() && probed.info.video.is_none() {
                        return Err(Error::invalid(format!(
                            "{} has no pictures to be a matte",
                            path.display()
                        )));
                    }
                    let still = still_secs(p, sheet_id, env)?;
                    let (id, subclips) =
                        add_media(p, sheet_id, &mut files, (probed, matte.as_ref()), still);
                    for id in std::iter::once(id).chain(subclips) {
                        if named.insert(id) {
                            ids.push(id);
                        }
                    }
                }
                if let Some(bin) = bin {
                    ops::move_media(p, &pool_items(&ids), bin)?;
                }
                json!({ "media": ids })
            }
            Request::Media(MediaCommand::MediaAddFolder {
                path,
                bin,
                sequence,
                fps,
            }) => {
                if fps.is_some() && !sequence {
                    return Err(Error::usage(
                        "fps is the frame rate of image sequences: add them with sequence",
                    ));
                }
                let parent = bin.clone().unwrap_or_default();
                if !ops::has_bin(p, &parent) {
                    return Err(Error::not_found(format!(
                        "no bin {parent:?}; add it with bins.add"
                    )));
                }
                let folder = env.read_folder(path)?;
                let name = folder.name().trim().to_string();
                if name.is_empty() {
                    return Err(Error::usage(format!(
                        "{} has no name to give its bin",
                        path.display()
                    )));
                }
                let top = match parent.is_empty() {
                    true => name,
                    false => format!("{parent}/{name}"),
                };
                let mut out = FolderImport {
                    sequence: *sequence,
                    fps: *fps,
                    ..FolderImport::default()
                };
                let mut files = PoolFiles::of(p);
                add_folder(p, sheet_id, env, &mut files, &folder, &top, &mut out)?;
                if out.media.is_empty() {
                    return Err(Error::media(no_media(path, &out.skipped)));
                }
                json!({ "bin": top, "media": out.media, "skipped": out.skipped })
            }
            Request::Media(MediaCommand::MediaMove { media, bin }) => {
                ops::move_media(p, &media.to_vec(), bin)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::TimelineNew(new)) => {
                json!({ "id": ops::timelines::new(p, new)? })
            }
            Request::Timeline(TimelineCommand::TimelineOpen { timeline }) => {
                json!({ "id": ops::timelines::open(p, timeline)? })
            }
            Request::Timeline(TimelineCommand::TimelineRename { timeline, name }) => {
                ops::timelines::rename(p, timeline, name)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::TimelineDuplicate { timeline }) => {
                json!({ "id": ops::timelines::duplicate(p, timeline.as_ref())? })
            }
            Request::Timeline(TimelineCommand::TimelineDelete { timeline }) => {
                let gone = ops::timelines::delete(p, &timeline.to_vec())?;
                json!({ "deleted": gone, "open": p.open_id() })
            }
            Request::Timeline(TimelineCommand::TimelineSet(set)) => {
                let open = (p.open_sheet(), p.fps());
                let id = ops::timelines::chosen(p, set.timeline.as_ref())?;
                let monitor = set
                    .monitor
                    .as_ref()
                    .map(|m| match m {
                        vidcut_commands::TrackOrBusRef::Id(
                            vidcut_project::model::BusOrTrack::Bus(bus),
                        ) => Ok(vidcut_project::model::BusOrTrack::Bus(*bus)),
                        vidcut_commands::TrackOrBusRef::Id(
                            vidcut_project::model::BusOrTrack::Track(track),
                        ) => p
                            .whole_timeline(id)
                            .and_then(|t| {
                                t.sheet
                                    .tracks
                                    .by_id(*track)
                                    .map(|tr| vidcut_project::model::BusOrTrack::Track(tr.id))
                            })
                            .ok_or_else(|| {
                                Error::not_found(format!("no bus or monitored track {m}"))
                            }),
                        vidcut_commands::TrackOrBusRef::Slot(slot) => p
                            .whole_timeline(id)
                            .and_then(|t| t.sheet.tracks.id_of_slot(*slot))
                            .map(vidcut_project::model::BusOrTrack::Track)
                            .ok_or_else(|| {
                                Error::not_found(format!("no bus or monitored track {m}"))
                            }),
                        vidcut_commands::TrackOrBusRef::Name(_) => {
                            Err(Error::not_found(format!("no bus or monitored track {m}")))
                        }
                    })
                    .transpose()?;
                let retimed = ops::timelines::set(p, id, set, monitor, playhead)?;
                rate_answer(p, open, retimed, playhead)
            }
            Request::Edit(EditCommand::CompoundOpen { clip, compound }) => match (clip, compound) {
                (Some(clip), None) => {
                    let id = resolve_any_clip(p, sheet_id, clip, playhead)?;
                    if let Some(cid) = p.any_clip(sheet_id, id).and_then(|c| c.compound())
                        && p.compound(cid)
                            .is_some_and(|k| k.sheet.tracks.is_empty() && k.kept_otio.is_some())
                    {
                        let at = Lookup::default();
                        let mut joined = Joined::kept(p);
                        let _ = unpack_compound(
                            p,
                            sheet_id,
                            cid,
                            env,
                            at,
                            8,
                            &mut joined,
                            &mut Vec::new(),
                        );
                    }
                    ops::compound::open_clip(p, sheet_id, id)?
                }
                (None, Some(compound)) => ops::compound::open_pooled(p, compound)?,
                (None, None) => return Err(Error::usage("give `clip` or `compound`")),
                (Some(_), Some(_)) => {
                    return Err(Error::usage("give `clip` or `compound`, not both"));
                }
            },
            Request::Edit(EditCommand::CompoundClose { to }) => ops::compound::close(p, *to)?,
            Request::Edit(EditCommand::CompoundSet {
                clip,
                compound,
                name,
                start_tc,
            }) => {
                if clip.is_some() && compound.is_some() {
                    return Err(Error::usage("give `clip` or `compound`, not both"));
                }
                let id = match clip {
                    Some(clip) => Some(resolve_clip(p, sheet_id, clip, playhead)?),
                    None => None,
                };
                let target = match (&id, compound) {
                    (Some(id), _) => ops::compound::SetTarget::Clip(*id),
                    (None, Some(compound)) => ops::compound::SetTarget::Pooled(compound),
                    (None, None) => ops::compound::SetTarget::Open,
                };
                ops::compound::set(p, sheet_id, target, name.as_deref(), start_tc.as_ref())?
            }
            Request::Media(MediaCommand::BinsAdd { path }) => {
                ops::add_bin(p, path)?;
                Value::Null
            }
            Request::Media(MediaCommand::BinsRemove { path }) => {
                if path.is_empty() || !ops::has_bin(p, path) {
                    return Err(Error::not_found(format!("no bin {path:?}")));
                }
                let inside = p.pool_media().filter(|m| ops::within(&m.bin, path));
                let media: Vec<MediaId> = inside.map(|m| m.id).collect();
                remove_media(p, &media);
                ops::remove_bin(p, path)?;
                Value::Null
            }
            Request::Media(MediaCommand::BinsRename { path, to }) => {
                ops::rename_bin(p, path, to)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::MulticamCreate(
                vidcut_commands::MulticamCreate {
                    media,
                    sync,
                    name,
                    bin,
                    rows,
                },
            )) => {
                let new = vidcut_edit::multicam::NewGroup {
                    sync: *sync,
                    rows: rows.as_deref(),
                    name: name
                        .clone()
                        .unwrap_or_else(|| format!("Media Sync {}", env.local_stamp())),
                    bin: bin.as_deref().unwrap_or_default(),
                };
                let made = vidcut_edit::multicam::create(p, env, &media.to_vec(), new)?;
                let g = p.group(made.id).expect("just made");
                let mut v = vidcut_edit::multicam::group_json(p, g);
                if !made.unmatched.is_empty() {
                    v["unmatched"] = json!(made.unmatched);
                }
                v
            }
            Request::Timeline(TimelineCommand::MulticamClip(vidcut_commands::MulticamClip {
                media,
                sync,
                full_extents,
                name,
                bin,
                audio,
            })) => {
                let new = vidcut_edit::multicam::NewClip {
                    sync: *sync,
                    full_extents: *full_extents,
                    name: name.as_deref(),
                    bin: bin.as_deref().unwrap_or_default(),
                    audio: *audio,
                };
                let made = vidcut_edit::multicam::new_clip(p, env, &media.to_vec(), new)?;
                let mut v = json!({ "compound": made.id });
                if !made.unmatched.is_empty() {
                    v["unmatched"] = json!(made.unmatched);
                }
                v
            }
            Request::Timeline(TimelineCommand::MulticamCut { angle, at, tracks }) => {
                let at = speed_at(p, sheet_id, at.as_ref(), playhead, "multicam.cut")?;
                json!({ "clips": vidcut_edit::multicam::cut(p, sheet_id, *angle, at, *tracks)? })
            }
            Request::Timeline(TimelineCommand::MulticamSwitch {
                angle,
                clips,
                at,
                tracks,
            }) => {
                let ids = match clips.is_empty() {
                    false => lookup::linked::with_ties(
                        p,
                        sheet_id,
                        &resolve_clips(p, sheet_id, clips, playhead)?,
                    ),
                    true => {
                        let at = speed_at(p, sheet_id, at.as_ref(), playhead, "multicam.switch")?;
                        vidcut_edit::multicam::parts_at(p, sheet_id, at, *tracks)
                    }
                };
                json!({ "clips": vidcut_edit::multicam::switch(p, sheet_id, *angle, ids, *tracks)? })
            }
            Request::Timeline(TimelineCommand::MulticamSmartSwitch(_)) => {
                let asked = super::looks::smart_switch_asked(p, sheet_id, request, playhead);
                let (ids, at, settings) = asked.expect("matched")?;
                json!(ops::smart_switch::apply(
                    p, sheet_id, env, &ids, at, &settings
                )?)
            }
            Request::Timeline(TimelineCommand::MulticamSet { group, rows }) => {
                vidcut_edit::multicam::set_rows(p, *group, rows)?;
                let g = p.group(*group).expect("just set");
                vidcut_edit::multicam::group_json(p, g)
            }
            Request::Timeline(TimelineCommand::MulticamPlace { group, media, at }) => {
                vidcut_edit::multicam::place(p, *group, *media, *at)?;
                let g = p.group(*group).expect("just placed");
                vidcut_edit::multicam::group_json(p, g)
            }
            Request::Timeline(TimelineCommand::MulticamRemove { group }) => {
                vidcut_edit::multicam::remove(p, *group)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::MulticamRename { group, name }) => {
                vidcut_edit::multicam::group_mut(p, *group)?.name = name.clone();
                Value::Null
            }
            Request::Timeline(TimelineCommand::MulticamMove { group, bin }) => {
                vidcut_edit::multicam::move_to_bin(p, *group, bin)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::MulticamPick { media, at }) => {
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                json!(vidcut_edit::multicam::pick(
                    p,
                    sheet_id,
                    *media,
                    need(at, "at")?
                )?)
            }
            Request::Media(MediaCommand::MediaRemove { media }) => {
                let media = media.to_vec();
                for &m in &media {
                    p.pooled(m)
                        .ok_or_else(|| Error::not_found(format!("no media {m}")))?;
                }
                remove_media(p, &media);
                Value::Null
            }
            Request::Media(MediaCommand::MediaRelink {
                media,
                path,
                search,
            }) => relink(
                p,
                sheet_id,
                env,
                media.as_ref(),
                path.as_deref(),
                search,
                dry_run,
            )?,
            Request::Media(MediaCommand::ProxyGenerate { media, width, auto }) => {
                proxy_generate(p, env, media.as_ref(), *width, *auto, dry_run)?
            }
            Request::Media(MediaCommand::ProxyRemove { media }) => {
                proxy_remove(p, env, media.as_ref(), dry_run)?
            }
            Request::Media(MediaCommand::MediaMarksSet(vidcut_commands::MediaMarksSet {
                media,
                compound,
                timeline,
                part,
                mark_in,
                out,
                duration,
            })) => {
                let target = mark_target(p, *media, compound.as_ref(), timeline.as_ref())?;
                let (c, held) = match target {
                    MarkTarget::Compound(id) => {
                        let k = p.pooled_compound(id).expect("found above");
                        (
                            compound_context(p, sheet_id, k, None),
                            k.contents().marks.clone(),
                        )
                    }
                    MarkTarget::Timeline(id) => {
                        let c = timeline_context(p, id, None).expect("found above");
                        let held = p
                            .timeline_contents()
                            .find(|(t, _)| t.id == id)
                            .expect("found above")
                            .1
                            .marks
                            .clone();
                        (c, held)
                    }
                    MarkTarget::Media(id) => {
                        let m = pool_item(p, id)?;
                        (media_context(p, m, None), m.marks.clone())
                    }
                };
                let mut i = mark_in.as_ref().map(|t| c.resolve(t)).transpose()?;
                let mut o = out.as_ref().map(|t| c.resolve(t)).transpose()?;
                if let Some(d) = duration {
                    (i, o) = mark_duration(d, &c, i.or(held.mark_in), o, &held)?;
                }
                if i.is_none() && o.is_none() {
                    return Err(Error::usage(
                        "media.marks.set needs `in`, `out` or `duration`",
                    ));
                }
                let marks = match target {
                    MarkTarget::Compound(id) => {
                        ops::compound::set_marks(p, sheet_id, id, *part, i.map(Some), o.map(Some))?
                    }
                    MarkTarget::Timeline(id) => {
                        ops::timelines::set_marks(p, id, *part, i.map(Some), o.map(Some))?
                    }
                    MarkTarget::Media(id) => {
                        ops::set_media_marks(p, id, *part, i.map(Some), o.map(Some))?;
                        p.media(id).expect("exists").marks.clone()
                    }
                };
                marks_json(&marks)
            }
            Request::Media(MediaCommand::MediaMarksClear {
                media,
                compound,
                timeline,
                part,
            }) => {
                match mark_target(p, *media, compound.as_ref(), timeline.as_ref())? {
                    MarkTarget::Compound(id) => {
                        ops::compound::set_marks(p, sheet_id, id, *part, Some(None), Some(None))?;
                    }
                    MarkTarget::Timeline(id) => {
                        ops::timelines::set_marks(p, id, *part, Some(None), Some(None))?;
                    }
                    MarkTarget::Media(id) => {
                        ops::set_media_marks(p, id, *part, Some(None), Some(None))?
                    }
                }
                Value::Null
            }
            Request::Media(MediaCommand::MediaFlagsAdd {
                media,
                clips,
                color,
            }) => {
                let ids = flag_targets(p, sheet_id, media.as_ref(), clips.as_ref(), playhead)?;
                ops::add_flag(p, &ids, color)?;
                json!({ "media": ids })
            }
            Request::Media(MediaCommand::MediaFlagsClear {
                media,
                clips,
                color,
            }) => {
                let ids = flag_targets(p, sheet_id, media.as_ref(), clips.as_ref(), playhead)?;
                ops::clear_flags(p, &ids, color.as_deref())?;
                json!({ "media": ids })
            }
            Request::Timeline(TimelineCommand::TapeMarksSet {
                mark_in,
                out,
                order,
            }) => {
                if mark_in.is_none() && out.is_none() {
                    return Err(Error::usage("tape.marks.set needs `in` and/or `out`"));
                }
                if order.is_empty() {
                    return Err(Error::usage(
                        "tape.marks.set needs the tape's media, in order",
                    ));
                }
                let entries = vidcut_plan::render::tape(p, order)?.1;
                let end = entries.last().map(|e| e.start + e.frames).unwrap_or(0);
                let (cur_in, cur_out) = if p.tape_marks.order == *order {
                    (p.tape_marks.mark_in, p.tape_marks.mark_out)
                } else {
                    (None, None)
                };
                let ctx = TimeContext {
                    fps: p.fps(),
                    start_tc: 0,
                    drop_frame: p.counts_drop_frame(),
                    end,
                    mark_in: cur_in,
                    mark_out: cur_out,
                    playhead: None,
                };
                let i = mark_in.as_ref().map(|t| ctx.resolve(t)).transpose()?;
                let o = out.as_ref().map(|t| ctx.resolve(t)).transpose()?;
                ops::set_tape_marks(p, i, o, order, &entries)?;
                tape_marks_json(p, &entries)
            }
            Request::Timeline(TimelineCommand::TapeMarksClear { media }) => {
                ops::clear_tape_marks(p, *media)?;
                Value::Null
            }
            Request::Media(MediaCommand::MediaRename { media, name }) => {
                let m = p
                    .media
                    .get_mut(*media)
                    .filter(|m| !m.removed)
                    .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
                m.name = name.clone();
                Value::Null
            }
            Request::Media(MediaCommand::MediaSubclip(vidcut_commands::MediaSubclip {
                media,
                range,
                name,
                bin,
                full_extents,
            })) => {
                if range.is_some() && *full_extents {
                    return Err(Error::usage("give range or full_extents, not both"));
                }
                let m = pool_item(p, *media)?;
                let c = media_context(p, m, None);
                let span = match (range, *full_extents) {
                    (Some(r), _) => c.range(r)?,
                    (None, true) => (0, c.end),
                    (None, false) => (
                        m.marks.mark_in.unwrap_or(0),
                        m.marks.mark_out.unwrap_or(c.end),
                    ),
                };
                let id = ops::create_subclip(p, *media, span, name, bin.as_deref())?;
                if *full_extents {
                    ops::use_full_extents(p, sheet_id, id)?;
                }
                json!({ "media": id })
            }
            Request::Media(MediaCommand::MediaSubclipSet {
                media,
                range,
                full_extents,
            }) => {
                match (range, *full_extents) {
                    (Some(_), true) => {
                        return Err(Error::usage("give range or full_extents, not both"));
                    }
                    (None, false) => return Err(Error::usage("give range or full_extents")),
                    (None, true) => ops::use_full_extents(p, sheet_id, *media)?,
                    (Some(r), false) => {
                        let m = pool_item(p, *media)?;
                        let whole = TimeContext {
                            end: p.whole_clip_frames(m),
                            mark_in: None,
                            mark_out: None,
                            ..media_context(p, m, None)
                        };
                        let span = whole.range(r)?;
                        ops::set_subclip_limits(p, sheet_id, *media, span)?;
                    }
                }
                forget_tape_marks(p, *media);
                Value::Null
            }
            Request::Media(MediaCommand::MediaSet(vidcut_commands::MediaSet {
                media,
                color,
                camera,
                reel,
                created,
                scene,
                shot,
                take,
                comment,
                color_space,
                input_lut,
                alpha_mode,
                upscale,
                sharpness,
                upscaler,
                download,
            })) => {
                let set = lookup::UpscaleSet {
                    on: *upscale,
                    sharpness: *sharpness,
                    upscaler: *upscaler,
                };
                for id in media.to_vec() {
                    pool_item(p, id)?;
                }
                let notes = [camera, reel, created, scene, shot, take, comment];
                if color.is_none()
                    && notes.iter().all(|note| note.is_none())
                    && color_space.is_none()
                    && input_lut.is_none()
                    && alpha_mode.is_none()
                    && set.is_empty()
                {
                    return Err(Error::usage(
                        "give color, camera, reel, created, scene, shot, take, comment, \
                     color_space, input_lut, alpha_mode, or an Upscale field: upscale, sharpness \
                     or upscaler",
                    ));
                }
                if let Some(path) = input_lut {
                    let lut = checked_lut(env, path)?;
                    ops::set_media_input_lut(p, &media.to_vec(), lut)?;
                }
                if let Some(color) = color {
                    let color = (!color.is_empty()).then(|| color.clone());
                    ops::set_media_color(p, &media.to_vec(), color)?;
                }
                if let Some(date) = created.as_deref().filter(|date| !date.is_empty())
                    && !ops::is_date(date)
                {
                    return Err(Error::invalid(format!(
                        "{date} is not a date; give YYYY-MM-DD"
                    )));
                }
                let fields: [fn(&mut Media) -> &mut Option<String>; 7] = [
                    |m| &mut m.camera,
                    |m| &mut m.reel,
                    |m| &mut m.created,
                    |m| &mut m.scene,
                    |m| &mut m.shot,
                    |m| &mut m.take,
                    |m| &mut m.comment,
                ];
                for (note, field) in notes.into_iter().zip(fields) {
                    if let Some(note) = note {
                        let note = (!note.is_empty()).then(|| note.clone());
                        for id in media.to_vec() {
                            field(pool_item_mut(p, id)?).clone_from(&note);
                        }
                    }
                }
                if let Some(space) = color_space {
                    ops::set_media_color_space(p, &media.to_vec(), *space)?;
                }
                if let Some(mode) = alpha_mode {
                    ops::set_media_alpha_mode(p, &media.to_vec(), *mode)?;
                }
                if *download && !dry_run {
                    for upscaler in lookup::ai_upscalers(p, &media.to_vec(), &set) {
                        env.ai_upscaler(upscaler, true)?;
                    }
                }
                if !set.is_empty() {
                    ops::set_media_upscale(p, &media.to_vec(), set)?;
                }
                Value::Null
            }
            Request::Media(MediaCommand::MediaLeaveOut { media, words, back }) => {
                if words.is_empty() {
                    return Err(Error::usage("name the words to leave out"));
                }
                let m = pool_item(p, *media)?;
                let c = media_context(p, m, None);
                let mut spans = Vec::with_capacity(words.len());
                for w in words {
                    spans.push((c.resolve(&w.start)?, c.resolve(&w.end)?));
                }
                let left_out = ops::leave_out(p, *media, &spans, *back)?;
                json!({ "left_out": left_out })
            }
            Request::Media(MediaCommand::MediaTranscriptsMain {
                media,
                stream,
                transcript,
            }) => {
                let kept = env.transcripts(pool_item(p, *media)?, *stream)?;
                if let Some(key) = transcript {
                    known_transcript(&kept, *media, key)?;
                }
                let m = pool_item_mut(p, *media)?;
                transcripts::choice_mut(m, *stream).main = transcript.clone();
                transcripts::forget_empty(m);
                let main = transcripts::main(&kept, transcripts::choice(m, *stream));
                json!({ "media": media, "stream": stream, "transcript": main.map(|k| &k.key) })
            }
            Request::Media(MediaCommand::MediaWordsSet(vidcut_commands::MediaWordsSet {
                media,
                stream,
                start,
                end,
                from,
                text,
                back,
            })) => {
                if !(start.is_finite() && end.is_finite() && end > start) {
                    return Err(Error::usage(
                        "end must be after start, in seconds of the sound",
                    ));
                }
                let (start, end) = (*start, *end);
                let m = pool_item(p, *media)?;
                let kept = env.transcripts(m, *stream)?;
                let chosen = transcripts::chosen(&kept, transcripts::choice(m, *stream))
                    .ok_or_else(|| Error::invalid(format!("{media} has no transcript")))?;
                let new = match (from, text, *back) {
                    (None, None, true) => None,
                    (Some(key), None, false) if *key == chosen.key => None,
                    (Some(key), None, false) => {
                        let k = known_transcript(&kept, *media, key)?;
                        let theirs = transcript::spoken(&k.speech).map_err(Error::invalid)?;
                        let words = transcript::spoken(&chosen.speech).map_err(Error::invalid)?;
                        Some(WordsChange {
                            start,
                            end,
                            words: transcripts::taken(&words, &theirs, start, end),
                            from: Some(key.clone()),
                        })
                    }
                    (None, Some(typed), false) => {
                        if typed.trim().is_empty() {
                            return Err(Error::usage(
                                "text is empty: to leave words out, use media.leave_out",
                            ));
                        }
                        let words = transcript::spoken(&chosen.speech).map_err(Error::invalid)?;
                        let replaced: Vec<transcript::Word> = words
                            .into_iter()
                            .filter(|w| {
                                let middle = (w.start + w.end) / 2.0;
                                start <= middle && middle < end
                            })
                            .collect();
                        Some(WordsChange {
                            start,
                            end,
                            words: transcripts::typed(typed, &replaced, start, end),
                            from: None,
                        })
                    }
                    _ => return Err(Error::usage("give one of from, text or back")),
                };
                let m = pool_item_mut(p, *media)?;
                let choice = transcripts::choice_mut(m, *stream);
                transcripts::put(choice, start, end, new);
                let changes = choice.changes.len();
                transcripts::forget_empty(m);
                json!({ "media": media, "stream": stream, "changes": changes })
            }
            _ => {
                matched = false;
                Value::Null
            }
        })
    })();
    matched.then_some(out)
}

fn rate_answer(
    p: &Project,
    (sheet_id, fps): (SheetId, Rational),
    retimed: Option<Retimed>,
    playhead: Option<i64>,
) -> Value {
    let Some(out) = retimed else {
        return Value::Null;
    };
    let mut answer = json!({
        "dropped_clips": out.clips,
        "dropped_transitions": out.transitions,
    });
    if let Some(at) = playhead.filter(|_| p.open_sheet() == sheet_id && p.fps() != fps) {
        answer["playhead"] = json!(vidcut_project::time::rescale(at, fps, p.fps()));
    }
    answer
}
