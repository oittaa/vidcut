use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, ProjectCommand, Request, TimelineCommand};
use vidcut_edit::ops::{self};
use vidcut_project::conform::Retimed;
use vidcut_project::model::{ClipId, Project, TrackView};
use vidcut_project::time::{Rational, TimeContext};

use super::import::*;
use super::media::*;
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
