use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use vidcut_commands::{
    AnyTrackRef, ClipRef, ColorCommand, CueRef, EditCommand, ExportCommand, HolderRef,
    MediaCommand, PictureCommand, ProjectCommand, Request, SoundCommand, StripRef,
    SubtitleTrackRef, SubtitlesCommand, TimelineCommand, TimelineRef, TrackOrBusRef, TrackOrVcaRef,
    TrackRef, TrimSide, WindowCommand,
};
use vidcut_project::grade::{GradeLevel, GroupGrade};
use vidcut_project::lookup;
use vidcut_project::model::{
    AnyTrackId, AudioTransition, BusOrTrack, Clip, ClipId, Compound, Ease, Edge, GeneratorKind,
    KeyParam, KeyValue, MarkerId, Media, MediaId, PictureTransition, PoolItemId, PrinterColor,
    Project, SheetId, Strip, SubtitleTrackId, Timed, TrackId, TrackOrVca,
};
use vidcut_project::sound_sets::FadeEnd;
use vidcut_project::time::{DurationSpec, Keyword, RangeSpec, TimeSpec};

mod set;

pub fn describe(sheet_id: &SheetId, request: &Request, project: Option<&Project>) -> String {
    describe_at(sheet_id, request, project, None)
}

pub(crate) fn describe_at(
    sheet_id: &SheetId,
    request: &Request,
    project: Option<&Project>,
    playhead: Option<i64>,
) -> String {
    let d = Words { project, playhead };
    match request {
        Request::Project(cmd) => describe_project(&d, sheet_id, cmd, request),
        Request::Media(cmd) => describe_media(&d, sheet_id, cmd, request),
        Request::Timeline(cmd) => describe_timeline(&d, sheet_id, cmd, request),
        Request::Edit(cmd) => describe_edit(&d, sheet_id, cmd),
        Request::Picture(cmd) => describe_picture(&d, sheet_id, cmd, request),
        Request::Color(cmd) => describe_color(&d, sheet_id, cmd, request),
        Request::Sound(cmd) => describe_sound(&d, sheet_id, cmd, request),
        Request::Subtitles(cmd) => describe_subtitles(&d, sheet_id, cmd, request),
        Request::Window(cmd) => describe_window(&d, sheet_id, cmd, request),
        Request::Export(cmd) => describe_export(&d, sheet_id, cmd, request),
    }
}

fn describe_project(
    d: &Words<'_>,
    _sheet_id: &SheetId,
    cmd: &ProjectCommand,
    request: &Request,
) -> String {
    match cmd {
        ProjectCommand::ProjectSet(s) => set::project_set(d, s),
        ProjectCommand::ProjectOpen(p) => format!("Open {}", file_name(&p.path)),
        ProjectCommand::ProjectCreate(p) => format!("Create {}", file_name(&p.path)),
        ProjectCommand::ServicesSetKey { service, .. } => {
            format!("Keep the key of {}", serde_str(service))
        }
        ProjectCommand::PresetsSave(p) => format!("Save preset {}", p.name),
        ProjectCommand::PresetsDelete { name } => format!("Delete preset {name}"),
        ProjectCommand::PreferencesSet(_) => format!("Preferences: {}", compact_request(request)),
        ProjectCommand::KeysSet { .. } => format!("Keys: {}", compact_request(request)),
        ProjectCommand::KeysReset { action } => match action {
            Some(a) => format!("Default keys of {}", serde_str(a)),
            None => "Default keys".into(),
        },
        ProjectCommand::HistoryUndo(_) => "Undo".into(),
        ProjectCommand::HistoryRedo(_) => "Redo".into(),
        ProjectCommand::HistoryMark { step, name } => match step {
            Some(n) => format!("Name step {n} \u{201c}{name}\u{201d}"),
            None => format!("Name this version \u{201c}{name}\u{201d}"),
        },
        ProjectCommand::HistoryUnmark { step } => match step {
            Some(n) => format!("Take the name off step {n}"),
            None => "Take the name off this version".into(),
        },
        ProjectCommand::HistoryRestore { branch } => format!("Restore version {branch}"),
        ProjectCommand::HistoryGo { step } => match step {
            0 => "Go back to the start of the undo history".into(),
            n => format!("Go to step {n} of the undo history"),
        },
        ProjectCommand::Apply {
            commands, label, ..
        } => match label {
            Some(l) => l.clone(),
            None => format!("{} commands as one", commands.len()),
        },
        _ => fallback(request),
    }
}

fn describe_media(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &MediaCommand,
    request: &Request,
) -> String {
    match cmd {
        MediaCommand::MediaAdd(vidcut_commands::MediaAdd { paths, .. }) => {
            format!("Import {}", files(paths))
        }
        MediaCommand::MediaAddFolder { path, .. } => format!("Import folder {}", file_name(path)),
        MediaCommand::MediaRemove { media } => format!("Remove {}", d.media(&media.to_vec())),
        MediaCommand::MediaRelink {
            media,
            path: Some(path),
            ..
        } => {
            let ids = media.as_ref().map(|m| m.to_vec()).unwrap_or_default();
            format!("Relink {} to {}", d.media(&ids), file_name(path))
        }
        MediaCommand::MediaRelink { media, search, .. } => {
            let ids = media.as_ref().map(|m| m.to_vec()).unwrap_or_default();
            format!(
                "Relink {} from {}",
                d.media_or(&ids, "missing media"),
                files(search)
            )
        }
        MediaCommand::MediaRename { media, name } => {
            format!("Rename {} to {name}", d.media(&[*media]))
        }
        MediaCommand::MediaSubclip(vidcut_commands::MediaSubclip { media, name, .. }) => {
            format!("Create subclip {name} of {}", d.media(&[*media]))
        }
        MediaCommand::MediaSubclipSet { media, .. } => {
            format!("Change the limits of subclip {}", d.media(&[*media]))
        }
        MediaCommand::MediaSet(vidcut_commands::MediaSet {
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
            ..
        }) => {
            let ids = media.to_vec();
            set::media_set(
                d,
                set::MediaSet {
                    media: &ids,
                    color: color.as_deref(),
                    camera: camera.as_deref(),
                    reel: reel.as_deref(),
                    created: created.as_deref(),
                    scene: scene.as_deref(),
                    shot: shot.as_deref(),
                    take: take.as_deref(),
                    comment: comment.as_deref(),
                    color_space: *color_space,
                    input_lut: input_lut.as_deref(),
                    alpha_mode: *alpha_mode,
                    upscale: *upscale,
                    sharpness: *sharpness,
                    upscaler: *upscaler,
                },
            )
        }
        MediaCommand::MediaMarksSet(vidcut_commands::MediaMarksSet {
            compound: Some(q),
            mark_in,
            out,
            duration,
            ..
        }) => {
            let marks = d.pooled_compound(q).map(|k| k.contents().marks);
            set::marks_set(
                d,
                sheet_id,
                format!("Source marks of {}", d.source_compound(q)),
                marks,
                None,
                set::MarksSet {
                    mark_in: mark_in.as_ref(),
                    out: out.as_ref(),
                    duration: duration.as_ref(),
                },
            )
        }
        MediaCommand::MediaMarksSet(vidcut_commands::MediaMarksSet {
            timeline: Some(q),
            mark_in,
            out,
            duration,
            ..
        }) => {
            let marks = d.project.and_then(|p| {
                let id = lookup::timelines::find(p, q).ok()?;
                p.timeline_contents()
                    .find(|(t, _)| t.id == id)
                    .map(|(_, s)| s.marks)
            });
            set::marks_set(
                d,
                sheet_id,
                format!("Source marks of {}", d.source_timeline(q)),
                marks,
                None,
                set::MarksSet {
                    mark_in: mark_in.as_ref(),
                    out: out.as_ref(),
                    duration: duration.as_ref(),
                },
            )
        }
        MediaCommand::MediaMarksSet(vidcut_commands::MediaMarksSet {
            media,
            mark_in,
            out,
            duration,
            ..
        }) => {
            let ids: Vec<MediaId> = media.iter().copied().collect();
            let m = media.and_then(|id| d.project?.media(id));
            set::marks_set(
                d,
                sheet_id,
                format!("Source marks of {}", d.media(&ids)),
                m.map(|m| &m.marks),
                m,
                set::MarksSet {
                    mark_in: mark_in.as_ref(),
                    out: out.as_ref(),
                    duration: duration.as_ref(),
                },
            )
        }
        MediaCommand::MediaMarksClear {
            compound: Some(q), ..
        } => format!("Clear the source marks of {}", d.source_compound(q)),
        MediaCommand::MediaMarksClear {
            timeline: Some(q), ..
        } => format!("Clear the source marks of {}", d.source_timeline(q)),
        MediaCommand::MediaMarksClear { media, .. } => {
            let ids: Vec<MediaId> = media.iter().copied().collect();
            format!("Clear the source marks of {}", d.media(&ids))
        }
        MediaCommand::MediaFlagsAdd {
            media,
            clips,
            color,
        } => {
            let m = media.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            let c = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            format!("Flag {} {color}", d.flagged(sheet_id, &m, &c))
        }
        MediaCommand::MediaFlagsClear {
            media,
            clips,
            color,
        } => {
            let m = media.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            let c = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            match color {
                Some(color) => format!("Clear the {color} flag of {}", d.flagged(sheet_id, &m, &c)),
                None => format!("Clear the flags of {}", d.flagged(sheet_id, &m, &c)),
            }
        }
        MediaCommand::MediaMove { media, bin } => {
            format!(
                "Move {} to bin {}",
                d.pool_items(&media.to_vec()),
                bin_name(Some(bin))
            )
        }
        MediaCommand::StoryboardRender(vidcut_commands::StoryboardRender { out, .. }) => {
            format!("Storyboard {}", file_name(out))
        }
        MediaCommand::RawSet { clips, .. } => {
            let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
            format!("Change Camera Raw of {}", d.clips(sheet_id, &ids))
        }
        MediaCommand::RawReset { clips } => {
            let ids = clips.as_ref().map(|c| c.to_vec()).unwrap_or_default();
            format!("Reset Camera Raw of {}", d.clips(sheet_id, &ids))
        }
        MediaCommand::RawSidecar { clip, action } => match action {
            vidcut_commands::SidecarAction::Save => {
                let ids: Vec<ClipRef> = clip.as_ref().into_iter().cloned().collect();
                format!("Update Sidecar of {}", d.clips(sheet_id, &ids))
            }
            vidcut_commands::SidecarAction::Reload => {
                let ids: Vec<ClipRef> = clip.as_ref().into_iter().cloned().collect();
                format!("Reload Sidecar of {}", d.clips(sheet_id, &ids))
            }
        },
        MediaCommand::ProxyGenerate { media, auto, .. } => {
            let ids = media.as_ref().map(|m| m.to_vec()).unwrap_or_default();
            if *auto {
                format!(
                    "Make proxies by themselves: {}",
                    d.media_or(&ids, "the pool")
                )
            } else {
                format!("Make proxies: {}", d.media_or(&ids, "every video"))
            }
        }
        MediaCommand::ProxyRemove { media } => {
            let ids = media.as_ref().map(|m| m.to_vec()).unwrap_or_default();
            format!("Remove proxies: {}", d.media_or(&ids, "all"))
        }
        MediaCommand::BinsAdd { path } => format!("New bin {path}"),
        MediaCommand::BinsRemove { path } => format!("Delete bin {path}"),
        MediaCommand::BinsRename { path, to } => format!("Rename bin {path} to {to}"),
        MediaCommand::MediaCompound { .. } => "Create Compound Clip of In to Out".to_string(),
        MediaCommand::MediaCompoundRemove { .. } => "Delete Compound Clip".to_string(),
        MediaCommand::AnalyzeWords(vidcut_commands::AnalyzeWords { range, .. }) => match range {
            Some(r) => format!("Words in {}", d.range(sheet_id, Some(r))),
            None => "Words in the speech".into(),
        },
        MediaCommand::MediaTranscribe { media, .. } => {
            format!("Transcribe {}", d.media(&media.to_vec()))
        }
        MediaCommand::MediaTranscriptsMain { media, .. } => {
            format!("Take the words of {} from a transcript", d.media(&[*media]))
        }
        MediaCommand::MediaWordsSet(vidcut_commands::MediaWordsSet {
            media, text, back, ..
        }) => {
            if text.is_some() {
                format!("Correct words of {}", d.media(&[*media]))
            } else if *back {
                format!("Bring back words of {}", d.media(&[*media]))
            } else {
                format!("Take words of {} from a transcript", d.media(&[*media]))
            }
        }
        MediaCommand::MediaLeaveOut {
            media, words, back, ..
        } => format!(
            "{} {} word(s) of {}",
            if *back { "Bring back" } else { "Leave out" },
            words.len(),
            d.media(&[*media])
        ),
        MediaCommand::PoolSet(_) => format!("Media: {}", compact_request(request)),
        _ => fallback(request),
    }
}

fn describe_timeline(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &TimelineCommand,
    request: &Request,
) -> String {
    match cmd {
        TimelineCommand::MulticamCreate(vidcut_commands::MulticamCreate { media, .. }) => {
            format!("Sync {}", d.media(&media.to_vec()))
        }
        TimelineCommand::MulticamClip(vidcut_commands::MulticamClip { media, .. }) => {
            format!("New multicam clip of {}", d.media(&media.to_vec()))
        }
        TimelineCommand::MulticamCut { angle, .. } => format!("Cut to Angle {angle}"),
        TimelineCommand::MulticamSwitch { angle, .. } => match angle {
            vidcut_project::model::AngleChoice::Step(vidcut_project::model::AngleStep::Next) => {
                "Next Angle".to_string()
            }
            vidcut_project::model::AngleChoice::Step(
                vidcut_project::model::AngleStep::Previous,
            ) => "Previous Angle".to_string(),
            vidcut_project::model::AngleChoice::Number(n) => format!("Switch to Angle {n}"),
        },
        TimelineCommand::MulticamSmartSwitch(_) => "Multicam SmartSwitch".into(),
        TimelineCommand::MulticamRemove { group } => format!("Remove synced group {group}"),
        TimelineCommand::MulticamRename { group, name } => {
            format!("Rename synced group {group} to {name}")
        }
        TimelineCommand::MulticamPick { media, .. } => format!("Choose camera {media}"),
        TimelineCommand::MulticamSet { group, .. } => {
            format!("Set the places in synced group {group}")
        }
        TimelineCommand::MulticamPlace { group, media, .. } => {
            format!("Move {} in synced group {group}", d.media(&[*media]))
        }
        TimelineCommand::MulticamMove { group, bin } => {
            format!("Move synced group {group} to bin {}", bin_name(Some(bin)))
        }
        TimelineCommand::TapeMarksSet { mark_in, out, .. } => format!(
            "Source Tape marks: {}",
            d.in_out(sheet_id, mark_in.as_ref(), out.as_ref(), None)
        ),
        TimelineCommand::TapeMarksClear { .. } => "Clear the Source Tape marks".into(),
        TimelineCommand::TimelineNew(n) => match n.name.as_deref() {
            Some("") => "New timeline".to_string(),
            Some(name) => format!("New timeline {name}"),
            None => "New timeline ?".to_string(),
        },
        TimelineCommand::TimelineOpen { timeline } => {
            format!(
                "Set {} as Current Timeline",
                d.timeline(std::slice::from_ref(timeline))
            )
        }
        TimelineCommand::TimelineRename { timeline, name } => {
            format!(
                "Rename timeline {} to {name}",
                d.timeline(std::slice::from_ref(timeline))
            )
        }
        TimelineCommand::TimelineDuplicate { timeline } => match timeline {
            None => "Duplicate timeline ?".to_string(),
            Some(TimelineRef::Name(s)) if s.is_empty() => "Duplicate the timeline".to_string(),
            Some(t) => format!("Duplicate timeline {}", d.timeline(std::slice::from_ref(t))),
        },
        TimelineCommand::TimelineDelete { timeline } => {
            format!("Delete timeline {}", d.timeline(&timeline.to_vec()))
        }
        TimelineCommand::TimelineSet(s) => {
            let fields = usize::from(s.timeline.is_some())
                + usize::from(s.start_tc.is_some())
                + usize::from(s.use_project.is_some())
                + usize::from(s.own.is_some())
                + usize::from(s.render.is_some())
                + usize::from(s.clip_filter.is_some())
                + usize::from(s.monitor.is_some())
                + usize::from(s.offline_ref.is_some())
                + usize::from(s.offline_offset.is_some())
                + usize::from(s.offline_offset_locked.is_some());
            if fields == 1 {
                if let Some(r) = s.render {
                    if r == vidcut_project::model::RenderRange::Entire {
                        "Render Entire Timeline".to_string()
                    } else {
                        "Render In/Out Range".to_string()
                    }
                } else if s.clip_filter.is_some() {
                    "Filter the clips".to_string()
                } else if let Some(m) = &s.monitor {
                    format!("Monitor {}", d.track_or_bus_name(sheet_id, m))
                } else if let Some(r) = &s.offline_ref {
                    if r.is_none() {
                        "Unlink offline reference clip".to_string()
                    } else {
                        "Link offline reference clip".to_string()
                    }
                } else if s.offline_offset.is_some() {
                    "Change offline reference offset".to_string()
                } else if s.offline_offset_locked.is_some() {
                    "Toggle offline reference offset lock".to_string()
                } else {
                    "Change the timeline settings".to_string()
                }
            } else {
                match &s.timeline {
                    None => "Change the timeline settings".to_string(),
                    Some(t) => format!(
                        "Change the settings of timeline {}",
                        d.timeline(std::slice::from_ref(t))
                    ),
                }
            }
        }
        TimelineCommand::TimelineImport(vidcut_commands::TimelineImport { path, mode, .. }) => {
            let file = path.as_deref().map_or_else(|| "?".into(), file_name);
            match mode {
                vidcut_commands::ImportMode::Append => {
                    format!("Import timeline {file} after the last clip")
                }
                vidcut_commands::ImportMode::Replace => {
                    format!("Import timeline {file}, replacing the timeline")
                }
                vidcut_commands::ImportMode::Compound => {
                    format!("Import timeline {file} as a compound clip")
                }
                vidcut_commands::ImportMode::Media => format!("Import the media of {file}"),
                vidcut_commands::ImportMode::New => format!("Import timeline {file}"),
            }
        }
        TimelineCommand::TrackAdd(vidcut_commands::TrackAdd { kind, count }) => {
            let kind = serde_str(kind);
            if *count == 1 {
                format!("Add a {kind} track")
            } else {
                format!("Add {count} {kind} tracks")
            }
        }
        TimelineCommand::TrackRemove { track, .. } => {
            format!("Remove track {}", d.any_track_name(sheet_id, track))
        }
        TimelineCommand::TrackMove { track, to } => format!(
            "Move track {} to {}",
            d.any_track_name(sheet_id, track),
            d.any_track_name(sheet_id, to)
        ),
        TimelineCommand::TrackSet(vidcut_commands::TrackSet {
            track,
            locked,
            position_lock,
            sync_lock,
            auto_select,
            color,
            muted,
            solo,
            solo_safe,
            volume_db,
            voice_isolation,
            voice_isolation_on,
            video_enabled,
            dialogue_leveler,
            dynamics,
            equalizer,
            pan,
            pan_on,
            format,
            outputs,
            effects_in,
            effects_order,
            trim_db,
            polarity,
            inserts,
            automation_armed,
            monitor,
            adc,
            shown,
            destination,
            duck,
            name,
            language,
            style,
            look,
            ..
        }) => set::track_set(
            d,
            sheet_id,
            set::TrackSet {
                track,
                locked: *locked,
                position_lock: *position_lock,
                sync_lock: *sync_lock,
                auto_select: *auto_select,
                color: color.as_deref(),
                muted: *muted,
                solo: *solo,
                solo_safe: *solo_safe,
                volume_db: *volume_db,
                voice_isolation: *voice_isolation,
                voice_isolation_on: *voice_isolation_on,
                video_enabled: *video_enabled,
                dialogue_leveler,
                dynamics,
                equalizer,
                pan: *pan,
                pan_on: *pan_on,
                format: *format,
                outputs: outputs.as_deref(),
                effects_in: *effects_in,
                effects_order: *effects_order,
                trim_db: *trim_db,
                polarity: *polarity,
                inserts: inserts.as_deref(),
                automation_armed: *automation_armed,
                monitor: *monitor,
                adc: *adc,
                shown: *shown,
                destination: *destination,
                duck,
                name: name.as_deref(),
                language: language.as_deref(),
                style: style.as_ref(),
                look: look.as_deref(),
            },
        ),
        TimelineCommand::MarksSet {
            mark_in,
            out,
            duration,
            ..
        } => set::marks_set(
            d,
            sheet_id,
            "Timeline marks".into(),
            d.project.map(|p| p.marks(sheet_id)),
            None,
            set::MarksSet {
                mark_in: mark_in.as_ref(),
                out: out.as_ref(),
                duration: duration.as_ref(),
            },
        ),
        TimelineCommand::MarksClear { .. } => "Clear the timeline marks".into(),
        TimelineCommand::MarksClip { .. } => "Mark Clip".into(),
        TimelineCommand::MarkersAdd(vidcut_commands::MarkersAdd {
            media: Some(media),
            at,
            name,
            ..
        }) => {
            let m = d.project.and_then(|p| p.media(*media));
            format!(
                "Marker on {} at {}{}",
                d.media(&[*media]),
                d.on_media_opt(sheet_id, m, Some(at)),
                named(Some(name.as_str()))
            )
        }
        TimelineCommand::MarkersAdd(vidcut_commands::MarkersAdd {
            clip: Some(clip),
            at,
            name,
            ..
        }) => format!(
            "Marker on {} at {}{}",
            d.clips(sheet_id, &[ClipRef::Id(*clip)]),
            d.time(sheet_id, Some(at)),
            named(Some(name.as_str()))
        ),
        TimelineCommand::MarkersAdd(vidcut_commands::MarkersAdd { at, name, .. }) => {
            format!(
                "Marker at {}{}",
                d.time(sheet_id, Some(at)),
                named(Some(name.as_str()))
            )
        }
        TimelineCommand::MarkersMove { marker, to } => format!(
            "Move marker {marker} to {}",
            d.on_media(sheet_id, d.marker_media(*marker), to)
        ),
        TimelineCommand::MarkersSet(vidcut_commands::MarkersSet {
            marker,
            name,
            color,
            note,
            keywords,
            duration,
        }) => set::marker_set(
            d,
            sheet_id,
            set::MarkerSet {
                marker: *marker,
                name: name.as_deref(),
                color: color.as_deref(),
                note: note.as_deref(),
                keywords: keywords.as_deref(),
                duration: duration.as_ref(),
            },
        ),
        TimelineCommand::MarkersRemove { marker } => format!("Remove marker {marker}"),
        TimelineCommand::SelectionSet(vidcut_commands::SelectionSet {
            edit: Some(edit),
            side,
            add,
            track,
            ..
        }) => format!(
            "{} {} nearest {} on {}",
            if *add { "Add or take out" } else { "Select" },
            edit_side(side.as_ref()),
            d.time(sheet_id, Some(edit)),
            track
                .as_ref()
                .map(|t| d.track_name(sheet_id, t))
                .unwrap_or_else(|| "V1".to_string())
        ),
        TimelineCommand::SelectionSet(vidcut_commands::SelectionSet {
            side: Some(side), ..
        }) => format!("Select {}", edit_side(Some(side))),
        TimelineCommand::SelectionSet(vidcut_commands::SelectionSet {
            thumbnails: Some(thumbs),
            clips: None,
            cues: None,
            media: None,
            stills: None,
            ..
        }) => {
            let ids = thumbs.to_vec();
            match ids.is_empty() {
                true => "Select only the current thumbnail".into(),
                false => format!("Select thumbnails {}", d.clips(sheet_id, &ids)),
            }
        }
        TimelineCommand::SelectionSet(vidcut_commands::SelectionSet {
            stills: Some(stills),
            clips: None,
            cues: None,
            media: None,
            thumbnails: None,
            ..
        }) => match stills.to_vec().as_slice() {
            [] => "Deselect the stills".into(),
            ids => format!(
                "Select stills {}",
                ids.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        TimelineCommand::SelectionSet(vidcut_commands::SelectionSet {
            clips,
            cues,
            media,
            ranges,
            ..
        }) => {
            let clip_ids = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            let cue_ids = cues.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            let media_ids = media.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            match (
                clip_ids.is_empty(),
                cue_ids.is_empty(),
                media_ids.is_empty(),
                ranges.as_ref(),
            ) {
                (true, true, true, Some(r)) => match r.len() {
                    0 => "Clear selected ranges".into(),
                    1 => "Select 1 range".into(),
                    n => format!("Select {n} ranges"),
                },
                (true, true, true, None) => "Select nothing".into(),
                (false, _, _, _) => format!("Select {}", d.clips(sheet_id, &clip_ids)),
                (true, false, _, _) => format!("Select {}", d.cues(sheet_id, &cue_ids)),
                (true, true, false, _) => format!("Select {}", d.media(&media_ids)),
            }
        }
        _ => fallback(request),
    }
}

fn describe_edit(d: &Words<'_>, sheet_id: &SheetId, cmd: &EditCommand) -> String {
    match cmd {
        EditCommand::EditAppend { source, .. } => {
            format!("Append {}", d.source(sheet_id, source))
        }
        EditCommand::EditSmartInsert(vidcut_commands::EditSmartInsert { source, .. }) => {
            format!("Smart Insert {}", d.source(sheet_id, source))
        }
        EditCommand::EditInsert(vidcut_commands::EditInsert { source, at, .. }) => {
            format!(
                "Insert {} at {}",
                d.source(sheet_id, source),
                d.time(sheet_id, Some(at))
            )
        }
        EditCommand::EditOverwrite(vidcut_commands::EditOverwrite { source, at, .. }) => {
            format!(
                "Overwrite {} at {}",
                d.source(sheet_id, source),
                d.time(sheet_id, at.as_ref())
            )
        }
        EditCommand::EditRippleOverwrite(vidcut_commands::EditRippleOverwrite {
            source, ..
        }) => {
            format!("Ripple Overwrite {}", d.source(sheet_id, source))
        }
        EditCommand::EditFitToFill { source, .. } => {
            format!("Fit to Fill {}", d.source(sheet_id, source))
        }
        EditCommand::EditReplaceClip { source, at, .. } => {
            format!(
                "Replace {} at {}",
                d.source(sheet_id, source),
                d.time(sheet_id, at.as_ref())
            )
        }
        EditCommand::EditPlaceOnTop(vidcut_commands::EditPlaceOnTop { source, at, .. }) => {
            format!(
                "Place On Top {} at {}",
                d.source(sheet_id, source),
                d.time(sheet_id, at.as_ref())
            )
        }
        EditCommand::EditCloseUp { at, .. } => {
            format!("Close Up at {}", d.time(sheet_id, at.as_ref()))
        }
        EditCommand::EditSourceOverwrite(vidcut_commands::EditSourceOverwrite {
            source, ..
        }) => {
            format!("Source Overwrite {}", d.source(sheet_id, source))
        }
        EditCommand::EditSplit { at, clips, .. } => d.split(sheet_id, Some(at), clips),
        EditCommand::EditJoin { clips, .. } if clips.len() > 1 => {
            format!("Join {}", d.clips(sheet_id, clips))
        }
        EditCommand::EditJoin { at, .. } => {
            format!("Join the clips at {}", d.time(sheet_id, at.as_ref()))
        }
        EditCommand::EditDissolve(vidcut_commands::EditDissolve {
            all: true,
            transition,
            audio_transition,
            ..
        }) => {
            let what = asked(
                if transition.is_dissolve() {
                    None
                } else {
                    Some(transition)
                },
                audio_transition.as_ref(),
            );
            format!("Add {} to all edits", what.1)
        }
        EditCommand::EditDissolve(vidcut_commands::EditDissolve {
            clips,
            transition,
            audio_transition,
            ..
        }) if !clips.is_empty() => {
            let what = asked(
                if transition.is_dissolve() {
                    None
                } else {
                    Some(transition)
                },
                audio_transition.as_ref(),
            );
            format!("Add {} to {}", what.1, d.clips(sheet_id, clips))
        }
        EditCommand::EditDissolve(vidcut_commands::EditDissolve {
            at,
            track,
            transition,
            audio_transition,
            ..
        }) => {
            let what = asked(
                if transition.is_dissolve() {
                    None
                } else {
                    Some(transition)
                },
                audio_transition.as_ref(),
            );
            format!(
                "Add {} at {}{}",
                what.0,
                d.time(sheet_id, at.as_ref()),
                track_or(d, sheet_id, track.as_ref(), "V1")
            )
        }
        EditCommand::EditTransition(vidcut_commands::EditTransition {
            at,
            track,
            transition,
            audio_transition,
            ..
        }) => {
            let default = if audio_transition.is_some() && transition.is_none() {
                "A1"
            } else {
                "V1"
            };
            format!(
                "Make the transition at {}{} {}",
                d.time(sheet_id, at.as_ref()),
                track_or(d, sheet_id, track.as_ref(), default),
                asked(transition.as_ref(), audio_transition.as_ref()).0
            )
        }
        EditCommand::EditRemoveTransition(vidcut_commands::EditRemoveTransition {
            all: true,
            ..
        }) => "Clear the transitions from all edits".to_string(),
        EditCommand::EditRemoveTransition(vidcut_commands::EditRemoveTransition {
            at,
            track,
            ..
        }) => format!(
            "Make the edit at {}{} a cut",
            d.time(sheet_id, at.as_ref()),
            track_or(d, sheet_id, track.as_ref(), "V1")
        ),
        EditCommand::EditDelete { clips, lift, .. } => {
            let ids = clips.to_vec();
            if *lift {
                format!(
                    "Delete {}{}, leaving a gap",
                    d.clips(sheet_id, &ids),
                    d.place(sheet_id, &ids, None)
                )
            } else {
                format!(
                    "Delete {}{}",
                    d.clips(sheet_id, &ids),
                    d.place(sheet_id, &ids, None)
                )
            }
        }
        EditCommand::EditDeleteRange(vidcut_commands::EditDeleteRange { range, .. }) => {
            format!("Delete {}", d.range(sheet_id, Some(range)))
        }
        EditCommand::EditDeleteRanges { .. } => "Delete selected ranges".into(),
        EditCommand::EditCloseGap { at } => {
            format!("Close the gap at {}", d.time(sheet_id, Some(at)))
        }
        EditCommand::EditDeleteGaps {} => "Delete Gaps".into(),
        EditCommand::EditMove(vidcut_commands::EditMove {
            clips, to, track, ..
        }) => {
            let ids = clips.to_vec();
            format!(
                "Move {} to {}{}",
                d.clips(sheet_id, &ids),
                d.time(sheet_id, Some(to)),
                track
                    .as_ref()
                    .map(|t| format!(" on {}", d.track_name(sheet_id, t)))
                    .or_else(|| d.track_of(sheet_id, &ids))
                    .unwrap_or_default()
            )
        }
        EditCommand::EditNudge { clips, by, .. } => {
            let ids = clips.to_vec();
            format!(
                "Nudge {} {}",
                d.clips(sheet_id, &ids),
                d.by_spec(sheet_id, Some(by), None)
            )
        }
        EditCommand::EditReplace { clip, onto, .. } => format!(
            "Replace {} with {}",
            d.clips(sheet_id, std::slice::from_ref(onto)),
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        EditCommand::EditRaise { clip, keep_row, .. } => {
            let ids = std::slice::from_ref(clip);
            if *keep_row {
                format!("Move {} on Its Layer", d.clips(sheet_id, ids))
            } else {
                format!("Put {} on Top", d.clips(sheet_id, ids))
            }
        }
        EditCommand::EditFlattenLayers { .. } => "Flatten Audio Track Layers".into(),
        EditCommand::EditTrim(vidcut_commands::EditTrim {
            clip, edge, by, to, ..
        }) => {
            let c = std::slice::from_ref(clip);
            format!(
                "Trim the {} of {} {}{}",
                edge_word(*edge),
                d.clips(sheet_id, c),
                d.by_spec(sheet_id, by.as_ref(), to.as_ref()),
                d.place(sheet_id, c, Some(*edge))
            )
        }
        EditCommand::EditRoll { clip, edge, by, .. } => {
            let c = std::slice::from_ref(clip);
            let side = match edge {
                Edge::Head => "before",
                Edge::Tail => "after",
            };
            format!(
                "Roll the cut {side} {} {}{}",
                d.clips(sheet_id, c),
                d.by_spec(sheet_id, Some(by), None),
                d.place(sheet_id, c, Some(*edge))
            )
        }
        EditCommand::EditSlip { clip, by, .. } => {
            let c = std::slice::from_ref(clip);
            format!(
                "Slip {} {}{}",
                d.clips(sheet_id, c),
                d.by_spec(sheet_id, Some(by), None),
                d.place(sheet_id, c, None)
            )
        }
        EditCommand::EditCompound(vidcut_commands::EditCompound { clips, .. }) => {
            format!(
                "New Compound Clip of {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::TakeCreate { clip } => {
            format!(
                "Take Selector on {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        EditCommand::TakeAdd(vidcut_commands::TakeAdd { clip, .. }) => {
            format!(
                "Add a take to {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        EditCommand::TakeSelect { clip, take } => format!(
            "Use take {take} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        EditCommand::TakeRemove { clip, take } => format!(
            "Delete take {take} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        EditCommand::TakeSlip { clip, by, .. } => format!(
            "Slip a take of {} {}",
            d.clips(sheet_id, std::slice::from_ref(clip)),
            d.by_spec(sheet_id, Some(by), None)
        ),
        EditCommand::TakeRipple { clip, on } => {
            if *on {
                format!(
                    "Ripple Take on for {}",
                    d.clips(sheet_id, std::slice::from_ref(clip))
                )
            } else {
                format!(
                    "Ripple Take off for {}",
                    d.clips(sheet_id, std::slice::from_ref(clip))
                )
            }
        }
        EditCommand::TakeFinalize { clip } => format!(
            "Finalize Take of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        EditCommand::EditCompoundRange { .. } => "New Compound Clip of In to Out".to_string(),
        EditCommand::EditDecompose { clips } => {
            format!("Decompose {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::CompoundOpen { clip, compound } => match compound {
            None => "Open Compound Clip ?".to_string(),
            Some(TimelineRef::Name(s)) if s.is_empty() => {
                format!("Open Compound Clip {}", d.clips(sheet_id, clip.as_slice()))
            }
            Some(r) => format!("Open Compound Clip {}", d.source_compound(r)),
        },
        EditCommand::CompoundClose { .. } => "Close Compound Clip".to_string(),
        EditCommand::CompoundSet { name, .. } => match name {
            Some(name) => format!("Rename Compound Clip to {name}"),
            None => "Set Compound Clip Starting Timecode".to_string(),
        },
        EditCommand::EditSlide { clips, by, .. } => {
            let ids = clips.to_vec();
            format!(
                "Slide {} {}{}",
                d.clips(sheet_id, &ids),
                d.by_spec(sheet_id, Some(by), None),
                d.place(sheet_id, &ids, None)
            )
        }
        EditCommand::EditRippleGap {
            track, edge, by, ..
        } => format!(
            "Ripple the {} of the gap on {} {}",
            edge_word(*edge),
            d.track_name(sheet_id, track),
            d.by_spec(sheet_id, Some(by), None)
        ),
        EditCommand::EditAudioRoll { clip, edge, by, .. } => {
            let c = std::slice::from_ref(clip);
            format!(
                "Move the audio cut at the {} of {} {}{}",
                edge_word(*edge),
                d.clips(sheet_id, c),
                d.by_spec(sheet_id, Some(by), None),
                d.place(sheet_id, c, Some(*edge))
            )
        }
        EditCommand::EditRippleDeleteSilence(vidcut_commands::EditRippleDeleteSilence {
            clips,
            ..
        }) => {
            format!(
                "Ripple Delete Silence in {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::EditRippleDeleteWords { words, .. } => match words.as_slice() {
            [one] if !one.text.trim().is_empty() => format!("Ripple Delete {}", quoted(&one.text)),
            words => format!("Ripple Delete {} word(s)", words.len()),
        },
        EditCommand::EditDetectSceneCuts(vidcut_commands::EditDetectSceneCuts {
            clips, ..
        }) => {
            format!(
                "Detect Scene Cuts in {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::EditTrimToPlayhead(vidcut_commands::EditTrimToPlayhead {
            clips,
            edge,
            ..
        }) => format!(
            "Trim the {} of {} to the playhead",
            edge_word(*edge),
            d.clips(sheet_id, &clips.to_vec())
        ),
        EditCommand::EditRollToPlayhead { clips, edge, .. } => format!(
            "Roll the {} of {} to the playhead",
            edge_word(*edge),
            d.clips(sheet_id, &clips.to_vec())
        ),
        EditCommand::EditChangeDuration(vidcut_commands::EditChangeDuration {
            clips,
            duration,
            ..
        }) => format!(
            "Change the duration of {} to {}",
            d.clips(sheet_id, &clips.to_vec()),
            d.length(sheet_id, duration)
        ),
        EditCommand::EditChangeSpeed(vidcut_commands::EditChangeSpeed { clips, speed, .. }) => {
            format!(
                "Change the speed of {} to {}",
                d.clips(sheet_id, &clips.to_vec()),
                if *speed == 0.0 {
                    "a freeze frame".to_string()
                } else {
                    format!("{}%", vidcut_project::model::Speed::percent(*speed))
                }
            )
        }
        EditCommand::EditRateStretch(vidcut_commands::EditRateStretch { clip, .. }) => {
            format!(
                "Rate stretch {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        EditCommand::SpeedSet(vidcut_commands::SpeedSet {
            clips, at, speed, ..
        }) => format!(
            "Speed of {} at {} to {}",
            d.clips(sheet_id, &clips.to_vec()),
            d.time(sheet_id, at.as_ref()),
            if vidcut_project::model::Speed::freezes(*speed) {
                "a freeze frame".to_string()
            } else {
                format!("{}%", vidcut_project::model::Speed::percent(*speed))
            }
        ),
        EditCommand::SpeedFreeze { clips, at, .. } => format!(
            "Freeze frame in {} at {}",
            d.clips(sheet_id, &clips.to_vec()),
            d.time(sheet_id, at.as_ref())
        ),
        EditCommand::SpeedReverse(vidcut_commands::SpeedReverse {
            clips,
            at,
            backward,
        }) => format!(
            "Play {} {} at {}",
            d.clips(sheet_id, &clips.to_vec()),
            if *backward { "backward" } else { "forward" },
            d.time(sheet_id, at.as_ref())
        ),
        EditCommand::SpeedEase { clips, at, ease } => format!(
            "Ease of {} at {} to {}",
            d.clips(sheet_id, &clips.to_vec()),
            d.time(sheet_id, at.as_ref()),
            ease_name(*ease)
        ),
        EditCommand::SpeedMove {
            clips,
            at,
            to,
            slide,
        } => format!(
            "{} speed of {} at {} to {}",
            if *slide { "Slide" } else { "Move" },
            d.clips(sheet_id, &clips.to_vec()),
            d.time(sheet_id, Some(at)),
            d.time(sheet_id, Some(to))
        ),
        EditCommand::SpeedClear { clips } => {
            format!(
                "Clear Timing Points of {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::EditCopy(vidcut_commands::EditCopy {
            cues: Some(cues), ..
        }) => format!("Copy {}", d.cues(sheet_id, &cues.to_vec())),
        EditCommand::EditCopy(vidcut_commands::EditCopy { clips, .. }) => {
            let ids = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            format!("Copy {}", d.clips(sheet_id, &ids))
        }
        EditCommand::EditCopyRanges { .. } => "Copy selected ranges".into(),
        EditCommand::EditCut(vidcut_commands::EditCut {
            range: Some(range), ..
        }) => format!("Cut {}", d.range(sheet_id, Some(range))),
        EditCommand::EditCut(vidcut_commands::EditCut {
            ranges: Some(_), ..
        }) => "Cut selected ranges".into(),
        EditCommand::EditCut(vidcut_commands::EditCut {
            cues: Some(cues), ..
        }) => format!("Cut {}", d.cues(sheet_id, &cues.to_vec())),
        EditCommand::EditCut(vidcut_commands::EditCut { clips, .. }) => {
            let ids = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            format!("Cut {}", d.clips(sheet_id, &ids))
        }
        EditCommand::EditPaste(vidcut_commands::EditPaste { at, .. }) => {
            format!("Paste at {}", d.time(sheet_id, at.as_ref()))
        }
        EditCommand::InsertAdd(vidcut_commands::InsertAdd { track, effect, .. }) => {
            format!(
                "Add {} to {}",
                effect_title(*effect),
                d.track_or_bus_name(sheet_id, track)
            )
        }
        EditCommand::InsertSet(vidcut_commands::InsertSet {
            track,
            insert,
            on,
            effect,
            ..
        }) => {
            let t = d.track_or_bus_name(sheet_id, track);
            match (on, effect) {
                (_, Some(e)) => {
                    format!("Replace Effect {insert} on {t} with {}", effect_title(*e))
                }
                (Some(true), None) => format!("Enable Effect {insert} on {t}"),
                (Some(false), None) => format!("Disable Effect {insert} on {t}"),
                (None, None) => format!("Effect {insert} on {t}"),
            }
        }
        EditCommand::InsertRemove { track, insert } => {
            format!(
                "Delete Effect {insert} on {}",
                d.track_or_bus_name(sheet_id, track)
            )
        }
        EditCommand::InsertMove(vidcut_commands::InsertMove {
            track,
            insert,
            to_track,
            copy,
            ..
        }) => {
            let verb = if *copy { "Copy" } else { "Move" };
            let from = d.track_or_bus_name(sheet_id, track);
            match to_track
                .as_ref()
                .map(|r| d.track_or_bus_name(sheet_id, r))
                .filter(|to| to != &from)
            {
                Some(to) => format!("{verb} Effect {insert} of {from} to {to}"),
                None => format!("{verb} Effect {insert} on {from}"),
            }
        }
        EditCommand::ClipSet(vidcut_commands::ClipSet {
            clips,
            enabled,
            muted,
            gain_db,
            gain_by,
            pan,
            pan_on,
            equalizer,
            dialogue_leveler,
            compressor,
            noise_reduction,
            reverb,
            fade_in,
            fade_out,
            at,
            name,
            color,
            voice_isolation,
            voice_isolation_on,
            retime,
            render_cache,
            channel,
            ..
        }) => {
            let ids = clips.to_vec();
            set::clip_set(
                d,
                sheet_id,
                set::ClipSet {
                    clips: &ids,
                    enabled: *enabled,
                    muted: *muted,
                    gain_db: *gain_db,
                    gain_by: *gain_by,
                    pan: *pan,
                    pan_on: *pan_on,
                    equalizer,
                    dialogue_leveler,
                    compressor,
                    noise_reduction,
                    reverb,
                    fade_in,
                    fade_out,
                    at: at.as_ref(),
                    name: name.as_deref(),
                    color: color.as_deref(),
                    voice_isolation: *voice_isolation,
                    voice_isolation_on: *voice_isolation_on,
                    retime: *retime,
                    render_cache: *render_cache,
                    channel: *channel,
                },
            )
        }
        EditCommand::ClipNormalize(vidcut_commands::ClipNormalize { clips, .. }) => {
            format!(
                "Normalize the audio levels of {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::ClipLink { clips } => {
            format!("Link {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::ClipUnlink { clips } => {
            format!("Unlink {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::EditResync { clip, how, .. } => {
            let ids: Vec<ClipRef> = clip.as_ref().into_iter().cloned().collect();
            match how {
                vidcut_commands::Resync::Slip => {
                    format!("Slip {} into place", d.clips(sheet_id, &ids))
                }
                vidcut_commands::Resync::Move => {
                    format!("Move {} into place", d.clips(sheet_id, &ids))
                }
                vidcut_commands::Resync::SlipOthers => format!(
                    "Slip the clips linked to {} into place",
                    d.clips(sheet_id, &ids)
                ),
                vidcut_commands::Resync::Timecode if ids.is_empty() => "Resync Clip".to_string(),
                vidcut_commands::Resync::Timecode => {
                    format!("Resync {}", d.clips(sheet_id, &ids))
                }
                vidcut_commands::Resync::MoveOthers => format!(
                    "Move the clips linked to {} into place",
                    d.clips(sheet_id, &ids)
                ),
            }
        }
        EditCommand::ClipFadeToPlayhead { clips, fade, .. } => {
            let ids = clips.to_vec();
            match fade {
                FadeEnd::Out => {
                    format!("Fade Out to Playhead on {}", d.clips(sheet_id, &ids))
                }
                FadeEnd::In => {
                    format!("Fade In to Playhead on {}", d.clips(sheet_id, &ids))
                }
            }
        }
        EditCommand::ClipBatchFades { clips, .. } => {
            format!("Batch Fades on {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::ClipPasteAttributes(vidcut_commands::ClipPasteAttributes {
            clips, ..
        }) => {
            format!("Paste Attributes to {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::ClipRemoveAttributes { clips, .. } => {
            format!(
                "Remove Attributes of {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::AdjustmentAdd { at, .. } => {
            format!("Adjustment clip at {}", d.time(sheet_id, at.as_ref()))
        }
    }
}

fn describe_picture(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &PictureCommand,
    request: &Request,
) -> String {
    match cmd {
        PictureCommand::KeyframesAdd(vidcut_commands::KeyframesAdd {
            clips,
            param,
            at,
            value,
            ..
        }) => {
            let ids = clips.to_vec();
            format!(
                "{} keyframe on {} at {}{}",
                set::title_case(&key_param(*param)),
                d.holders(sheet_id, &ids),
                d.time(sheet_id, at.as_ref()),
                match value {
                    Some(v) => format!(", {}", key_value(*param, v)),
                    None => String::new(),
                }
            )
        }
        PictureCommand::KeyframesAddAudio { at, .. } => {
            format!("Add Audio Keyframe at {}", d.time(sheet_id, at.as_ref()))
        }
        PictureCommand::KeyframesSet(vidcut_commands::KeyframesSet {
            target,
            value,
            by,
            ease,
            in_handle,
            out_handle,
            ..
        }) => format!(
            "Change {} of {}: {}",
            d.keyframes(sheet_id, target),
            d.holders(sheet_id, &target.clips.to_vec()),
            key_change(
                target.param,
                value.as_ref(),
                by.as_ref(),
                *ease,
                in_handle.is_some() || out_handle.is_some()
            )
        ),
        PictureCommand::KeyframesMove { target, by, to } => format!(
            "Move {} of {} {}",
            d.keyframes(sheet_id, target),
            d.holders(sheet_id, &target.clips.to_vec()),
            d.by_i64(sheet_id, *by, to.as_ref())
        ),
        PictureCommand::KeyframesRemove { target } => format!(
            "Remove {} of {}",
            d.keyframes(sheet_id, target),
            d.holders(sheet_id, &target.clips.to_vec())
        ),
        PictureCommand::KeyframesCut { clip, .. } => {
            format!(
                "Cut keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesReverse { clip, .. } => {
            format!(
                "Reverse keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesScale(vidcut_commands::KeyframesScale { clip, skew, .. }) => {
            let verb = if skew.is_some() { "Skew" } else { "Scale" };
            format!(
                "{verb} keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesStep { clip, .. } => {
            format!(
                "Step keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesLoop { clip, .. } => {
            format!(
                "Loop keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesPaste { clips, at, .. } => format!(
            "Paste keyframes on {} at {}",
            d.holders(sheet_id, &clips.to_vec()),
            d.time(sheet_id, at.as_ref())
        ),
        PictureCommand::TitlesAdd(vidcut_commands::TitlesAdd { text, at, .. }) => format!(
            "Title {} at {}",
            quoted(text),
            d.time(sheet_id, at.as_ref())
        ),
        PictureCommand::TitlesSet { clip, change, .. } => set::title_set(d, sheet_id, clip, change),
        PictureCommand::GeneratorsAdd(vidcut_commands::GeneratorsAdd { at, .. }) => {
            format!("Generator at {}", d.time(sheet_id, at.as_ref()))
        }
        PictureCommand::GeneratorsSet { clip, .. } => format!(
            "Change generator {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::PictureSet { clips, change, .. } => {
            set::picture_set(d, sheet_id, &clips.to_vec(), change)
        }
        PictureCommand::EffectsAdd { clips, kind } => {
            format!(
                "Add {} to {}",
                kind.name(),
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        PictureCommand::EffectsSet { clip, effect, .. } => format!(
            "Change effect {} of {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::EffectsKey { clip, effect, .. } => format!(
            "Key effect {} of {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::EffectsReset { clip, effect } => format!(
            "Reset effect {} of {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::EffectsRemove { clip, effect } => format!(
            "Remove effect {} of {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::EffectsMove { clip, effect, to } => format!(
            "Move effect {} of {} to {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip)),
            to + 1
        ),
        PictureCommand::CompAdd { clip, tool, .. } => format!(
            "Add {} to the composition of {}",
            serde_str(tool).replace('_', " "),
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompSet { clip, node, .. } => format!(
            "Change {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompConnect {
            clip, node, from, ..
        } => match from {
            Some(from) => format!(
                "Join {from} to {node} of {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            ),
            None => format!(
                "Part an input of {node} of {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            ),
        },
        PictureCommand::CompRename { clip, node, to } => format!(
            "Rename {node} of {} to {to}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompRemove { clip, node } => format!(
            "Remove {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompPaste(vidcut_commands::CompPaste {
            clip, node, copy, ..
        }) => {
            let what = match (node.as_deref(), copy.len()) {
                (Some(n), _) => n.to_string(),
                (None, 1) => copy[0].name.clone(),
                (None, n) if n > 1 => format!("{n} nodes"),
                _ => "a node".to_string(),
            };
            format!(
                "Paste {what} into {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::CompKey(vidcut_commands::CompKey {
            clip, node, value, ..
        }) => match value {
            Some(v) => format!(
                "Key {} of {node} of {}",
                serde_str(v).replace('_', " "),
                d.clips(sheet_id, std::slice::from_ref(clip))
            ),
            None => format!(
                "Key {node} of {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            ),
        },
        PictureCommand::CompReset { clip, node } => format!(
            "Reset {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompLoop {
            clip,
            on,
            ping_pong,
        } => {
            let c = d.clips(sheet_id, std::slice::from_ref(clip));
            match (*on, *ping_pong) {
                (Some(false), _) => format!("Turn off the loop of {c}"),
                (_, Some(true)) => format!("Loop {c} with Ping Pong"),
                (_, Some(false)) => format!("Loop {c} without Ping Pong"),
                (Some(true), None) => format!("Loop {c}"),
                (None, None) => format!("Turn the loop of {c} on or off"),
            }
        }
        PictureCommand::MotionAdd { clip, node, .. } => format!(
            "Add a motion path to {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::MotionSet(vidcut_commands::MotionSet {
            clip,
            node,
            pattern,
            ..
        }) => format!(
            "Change the motion path of pattern {} of {node} of {}",
            pattern.unwrap_or(1),
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::MotionRemove { clip, node, .. } => format!(
            "Remove motion paths of {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::MotionFind(vidcut_commands::MotionFind {
            clip,
            node,
            subject,
            ..
        }) => format!(
            "Find {} paths in {node} of {}",
            subject.map_or("face".to_string(), |s| serde_str(&s)),
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::MotionTrack(vidcut_commands::MotionTrack { clip, node, .. }) => format!(
            "Track {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::PictureStabilize(vidcut_commands::PictureStabilize { clip, .. }) => {
            format!(
                "Stabilize {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::PictureReframe(vidcut_commands::PictureReframe { clips, .. }) => {
            format!("Smart Reframe {}", d.clips(sheet_id, &clips.to_vec()))
        }
        PictureCommand::PictureAnalyzeLens { clips, .. } => format!(
            "Analyze lens distortion of {}",
            d.clips(sheet_id, &clips.to_vec())
        ),
        PictureCommand::PictureClear { clips, tool } => {
            let ids = d.clips(sheet_id, &clips.to_vec());
            match tool {
                Some(vidcut_project::model::PictureTool::Crop) => {
                    format!("Reset the crop of {ids}")
                }
                Some(vidcut_project::model::PictureTool::LensCorrection) => {
                    format!("Reset the lens correction of {ids}")
                }
                Some(vidcut_project::model::PictureTool::DynamicZoom) => {
                    format!("Reset the Dynamic Zoom of {ids}")
                }
                Some(vidcut_project::model::PictureTool::Composite) => {
                    format!("Reset the composite of {ids}")
                }
                Some(vidcut_project::model::PictureTool::Composition) => {
                    format!("Remove the composition of {ids}")
                }
                Some(vidcut_project::model::PictureTool::Stabilization) => {
                    format!("Reset the stabilization of {ids}")
                }
                Some(_) => format!("Reset the transform of {ids}"),
                None => format!("Reset the picture of {ids}"),
            }
        }
        _ => fallback(request),
    }
}

fn describe_color(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &ColorCommand,
    request: &Request,
) -> String {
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
    let targets_clips = |t: &vidcut_commands::GradeTargets| {
        t.clips.as_ref().map(|c| c.to_vec()).unwrap_or_default()
    };
    match cmd {
        ColorCommand::GradeMaskRetrack { .. } => "Track the red frames of the Magic Masks".into(),
        ColorCommand::GradeSet(vidcut_commands::GradeSet { target, .. }) => {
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
        ColorCommand::GradeKeysAdd(vidcut_commands::GradeKeysAdd { target, edl, .. }) => {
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
        ColorCommand::GradeKeysSet(vidcut_commands::GradeKeysSet { target, .. }) => {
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
        ColorCommand::GradeKeysMove(vidcut_commands::GradeKeysMove { target, .. }) => {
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
        ColorCommand::GradeKeysRemove(vidcut_commands::GradeKeysRemove { target, edl, .. }) => {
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
        ColorCommand::GradeClear(vidcut_commands::GradeClear {
            target,
            all_layers,
            palette,
            auto_color,
            ..
        }) => {
            let clips = targets_clips(target);
            match palette {
                Some(vidcut_commands::GradePalette::Sizing) => {
                    format!("Reset the Input Sizing of {}", d.clips(sheet_id, &clips))
                }
                Some(vidcut_commands::GradePalette::CameraRaw) => {
                    format!("Reset Camera Raw of {}", d.clips(sheet_id, &clips))
                }
                Some(vidcut_commands::GradePalette::Effects) if target.timeline => {
                    "Reset the effect of the timeline grade".into()
                }
                Some(vidcut_commands::GradePalette::Effects)
                    if group_word(target.group).is_some() =>
                {
                    format!(
                        "Reset the effect of the {} grade of the color group of {}",
                        group_word(target.group).unwrap_or_default(),
                        d.clips(sheet_id, &clips)
                    )
                }
                Some(vidcut_commands::GradePalette::Effects) => {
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
        ColorCommand::GradeQualifierPick(vidcut_commands::GradeQualifierPick {
            target, ..
        }) => {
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
        ColorCommand::GalleryMemoryApply(vidcut_commands::GalleryMemoryApply {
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
            vidcut_project::model::AlbumKind::Powergrade => "Add PowerGrade Album".into(),
            vidcut_project::model::AlbumKind::Still => "Add Still Album".into(),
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
        ColorCommand::GradeVersionSet(vidcut_commands::GradeVersionSet {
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
            vidcut_project::model::VersionKind::Remote => "Use remote grades".to_string(),
            vidcut_project::model::VersionKind::Local => "Use local grades".to_string(),
        },
        ColorCommand::GradeVersionCopy { to } => match to {
            vidcut_project::model::VersionKind::Remote => "Copy local grades to remote".to_string(),
            vidcut_project::model::VersionKind::Local => "Copy remote grades to local".to_string(),
        },
        ColorCommand::GalleryAlbumRename { album, .. } => format!("Rename album {album}"),
        ColorCommand::GalleryAlbumRemove { album } => format!("Remove album {album}"),
        ColorCommand::GalleryRemove { stills } => match stills.to_vec().as_slice() {
            [one] => format!("Delete still {one}"),
            many => format!("Delete {} stills", many.len()),
        },
        ColorCommand::GalleryApply(vidcut_commands::GalleryApply {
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
        ColorCommand::GalleryAppend(vidcut_commands::GalleryAppend {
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
        ColorCommand::GradeRipple(vidcut_commands::GradeRipple { group: true, .. }) => {
            "Ripple Node Changes to Current Group".into()
        }
        ColorCommand::GradeRipple(vidcut_commands::GradeRipple {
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
        ColorCommand::GradeApply(vidcut_commands::GradeApply { prior: Some(1), .. }) => {
            "Apply Grade From One Clip Prior".into()
        }
        ColorCommand::GradeApply(vidcut_commands::GradeApply { prior: Some(2), .. }) => {
            "Apply Grade From Two Clips Prior".into()
        }
        ColorCommand::GradeApply(vidcut_commands::GradeApply { clips: None, .. }) => {
            "Apply Grade".into()
        }
        ColorCommand::GradeApply(vidcut_commands::GradeApply {
            clips: Some(clips), ..
        }) => format!("Apply Grade to {}", d.clips(sheet_id, &clips.to_vec())),
        ColorCommand::GradeAdd(vidcut_commands::GradeNodeAdd { target, .. }) => {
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
        ColorCommand::GradeConnect(vidcut_commands::GradeConnect { target, .. }) => {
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
        ColorCommand::GradeWindowSet(vidcut_commands::GradeWindowSet {
            target,
            frame_mode,
            ..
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
        ColorCommand::GradeWindowPaste(vidcut_commands::GradeWindowPaste { target, .. }) => {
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
        ColorCommand::GradePrinter(vidcut_commands::GradePrinter {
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
        _ => fallback(request),
    }
}

fn describe_sound(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &SoundCommand,
    request: &Request,
) -> String {
    match cmd {
        SoundCommand::SpeakersSet {
            person,
            name,
            color,
        } => set::speaker_set(d, person, name.as_deref(), color.as_deref()),
        SoundCommand::SpeakersJoin { .. } => "Join speakers".into(),
        SoundCommand::SpeakersLink { .. } => "Link speaker".into(),
        SoundCommand::SpeakersAssign(_) => "Assign words to speaker".into(),
        SoundCommand::SpeakersMatch(_) => "Match speakers by voice".into(),
        SoundCommand::SpeakersReset {} => "Reset speaker data".into(),
        SoundCommand::BusAdd { format, .. } => format!(
            "Add Bus {}",
            format.map_or_else(|| "?".into(), |f| serde_str(&f))
        ),
        SoundCommand::BusSet(p) => set::bus_set(
            d,
            sheet_id,
            set::BusSet {
                bus: p.bus,
                name: p.name.as_deref(),
                format: p.format,
                volume_db: p.volume_db,
                muted: p.muted,
                outputs: p.outputs.as_deref(),
                pan: p.pan,
                effects_in: p.effects_in,
                effects_order: p.effects_order,
                inserts: p.inserts.as_deref(),
                dynamics: &p.dynamics,
            },
        ),
        SoundCommand::BusRemove { bus } => format!("Delete Bus {bus}"),
        SoundCommand::SendAdd(p) => {
            let target = p
                .bus
                .to_vec()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" + ");
            format!(
                "Add Bus Send {} to {target}",
                d.track_or_bus_name(sheet_id, &p.track)
            )
        }
        SoundCommand::SendSet(p) => {
            format!(
                "Bus Send {} to {}",
                d.track_or_bus_name(sheet_id, &p.track),
                p.bus
            )
        }
        SoundCommand::SendRemove { track, bus, .. } => {
            format!(
                "Delete Bus Send {} to {bus}",
                d.track_or_bus_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationButton { on, .. } => match on {
            Some(true) => "Automation On".into(),
            Some(false) => "Automation Off".into(),
            None => "Toggle Automation".into(),
        },
        SoundCommand::AutomationAdd { track, param, .. } => {
            format!(
                "Add {} Point on {}",
                param_title(*param),
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationSet(a) => {
            let p = param_title(a.param);
            let what = match (a.to.is_some(), a.shift.is_some()) {
                (true, _) => format!("Move {p} Point"),
                (false, true) => format!("Move {p} Points"),
                (false, false) => format!("Change {p} Points"),
            };
            format!("{what} on {}", d.track_or_vca_name(sheet_id, &a.track))
        }
        SoundCommand::AutomationRemove(p) => {
            format!(
                "Remove {} Points on {}",
                param_title(p.param),
                d.track_or_vca_name(sheet_id, &p.track)
            )
        }
        SoundCommand::AutomationTrim(p) => {
            format!(
                "Trim {} Range on {}",
                param_title(p.param),
                d.track_or_vca_name(sheet_id, &p.track)
            )
        }
        SoundCommand::AutomationNudge { track, param, .. } => {
            format!(
                "Nudge {} Range on {}",
                param_title(*param),
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationDraw { track, param, .. } => {
            format!(
                "Draw {} Points on {}",
                param_title(*param),
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationCut { track, param, .. } => {
            format!(
                "Cut {} Points on {}",
                param_title(*param),
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationPaste(p) => {
            format!(
                "Paste Automation on {}",
                d.track_or_vca_name(sheet_id, &p.track)
            )
        }
        SoundCommand::AutomationClear { track, .. } => {
            format!(
                "Clear Track Automation of {}",
                d.track_or_vca_name(sheet_id, track)
            )
        }
        SoundCommand::AutomationRecord { .. } => "Record Automation".into(),
        SoundCommand::VcaAssign { strip, vca } => {
            let s = d.strip_name(sheet_id, strip);
            match vca {
                Some(vca) => format!("Assign {s} to {vca}"),
                None => format!("No VCA for {s}"),
            }
        }
        SoundCommand::VcaSet(p) => set::vca_set(
            d,
            set::VcaSet {
                vca: p.vca,
                volume_db: p.volume_db,
                muted: p.muted,
                solo: p.solo,
                automation_armed: p.automation_armed,
            },
        ),
        SoundCommand::MixerPreview { strip, volume_db } => {
            format!(
                "{} fader at {} (heard, not kept)",
                d.strip_name(sheet_id, strip),
                db(*volume_db)
            )
        }
        SoundCommand::LoudnessGet {} => "Read the loudness meter".into(),
        SoundCommand::LoudnessReset {} => "Reset the loudness meter".into(),
        SoundCommand::LoudnessSet { running, absolute } => {
            let mut parts = Vec::new();
            match running {
                Some(true) => parts.push("start"),
                Some(false) => parts.push("pause"),
                None => {}
            }
            match absolute {
                Some(true) => parts.push("show LUFS"),
                Some(false) => parts.push("show LU"),
                None => {}
            }
            match parts.is_empty() {
                true => "Loudness meter".into(),
                false => format!("Loudness meter: {}", parts.join(", ")),
            }
        }
        _ => fallback(request),
    }
}

fn describe_subtitles(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &SubtitlesCommand,
    request: &Request,
) -> String {
    match cmd {
        SubtitlesCommand::SubtitlesAdd(p) => {
            format!(
                "Subtitle {} at {}",
                quoted(&p.text),
                d.time(sheet_id, p.at.as_ref())
            )
        }
        SubtitlesCommand::SubtitlesSet(p) => set::cue_set(
            d,
            sheet_id,
            set::CueSet {
                cue: &p.cue,
                text: p.text.as_deref(),
                start: p.start.as_ref(),
                end: p.end.as_ref(),
                place: p.place,
                words: p.words.as_deref(),
                speaker: p.speaker.as_deref(),
                color: p.color.as_deref(),
            },
        ),
        SubtitlesCommand::SubtitlesSetWord { cue, word, .. } => format!(
            "Style word {} of {}",
            word + 1,
            d.cues(sheet_id, std::slice::from_ref(cue))
        ),
        SubtitlesCommand::SubtitlesMove {
            cues,
            track: Some(track),
            ..
        } => format!(
            "Move {} to {}",
            d.cues(sheet_id, &cues.to_vec()),
            d.subtitle_name(sheet_id, track)
        ),
        SubtitlesCommand::SubtitlesMove { cues, by, to, .. } => format!(
            "Move {} {}",
            d.cues(sheet_id, &cues.to_vec()),
            d.by_spec(sheet_id, by.as_ref(), to.as_ref())
        ),
        SubtitlesCommand::SubtitlesRemove { cues } => {
            format!("Remove {}", d.cues(sheet_id, &cues.to_vec()))
        }
        SubtitlesCommand::SubtitlesSplit { cue, at } => format!(
            "Split {} at {}",
            d.cues(sheet_id, std::slice::from_ref(cue)),
            d.time(sheet_id, at.as_ref())
        ),
        SubtitlesCommand::SubtitlesJoin { cues } => {
            format!("Join {}", d.cues(sheet_id, &cues.to_vec()))
        }
        SubtitlesCommand::SubtitlesMatchSpeaker { cue } => format!(
            "Match the speaker's cues to {}",
            d.cues(sheet_id, std::slice::from_ref(cue))
        ),
        SubtitlesCommand::SubtitlesImport(p) => match (&p.media, &p.path) {
            (Some(media), _) => format!("Insert subtitles {}", d.media(&[*media])),
            (None, Some(path)) => format!("Import subtitles {}", file_name(path)),
            (None, None) => "Import subtitles ?".into(),
        },
        SubtitlesCommand::SubtitlesExport(p) => {
            format!("Export subtitles to {}", file_name(&p.out))
        }
        SubtitlesCommand::SubtitlesTranscribe(p) => match &p.range {
            Some(range) => format!(
                "Create Subtitles from Audio in {}",
                d.range(sheet_id, Some(range))
            ),
            None => "Create Subtitles from Audio".into(),
        },
        SubtitlesCommand::SubtitlesRetime(p) => match &p.track {
            Some(track) => format!("Re-time {} to the speech", d.subtitle_name(sheet_id, track)),
            None => "Re-time subtitles to the speech".into(),
        },
        SubtitlesCommand::SubtitlesTimeWords(p) => match (&p.cues, &p.track) {
            (Some(cues), _) if !cues.to_vec().is_empty() => {
                let ids = cues.to_vec();
                format!("Update Word Timings on {}", d.cues(sheet_id, &ids))
            }
            (_, Some(track)) => format!(
                "Synchronize Word Timings on {}",
                d.subtitle_name(sheet_id, track)
            ),
            _ => "Synchronize Word Timings".into(),
        },
        SubtitlesCommand::SubtitlesList { .. } => fallback(request),
    }
}

fn describe_window(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &WindowCommand,
    request: &Request,
) -> String {
    match cmd {
        WindowCommand::ViewerMarksSet(vidcut_commands::ViewerMarksSet {
            mark_in,
            out,
            duration,
            ..
        }) => format!(
            "Multi Source marks: {}",
            d.in_out(sheet_id, mark_in.as_ref(), out.as_ref(), duration.as_ref())
        ),
        WindowCommand::ViewerMarksClear {} => "Clear the Multi Source marks".to_string(),
        WindowCommand::FrameRender(vidcut_commands::FrameRender { at, .. }) => {
            format!("Render the frame at {}", d.time(sheet_id, Some(at)))
        }
        WindowCommand::FrameScope(vidcut_commands::FrameScope { at, scope, .. }) => format!(
            "Render the {} of the frame at {}",
            serde_str(scope),
            d.time(sheet_id, Some(at))
        ),
        WindowCommand::ViewerSet(vidcut_commands::ViewerSet {
            mode,
            display,
            reset_timer1,
            paste,
            angle,
            alone,
            ..
        }) => format!(
            "Viewer: {}",
            viewer_desc(
                *mode,
                *display,
                *reset_timer1,
                paste.as_deref(),
                *angle,
                *alone,
            )
        ),
        WindowCommand::ViewerGuides(g) => match g.enabled {
            Some(true) => "Framing guides on".into(),
            Some(false) => "Framing guides off".into(),
            None if *g == vidcut_settings::preferences::GuidesPatch::default() => {
                "Framing guides on or off".into()
            }
            None => format!("Viewer guides: {}", compact_request(request)),
        },
        WindowCommand::ViewerScopes(_) => format!("Viewer scopes: {}", compact_request(request)),
        WindowCommand::ViewerLoad(vidcut_commands::ViewerLoad {
            media,
            compound,
            timeline,
            generator,
            ..
        }) => format!(
            "Show {} in the viewer",
            d.source_parts(
                *media,
                compound.as_ref(),
                timeline.as_ref(),
                *generator,
                false,
            )
        ),
        WindowCommand::ViewerMatchFrame { .. } => "Match Frame".into(),
        WindowCommand::ViewerSwap {} => "Swap Timeline and Source Viewer".into(),
        WindowCommand::PlayerPlay { .. } => "Play".into(),
        WindowCommand::PlayerPause { .. } => "Pause".into(),
        WindowCommand::PlayerToggle { .. } => "Play or pause".into(),
        WindowCommand::PlayerSeek { at, .. } => format!("Go to {}", d.time(sheet_id, Some(at))),
        WindowCommand::PlayerStep(vidcut_commands::PlayerStep { frames: n, .. }) => {
            format!("Step {}", frames(*n))
        }
        WindowCommand::PlayerMute { mute } => match mute {
            Some(true) => "Mute the viewer".into(),
            Some(false) => "Unmute the viewer".into(),
            None => "Mute or unmute the viewer".into(),
        },
        WindowCommand::PlayerStats { show } => match show {
            Some(true) => "Show stats for nerds".into(),
            Some(false) => "Hide stats for nerds".into(),
            None => "Show or hide stats for nerds".into(),
        },
        WindowCommand::PlayerAudioScrubbing { on } => match on {
            Some(true) => "Audio scrubbing on".into(),
            Some(false) => "Audio scrubbing off".into(),
            None => "Audio scrubbing on or off".into(),
        },
        WindowCommand::PlayerPostRoll { on } => match on {
            Some(true) => "Playback post-roll on".into(),
            Some(false) => "Playback post-roll off".into(),
            None => "Playback post-roll on or off".into(),
        },
        WindowCommand::PlayerLoop { on } => match on {
            Some(true) => "Loop playback on".into(),
            Some(false) => "Loop playback off".into(),
            None => "Loop playback on or off".into(),
        },
        WindowCommand::PlayerBounds { from: None, .. } => "Play without bounds".into(),
        WindowCommand::PlayerBounds { .. } => format!("Play bounds: {}", compact_request(request)),
        WindowCommand::GuiShow(vidcut_commands::GuiShow { panel, .. }) => {
            format!("Show {}", serde_str(panel))
        }
        WindowCommand::GuiClose { panel } => format!("Close {}", serde_str(panel)),
        WindowCommand::GuiViewerOverlay { on } => match on {
            Some(true) => "Viewer overlay on".into(),
            Some(false) => "Viewer overlay off".into(),
            None => "Viewer overlay on or off".into(),
        },
        WindowCommand::GuiPage(vidcut_commands::GuiPage { page, .. }) => {
            format!("Show the {} page", serde_str(page))
        }
        WindowCommand::GuiNodes(vidcut_commands::GuiNodes { nodes, .. }) => {
            match nodes.as_slice() {
                [] => "Select no nodes".into(),
                n => format!("Select nodes {}", n.join(", ")),
            }
        }
        WindowCommand::GuiViewers { .. } => format!("Viewers: {}", compact_request(request)),
        WindowCommand::GuiPageTime { .. } => {
            format!("Effects page playhead: {}", compact_request(request))
        }
        WindowCommand::GuiTarget { track } => {
            format!("Target track {}", d.track_name(sheet_id, track))
        }
        WindowCommand::GuiTimeline {
            options,
            track_heights,
        } => {
            let resolved =
                (track_heights.keys().any(|k| matches!(k, TrackRef::Id(_)))).then(|| {
                    let heights = (track_heights.iter())
                        .map(|(k, &v)| (TrackRef::Name(d.track_name(sheet_id, k)), v))
                        .collect();
                    Request::Window(WindowCommand::GuiTimeline {
                        options: options.clone(),
                        track_heights: heights,
                    })
                });
            format!(
                "Timeline view: {}",
                compact_request(resolved.as_ref().unwrap_or(request))
            )
        }
        WindowCommand::GuiStackedTimelines(p) => {
            let resolved = p
                .timeline
                .as_ref()
                .filter(|t| matches!(t, TimelineRef::Id(_)))
                .map(|t| {
                    let mut copy = p.clone();
                    copy.timeline = Some(TimelineRef::Name(d.timeline(std::slice::from_ref(t))));
                    Request::Window(WindowCommand::GuiStackedTimelines(copy))
                });
            format!(
                "Stacked timelines: {}",
                compact_request(resolved.as_ref().unwrap_or(request))
            )
        }
        WindowCommand::GuiAutomation { tracks, pencil }
            if tracks
                .0
                .iter()
                .any(|(k, _)| matches!(k, TrackOrVcaRef::Id(TrackOrVca::Track(_)))) =>
        {
            let rows = tracks
                .0
                .iter()
                .map(|(k, v)| (TrackOrVcaRef::Name(d.track_or_vca_name(sheet_id, k)), *v))
                .collect();
            fallback(&Request::Window(WindowCommand::GuiAutomation {
                tracks: vidcut_commands::AutomationRows(rows),
                pencil: *pencil,
            }))
        }
        WindowCommand::GuiTrimEditor(p) if matches!(p.track, Some(TrackRef::Id(_))) => {
            let mut copy = p.clone();
            copy.track = p
                .track
                .as_ref()
                .map(|t| TrackRef::Name(d.track_name(sheet_id, t)));
            fallback(&Request::Window(WindowCommand::GuiTrimEditor(copy)))
        }
        WindowCommand::GuiAudioZoom { seconds } => {
            format!("Audio Track zoom: {} s", serde_json::json!(seconds))
        }
        WindowCommand::GuiWorkspace { .. } => {
            format!("Edit page layout: {}", compact_request(request))
        }
        WindowCommand::GuiScreenshot { .. } => "Screenshot".into(),
        _ => fallback(request),
    }
}

fn describe_export(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &ExportCommand,
    request: &Request,
) -> String {
    match cmd {
        ExportCommand::ExportStart(p) => format!("Export {}", file_name(&p.output)),
        ExportCommand::ExportPlan(p) => format!("Plan an export to {}", file_name(&p.output)),
        ExportCommand::JobsCancel { job } => format!("Cancel job {job}"),
        ExportCommand::JobsPause { job } => format!("Pause job {job}"),
        ExportCommand::JobsResume { job } => format!("Resume job {job}"),
        ExportCommand::JobsRewind { job, to } => {
            format!("Rewind job {job} to {}", d.time(sheet_id, Some(to)))
        }
        ExportCommand::RenderAdd(p) => format!("Add {} to the render queue", file_name(&p.output)),
        ExportCommand::RenderUpdate { job, .. } => format!("Update render job {job}"),
        ExportCommand::RenderRemove { jobs } => format!(
            "Delete render jobs {}",
            jobs.to_vec()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ExportCommand::RenderMove { job, to } => format!("Move render job {job} to {to}"),
        ExportCommand::RenderRename { job, name } => format!("Rename render job {job} to {name}"),
        ExportCommand::RenderClear { all: true } => "Clear the render queue".into(),
        ExportCommand::RenderClear { all: false } => "Clear the rendered jobs".into(),
        ExportCommand::RenderClearStatus { jobs } => match jobs {
            None => "Clear the status of the render jobs".into(),
            Some(j) => match j.to_vec().as_slice() {
                [] => "Clear the status of the render jobs".into(),
                list => format!(
                    "Clear the status of render jobs {}",
                    list.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            },
        },
        _ => fallback(request),
    }
}

fn fallback(request: &Request) -> String {
    let method = request.method();
    let p = compact_request(request);
    if p.is_empty() {
        method
    } else {
        format!("{method} {p}")
    }
}

fn compact_request(request: &Request) -> String {
    let Ok(Value::Object(mut m)) = serde_json::to_value(request) else {
        return String::new();
    };
    let Some(params) = m.remove("params") else {
        return String::new();
    };
    compact(&params)
}

fn compact(params: &Value) -> String {
    let Some(o) = params.as_object() else {
        return String::new();
    };
    o.iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| match v {
            Value::String(s) => format!("{k} {s}"),
            other => format!("{k} {other}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn asked(
    transition: Option<&PictureTransition>,
    audio_transition: Option<&AudioTransition>,
) -> (&'static str, &'static str) {
    if matches!(audio_transition, Some(AudioTransition::CrossFade { .. })) && transition.is_none() {
        return ("a cross fade", "cross fades");
    }
    match transition {
        Some(PictureTransition::Wipe { .. }) => ("a wipe", "wipes"),
        Some(PictureTransition::Push { .. }) => ("a push", "pushes"),
        Some(PictureTransition::Slide { .. }) => ("a slide", "slides"),
        Some(PictureTransition::SmoothCut { .. }) => ("a smooth cut", "smooth cuts"),
        _ => ("a dissolve", "dissolves"),
    }
}

fn group_word(group: Option<GroupGrade>) -> Option<&'static str> {
    match group {
        Some(GroupGrade::Pre) => Some("Pre-Clip"),
        Some(GroupGrade::Post) => Some("Post-Clip"),
        None => None,
    }
}

fn kind_word(kind: Option<vidcut_project::model::VersionKind>) -> &'static str {
    match kind {
        Some(vidcut_project::model::VersionKind::Local) => "local ",
        Some(vidcut_project::model::VersionKind::Remote) => "remote ",
        None => "",
    }
}

fn edit_side(side: Option<&TrimSide>) -> &'static str {
    match side {
        Some(TrimSide::Out) => "the Out of the edit",
        Some(TrimSide::In) => "the In of the edit",
        Some(TrimSide::Audio) => "the audio edit",
        _ => "the edit",
    }
}

fn track_or(d: &Words<'_>, sheet_id: &SheetId, track: Option<&TrackRef>, default: &str) -> String {
    match track {
        Some(t) => format!(" on {}", d.track_name(sheet_id, t)),
        None => format!(" on {default}"),
    }
}

fn edge_word(edge: Edge) -> &'static str {
    match edge {
        Edge::Head => "start",
        Edge::Tail => "end",
    }
}

fn ease_name(ease: vidcut_project::model::Ease) -> &'static str {
    match ease {
        vidcut_project::model::Ease::EaseIn => "Ease In",
        vidcut_project::model::Ease::EaseOut => "Ease Out",
        vidcut_project::model::Ease::EaseInOut => "Ease In and Out",
        vidcut_project::model::Ease::Linear => "Linear",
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

fn viewer_desc(
    mode: Option<vidcut_commands::ViewerMode>,
    display: Option<vidcut_commands::TimecodeDisplay>,
    reset_timer1: bool,
    paste: Option<&str>,
    angle: Option<MediaId>,
    alone: Option<bool>,
) -> String {
    if let Some(mode) = mode {
        return match mode {
            vidcut_commands::ViewerMode::Timeline => "Timeline".into(),
            vidcut_commands::ViewerMode::SourceClip => "Source Clip".into(),
            vidcut_commands::ViewerMode::SourceTape => "Source Tape".into(),
            vidcut_commands::ViewerMode::MultiSource => "Multi Source".into(),
        };
    }
    let mut parts = Vec::new();
    if let Some(d) = display {
        parts.push(
            match d {
                vidcut_commands::TimecodeDisplay::Auto => "Auto",
                vidcut_commands::TimecodeDisplay::SourceTimecode => "Source Timecode",
                vidcut_commands::TimecodeDisplay::SourceFrame => "Source Frame",
                vidcut_commands::TimecodeDisplay::RecordTimecode => "Record Timecode",
                vidcut_commands::TimecodeDisplay::RecordFrame => "Record Frame",
                vidcut_commands::TimecodeDisplay::Timer1 => "Timer 1",
                vidcut_commands::TimecodeDisplay::Timer2 => "Timer 2",
            }
            .into(),
        );
    }
    if reset_timer1 {
        parts.push("Reset Timer 1".into());
    }
    if let Some(text) = paste {
        parts.push(format!("Paste {text}"));
    }
    if let Some(angle) = angle {
        parts.push(format!("Camera of {angle}"));
    }
    match alone {
        Some(true) => parts.push("One Camera".into()),
        Some(false) => parts.push("Grid".into()),
        None => {}
    }
    match parts.as_slice() {
        [] => "?".into(),
        [one] => one.clone(),
        _ => parts.join(", "),
    }
}

fn key_param(param: KeyParam) -> String {
    match param {
        KeyParam::Effect(e) => serde_str(&e.value).replace('_', " "),
        other => serde_str(&other).replace('_', " "),
    }
}

fn key_value(param: KeyParam, v: &KeyValue) -> String {
    if param == KeyParam::Volume
        && let KeyValue::Scalar(n) = v
    {
        return db(*n);
    }
    match v {
        KeyValue::Scalar(n) => serde_json::json!(n).to_string(),
        KeyValue::Pair([x, y]) => {
            format!("[{},{}]", serde_json::json!(x), serde_json::json!(y))
        }
    }
}

fn key_change(
    param: KeyParam,
    value: Option<&KeyValue>,
    by: Option<&KeyValue>,
    ease: Option<Ease>,
    handles: bool,
) -> String {
    let mut parts = Vec::new();
    if let Some(v) = value {
        parts.push(key_value(param, v));
    }
    if let Some(b) = by {
        parts.push(format!("by {}", key_value(param, b)));
    }
    if let Some(e) = ease {
        parts.push(ease_name(e).to_string());
    }
    if handles {
        parts.push("the curve".into());
    }
    parts.join(", ")
}

fn serde_str<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => String::new(),
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn files(paths: &[std::path::PathBuf]) -> String {
    match paths.len() {
        0 => "?".into(),
        1..=3 => paths
            .iter()
            .map(|p| file_name(p))
            .collect::<Vec<_>>()
            .join(", "),
        n => format!("{n} files"),
    }
}

fn bin_name(bin: Option<&str>) -> String {
    match bin {
        Some("") | None => "Master".into(),
        Some(b) => b.to_string(),
    }
}

fn named(name: Option<&str>) -> String {
    match name {
        Some(n) if !n.is_empty() => format!(" \u{201c}{n}\u{201d}"),
        _ => String::new(),
    }
}

fn clip_of(r: &HolderRef) -> Option<ClipId> {
    match r {
        HolderRef::Clip(ClipRef::Id(id)) => Some(*id),
        _ => None,
    }
}

fn quoted(text: &str) -> String {
    let plain = vidcut_project::cue_text::plain(text).replace('\n', " ");
    let short: String = plain.chars().take(40).collect();
    if short.len() < plain.len() {
        format!("\u{201c}{}\u{2026}\u{201d}", short.trim_end())
    } else {
        format!("\u{201c}{short}\u{201d}")
    }
}

fn db(d: f64) -> String {
    format!("{d:+.1} dB")
}

fn frames(n: i64) -> String {
    if n.abs() == 1 {
        format!("{n} frame")
    } else {
        format!("{n} frames")
    }
}

fn effect_title(effect: vidcut_project::model::InsertEffect) -> &'static str {
    match effect {
        vidcut_project::model::InsertEffect::NoiseReduction => "Noise Reduction",
        vidcut_project::model::InsertEffect::Reverb => "Reverb",
        vidcut_project::model::InsertEffect::Plugin => "Effect",
    }
}

fn param_title(param: vidcut_project::automation::Param) -> &'static str {
    match param {
        vidcut_project::automation::Param::Pan => "Pan",
        vidcut_project::automation::Param::Mute => "Mute",
        vidcut_project::automation::Param::Fader => "Fader",
    }
}

struct Words<'a> {
    project: Option<&'a Project>,
    playhead: Option<i64>,
}

impl Words<'_> {
    fn tc(&self, n: i64) -> String {
        match self.project {
            Some(p) => p.timecode(n),
            None => n.to_string(),
        }
    }

    fn raw_tc(&self, t: &TimeSpec) -> String {
        match t {
            TimeSpec::Keyword(Keyword::Playhead) => "the playhead".into(),
            other => other.to_string(),
        }
    }

    fn time(&self, sheet_id: &SheetId, t: Option<&TimeSpec>) -> String {
        let Some(t) = t else {
            return match (self.playhead, self.project) {
                (Some(f), Some(p)) => p.timecode(f),
                _ => "the playhead".into(),
            };
        };
        self.time_spec(sheet_id, t)
    }

    fn time_spec(&self, sheet_id: &SheetId, t: &TimeSpec) -> String {
        match (t, self.project) {
            (TimeSpec::Frames(f), Some(p)) => p.timecode(*f),
            (TimeSpec::Frames(f), None) => format!("{f}f"),
            (_, Some(p)) => p
                .time_context(sheet_id, self.playhead)
                .resolve(t)
                .map_or_else(|_| self.raw_tc(t), |f| p.timecode(f)),
            (_, None) => self.raw_tc(t),
        }
    }

    fn frame_time(&self, sheet_id: &SheetId, t: Option<&TimeSpec>) -> Option<i64> {
        let Some(t) = t else {
            return self.playhead;
        };
        match t {
            TimeSpec::Frames(f) => Some(*f),
            _ => self
                .project?
                .time_context(sheet_id, self.playhead)
                .resolve(t)
                .ok(),
        }
    }

    fn length(&self, sheet_id: &SheetId, t: &TimeSpec) -> String {
        let f = match (t, self.project) {
            (TimeSpec::Frames(n), _) => Some(*n),
            (_, Some(p)) => p.time_context(sheet_id, None).duration(t).ok(),
            (_, None) => None,
        };
        match (f, self.project) {
            (Some(f), Some(p)) => p.length_timecode(f),
            _ => t.to_string(),
        }
    }

    fn range(&self, sheet_id: &SheetId, r: Option<&RangeSpec>) -> String {
        match (r, self.project) {
            (Some(r), Some(p)) => p.time_context(sheet_id, None).range(r).map_or_else(
                |_| r.to_string(),
                |(a, b)| format!("{}\u{2013}{}", p.timecode(a), p.timecode(b)),
            ),
            (Some(r), None) => r.to_string(),
            (None, _) => "the timeline marks".into(),
        }
    }

    fn source_range(&self, media: Option<MediaId>, r: Option<&RangeSpec>) -> Option<String> {
        let r = r?;
        let p = self.project?;
        let m = p.media(media?)?;
        let (a, b) = crate::editor::media_context(p, m, None).range(r).ok()?;
        Some(format!(
            "{}\u{2013}{}",
            p.clip_timecode(m, a),
            p.clip_timecode(m, b)
        ))
    }

    fn media(&self, ids: &[MediaId]) -> String {
        if ids.is_empty() {
            return "?".into();
        }
        let name = |id: &MediaId| {
            self.project
                .and_then(|p| p.media(*id))
                .map(|m| m.name.clone())
                .unwrap_or_else(|| id.to_string())
        };
        match ids.len() {
            1..=3 => ids.iter().map(name).collect::<Vec<_>>().join(", "),
            n => format!("{} and {} more", name(&ids[0]), n - 1),
        }
    }

    fn pool_items(&self, ids: &[PoolItemId]) -> String {
        if ids.is_empty() {
            return "?".into();
        }
        let name = |id: &PoolItemId| match id {
            PoolItemId::Media(id) => self
                .project
                .and_then(|p| p.media(*id))
                .map(|m| m.name.clone())
                .unwrap_or_else(|| id.to_string()),
            PoolItemId::Timeline(id) => self
                .project
                .and_then(|p| p.find_timeline(*id))
                .map(|t| t.name.clone())
                .unwrap_or_else(|| id.to_string()),
        };
        match ids.len() {
            1..=3 => ids.iter().map(name).collect::<Vec<_>>().join(", "),
            n => format!("{} and {} more", name(&ids[0]), n - 1),
        }
    }

    fn media_or(&self, ids: &[MediaId], all: &str) -> String {
        if ids.is_empty() {
            all.into()
        } else {
            self.media(ids)
        }
    }

    fn flagged(&self, sheet_id: &SheetId, media: &[MediaId], clips: &[ClipRef]) -> String {
        match media.is_empty() {
            true => self.clips(sheet_id, clips),
            false => self.media(media),
        }
    }

    fn track_id_place(&self, sheet_id: &SheetId, id: TrackId) -> String {
        self.project
            .and_then(|p| p.tracks(sheet_id).place_of(id))
            .unwrap_or_else(|| id.to_string())
    }

    fn subtitle_id_place(&self, sheet_id: &SheetId, id: SubtitleTrackId) -> String {
        self.project
            .and_then(|p| p.subtitles(sheet_id).iter().position(|t| t.id == id))
            .map_or_else(
                || id.to_string(),
                vidcut_project::model::SubtitleTrack::place,
            )
    }

    pub(super) fn track_name(&self, sheet_id: &SheetId, r: &TrackRef) -> String {
        match r {
            TrackRef::Id(id) => self.track_id_place(sheet_id, *id),
            TrackRef::Slot(slot) => slot.to_string(),
            TrackRef::Name(name) => name.clone(),
        }
    }

    fn subtitle_name(&self, sheet_id: &SheetId, r: &SubtitleTrackRef) -> String {
        match r {
            SubtitleTrackRef::Id(id) => self.subtitle_id_place(sheet_id, *id),
            SubtitleTrackRef::Slot(slot) => slot.to_string(),
            SubtitleTrackRef::Name(name) => name.clone(),
        }
    }

    pub(super) fn any_track_name(&self, sheet_id: &SheetId, r: &AnyTrackRef) -> String {
        match r {
            AnyTrackRef::Id(AnyTrackId::Track(id)) => self.track_id_place(sheet_id, *id),
            AnyTrackRef::Id(AnyTrackId::Subtitle(id)) => self.subtitle_id_place(sheet_id, *id),
            AnyTrackRef::Slot(slot) => slot.to_string(),
            AnyTrackRef::Name(name) => name.clone(),
        }
    }

    pub(super) fn track_or_bus_name(&self, sheet_id: &SheetId, r: &TrackOrBusRef) -> String {
        match r {
            TrackOrBusRef::Id(BusOrTrack::Bus(id)) => id.to_string(),
            TrackOrBusRef::Id(BusOrTrack::Track(id)) => self.track_id_place(sheet_id, *id),
            TrackOrBusRef::Slot(slot) => slot.to_string(),
            TrackOrBusRef::Name(name) => name.clone(),
        }
    }

    fn track_or_vca_name(&self, sheet_id: &SheetId, r: &TrackOrVcaRef) -> String {
        match r {
            TrackOrVcaRef::Id(TrackOrVca::Track(id)) => self.track_id_place(sheet_id, *id),
            TrackOrVcaRef::Id(TrackOrVca::Vca(id)) => id.to_string(),
            TrackOrVcaRef::Slot(slot) => slot.to_string(),
            TrackOrVcaRef::Name(name) => name.clone(),
        }
    }

    fn strip_name(&self, sheet_id: &SheetId, r: &StripRef) -> String {
        match r {
            StripRef::Id(Strip::Track(id)) => self.track_id_place(sheet_id, *id),
            StripRef::Id(Strip::Bus(id)) => id.to_string(),
            StripRef::Id(Strip::Vca(id)) => id.to_string(),
            StripRef::Slot(slot) => slot.to_string(),
            StripRef::Name(name) => name.clone(),
        }
    }

    fn timeline(&self, ids: &[TimelineRef]) -> String {
        let name = |id: &TimelineRef| {
            (self.project)
                .and_then(|p| {
                    lookup::timelines::find(p, id)
                        .ok()
                        .and_then(|t| p.find_timeline(t).map(|t| t.name.clone()))
                })
                .unwrap_or_else(|| id.to_string())
        };
        match ids.len() {
            0 => "?".into(),
            1..=3 => ids.iter().map(name).collect::<Vec<_>>().join(", "),
            n => format!("{} and {} more", name(&ids[0]), n - 1),
        }
    }

    fn resolve_clips(&self, sheet_id: &SheetId, clips: &[ClipRef]) -> Vec<HolderRef> {
        clips
            .iter()
            .map(|r| match (self.project, r) {
                (Some(p), r @ ClipRef::At(_)) => HolderRef::Clip(
                    crate::editor::resolve_clip(p, sheet_id, r, None)
                        .map_or_else(|_| r.clone(), ClipRef::Id),
                ),
                (_, r) => HolderRef::Clip(r.clone()),
            })
            .collect()
    }

    fn resolve_holders(&self, sheet_id: &SheetId, holders: &[HolderRef]) -> Vec<HolderRef> {
        holders
            .iter()
            .map(|r| match (self.project, r) {
                (Some(p), HolderRef::Clip(r @ ClipRef::At(_))) => HolderRef::Clip(
                    crate::editor::resolve_clip(p, sheet_id, r, None)
                        .map_or_else(|_| r.clone(), ClipRef::Id),
                ),
                (_, r) => r.clone(),
            })
            .collect()
    }

    fn clip_list(&self, sheet_id: &SheetId, clips: &[ClipRef]) -> Vec<Timed<&Clip>> {
        let Some(p) = self.project else {
            return Vec::new();
        };
        self.resolve_clips(sheet_id, clips)
            .iter()
            .filter_map(|id| p.clip(sheet_id, clip_of(id)?))
            .collect()
    }

    fn clip_text(&self, sheet_id: &SheetId, r: &ClipRef) -> String {
        match r {
            ClipRef::Id(id) => id.to_string(),
            ClipRef::At(on) => format!("{}@{}", self.track_name(sheet_id, &on.track), on.at),
        }
    }

    fn cue_text(&self, sheet_id: &SheetId, r: &CueRef) -> String {
        match r {
            CueRef::Id(id) => id.to_string(),
            CueRef::At(on) => format!("{}@{}", self.subtitle_name(sheet_id, &on.track), on.at),
        }
    }

    fn holder_text(&self, sheet_id: &SheetId, id: &HolderRef) -> String {
        match id {
            HolderRef::Clip(r) => self.clip_text(sheet_id, r),
            HolderRef::Cue(r) => self.cue_text(sheet_id, r),
        }
    }

    fn clip_name(&self, sheet_id: &SheetId, id: &HolderRef) -> String {
        let Some(p) = self.project else {
            return self.holder_text(sheet_id, id);
        };
        let cue = match id {
            HolderRef::Cue(r) => crate::editor::resolve_cue(p, sheet_id, r, self.playhead)
                .ok()
                .and_then(|q| p.cue(sheet_id, q)),
            HolderRef::Clip(_) => None,
        };
        match clip_of(id).and_then(|c| p.any_clip(sheet_id, c)) {
            Some(c) => match (&c.name, &c.title()) {
                (Some(n), _) if !n.is_empty() => n.clone(),
                (_, Some(t)) => quoted(&t.label()),
                _ => p
                    .clip_name(&c)
                    .unwrap_or_else(|| self.holder_text(sheet_id, id)),
            },
            None => cue.map_or_else(
                || self.holder_text(sheet_id, id),
                |q| quoted(&vidcut_project::cue_text::plain(&q.text).replace('\n', " ")),
            ),
        }
    }

    fn names_of(&self, sheet_id: &SheetId, ids: &[HolderRef]) -> String {
        match ids {
            [] => "the selected clips".into(),
            [one] => self.clip_name(sheet_id, one),
            [a, b] if self.clip_name(sheet_id, a) != self.clip_name(sheet_id, b) => {
                format!(
                    "{} and {}",
                    self.clip_name(sheet_id, a),
                    self.clip_name(sheet_id, b)
                )
            }
            _ => format!("{} clips", ids.len()),
        }
    }

    fn clips(&self, sheet_id: &SheetId, clips: &[ClipRef]) -> String {
        self.names_of(sheet_id, &self.resolve_clips(sheet_id, clips))
    }

    fn holders(&self, sheet_id: &SheetId, holders: &[HolderRef]) -> String {
        self.names_of(sheet_id, &self.resolve_holders(sheet_id, holders))
    }

    fn place(&self, sheet_id: &SheetId, clips: &[ClipRef], edge: Option<Edge>) -> String {
        let ids = self.resolve_clips(sheet_id, clips);
        let (Some(p), [id]) = (self.project, ids.as_slice()) else {
            return String::new();
        };
        let Some((t, c)) = clip_of(id).and_then(|id| p.find_clip(sheet_id, id)) else {
            return String::new();
        };
        let clip = p.tracks(sheet_id).at(t).clips.at(c);
        let at = match edge {
            Some(Edge::Tail) => clip.end(),
            _ => clip.start,
        };
        format!(
            " at {} on {}",
            p.timecode(at),
            p.tracks(sheet_id).at(t).place()
        )
    }

    fn track_of(&self, sheet_id: &SheetId, clips: &[ClipRef]) -> Option<String> {
        let p = self.project?;
        let ids = self.resolve_clips(sheet_id, clips);
        let (t, _) = p.find_clip(sheet_id, clip_of(ids.first()?)?)?;
        Some(format!(" on {}", p.tracks(sheet_id).at(t).place()))
    }

    fn on_media(&self, sheet_id: &SheetId, media: Option<&Media>, t: &TimeSpec) -> String {
        let (Some(m), Some(p)) = (media, self.project) else {
            return self.time(sheet_id, Some(t));
        };
        match t {
            TimeSpec::Frames(f) => p.clip_timecode(m, *f),
            _ => crate::editor::media_context(p, m, None)
                .resolve(t)
                .map_or_else(|_| self.raw_tc(t), |f| p.clip_timecode(m, f)),
        }
    }

    fn on_media_opt(
        &self,
        sheet_id: &SheetId,
        media: Option<&Media>,
        t: Option<&TimeSpec>,
    ) -> String {
        match t {
            Some(t) => self.on_media(sheet_id, media, t),
            None => self.time(sheet_id, None),
        }
    }

    fn marker_media(&self, id: MarkerId) -> Option<&Media> {
        self.project?
            .media
            .iter()
            .find(|m| m.markers.iter().any(|k| k.id == id))
    }

    fn split(
        &self,
        sheet_id: &SheetId,
        at: Option<&vidcut_commands::OneOrMany<TimeSpec>>,
        clips: &[ClipRef],
    ) -> String {
        let at_list = at.map(|x| x.to_vec()).unwrap_or_default();
        let at_str = match at_list.as_slice() {
            [] => self.time(sheet_id, None),
            list => list
                .iter()
                .map(|t| self.time_spec(sheet_id, t))
                .collect::<Vec<_>>()
                .join(", "),
        };
        let only = self.resolve_clips(sheet_id, clips);
        let frames: Option<Vec<i64>> = match at_list.as_slice() {
            [] => self.frame_time(sheet_id, None).map(|f| vec![f]),
            list => list
                .iter()
                .map(|t| self.frame_time(sheet_id, Some(t)))
                .collect(),
        };
        let (Some(p), Some(frames)) = (self.project, frames) else {
            return match only.as_slice() {
                [] => format!("Split at {at_str}"),
                ids => format!("Split {} at {at_str}", self.names_of(sheet_id, ids)),
            };
        };
        let mut groups = std::collections::HashSet::new();
        let cut: Vec<(HolderRef, String)> = p
            .tracks(sheet_id)
            .iter()
            .filter(|t| !only.is_empty() || !t.locked)
            .flat_map(|t| t.every_clip().map(move |c| (c, t)))
            .filter(|(c, t)| match only.is_empty() {
                true => t.clip(c.id).is_some(),
                false => only.iter().any(|r| clip_of(r) == Some(c.id)),
            })
            .filter(|(c, _)| frames.iter().any(|&f| c.start < f && f < c.end()))
            .filter(|(c, _)| c.link.is_none_or(|l| groups.insert(l)))
            .map(|(c, t)| (HolderRef::Clip(ClipRef::Id(c.id)), t.place()))
            .collect();
        match cut.as_slice() {
            [] => format!("Split at {at_str}"),
            [(id, track)] => {
                format!(
                    "Split {} at {at_str} on {track}",
                    self.clip_name(sheet_id, id)
                )
            }
            _ => {
                let ids: Vec<HolderRef> = cut.iter().map(|(id, _)| id.clone()).collect();
                format!("Split {} at {at_str}", self.names_of(sheet_id, &ids))
            }
        }
    }

    fn pooled_compound(&self, q: &TimelineRef) -> Option<&Compound> {
        let p = self.project?;
        let id = vidcut_edit::ops::compound::pooled_id(p, q).ok()?;
        p.pooled_compound(id)
    }

    fn source_compound(&self, q: &TimelineRef) -> String {
        self.pooled_compound(q)
            .map_or_else(|| q.to_string(), |k| k.name.clone())
    }

    fn source_timeline(&self, q: &TimelineRef) -> String {
        self.project
            .and_then(|p| {
                lookup::timelines::find(p, q)
                    .ok()
                    .and_then(|id| p.find_timeline(id))
                    .or_else(|| match q {
                        TimelineRef::Name(name) => p
                            .timelines
                            .iter()
                            .find(|t| t.name.eq_ignore_ascii_case(name)),
                        TimelineRef::Id(_) => None,
                    })
            })
            .map_or_else(|| q.to_string(), |t| t.name.clone())
    }

    fn source_parts(
        &self,
        media: Option<MediaId>,
        compound: Option<&TimelineRef>,
        timeline: Option<&TimelineRef>,
        generator: Option<GeneratorKind>,
        adjustment: bool,
    ) -> String {
        if adjustment {
            return vidcut_project::model::Clip::ADJUSTMENT_CLIP.to_string();
        }
        if let Some(q) = timeline {
            return self.source_timeline(q);
        }
        if let Some(q) = compound {
            return self.source_compound(q);
        }
        let made = generator
            .and_then(|kind| vidcut_edit::ops::generators::made(kind, &Default::default()).ok());
        match made {
            Some(g) => vidcut_project::generators::name(&g).to_string(),
            None => self.media(&media.into_iter().collect::<Vec<_>>()),
        }
    }

    fn source(&self, sheet_id: &SheetId, s: &vidcut_commands::SourceParams) -> String {
        let what = if s.tape {
            "the Source Tape span".to_string()
        } else {
            let name = self.source_parts(
                s.media,
                s.compound.as_ref(),
                s.timeline.as_ref(),
                s.generator,
                s.adjustment,
            );
            let range = match (
                self.source_range(s.media, s.range.as_ref()),
                s.range.as_ref(),
            ) {
                (Some(r), _) => format!(" {r}"),
                (None, Some(r)) => format!(" {r}"),
                (None, None) => String::new(),
            };
            format!("{name}{range}")
        };
        let only = if s.audio_only {
            " (audio only)"
        } else if s.video_only {
            " (video only)"
        } else {
            ""
        };
        let on = s
            .track
            .as_ref()
            .map(|t| format!(" on {}", self.track_name(sheet_id, t)))
            .unwrap_or_default();
        format!("{what}{only}{on}")
    }

    fn in_out(
        &self,
        sheet_id: &SheetId,
        mark_in: Option<&TimeSpec>,
        out: Option<&TimeSpec>,
        duration: Option<&DurationSpec>,
    ) -> String {
        let part = |t: Option<&TimeSpec>, label: &str| {
            t.map(|t| format!("{label} {}", self.time(sheet_id, Some(t))))
        };
        let duration =
            duration.map(|d| format!("Duration {}", self.marked_duration(sheet_id, None, d)));
        let parts: Vec<String> = [part(mark_in, "In"), part(out, "Out"), duration]
            .into_iter()
            .flatten()
            .collect();
        if parts.is_empty() {
            "unchanged".into()
        } else {
            parts.join(", ")
        }
    }

    fn marked_duration(
        &self,
        sheet_id: &SheetId,
        media: Option<&Media>,
        d: &DurationSpec,
    ) -> String {
        let Some(p) = self.project else {
            return d.to_string();
        };
        let context = match media {
            Some(m) => crate::editor::media_context(p, m, None),
            None => p.time_context(sheet_id, None),
        };
        match context.duration(&d.0) {
            Ok(n) if d.0.is_relative() && n > 0 => format!("+{}", frames(n)),
            Ok(n) if d.0.is_relative() => frames(n),
            Ok(n) => match media {
                Some(m) => p.clip_timecode(m, n),
                None => p.length_timecode(n),
            },
            Err(_) => d.to_string(),
        }
    }

    fn by_spec(&self, sheet_id: &SheetId, by: Option<&TimeSpec>, to: Option<&TimeSpec>) -> String {
        let n = match by {
            Some(TimeSpec::Frames(n)) => match self.project {
                Some(p) => p
                    .time_context(sheet_id, None)
                    .duration(&TimeSpec::Frames(*n))
                    .ok(),
                None => return format!("by {}f", n),
            },
            Some(t) => match self.project {
                Some(p) => p.time_context(sheet_id, None).duration(t).ok(),
                None => return format!("by {t}"),
            },
            None => None,
        };
        match n {
            Some(n) if n > 0 => format!("by +{}", frames(n)),
            Some(n) => format!("by {}", frames(n)),
            None => format!("to {}", self.time(sheet_id, to)),
        }
    }

    fn by_i64(&self, sheet_id: &SheetId, by: Option<i64>, to: Option<&TimeSpec>) -> String {
        match by {
            Some(n) if n > 0 => format!("by +{}", frames(n)),
            Some(n) => format!("by {}", frames(n)),
            None => format!("to {}", self.time(sheet_id, to)),
        }
    }

    fn keyframes(&self, sheet_id: &SheetId, pick: &vidcut_commands::KeyframesPick) -> String {
        let f_len = pick.frames.as_ref().map_or(0, |f| f.to_vec().len());
        let at_vec = pick.at.as_ref().map(|a| a.to_vec()).unwrap_or_default();
        let a_len = at_vec.len();
        let name = key_param(pick.param);
        match (f_len + a_len, a_len) {
            (0, _) => format!("the {name} keyframes"),
            (1, 1) => format!(
                "the {name} keyframe at {}",
                self.time(sheet_id, at_vec.first())
            ),
            (1, _) => format!("a {name} keyframe"),
            (n, _) => format!("{n} {name} keyframes"),
        }
    }

    fn cues(&self, sheet_id: &SheetId, cues: &[CueRef]) -> String {
        let names: Vec<String> = cues
            .iter()
            .map(|r| {
                let cue = self.project.and_then(|p| {
                    let id = crate::editor::resolve_cue(p, sheet_id, r, self.playhead).ok()?;
                    p.cue(sheet_id, id)
                });
                match cue {
                    Some(c) => quoted(&c.text),
                    None => self.cue_text(sheet_id, r),
                }
            })
            .collect();
        match names.as_slice() {
            [] => "?".into(),
            [one] => one.clone(),
            [first, rest @ ..] => format!("{first} and {} more", rest.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::describe_at;
    use serde_json::json;
    use vidcut_commands::Request;
    use vidcut_project::model::{Project, Settings};

    fn req(method: &str, params: serde_json::Value) -> Request {
        Request::from_parts(method, Some(params)).unwrap()
    }

    #[test]
    fn media_marks_describe_names_timeline_target() {
        let mut p = Project::new(Settings::default());
        let tl = p.new_timeline("Source Cut".into(), String::new());
        let id = tl.id;
        p.add_timeline(tl);

        assert_eq!(
            describe_at(
                &p.open_sheet(),
                &req(
                    "media.marks.set",
                    json!({ "timeline": id, "in": "10f", "out": "40f" })
                ),
                Some(&p),
                None
            ),
            "Source marks of Source Cut: In none → 01:00:00:10, Out none → 01:00:01:10"
        );
        assert_eq!(
            describe_at(
                &p.open_sheet(),
                &req("media.marks.clear", json!({ "timeline": id })),
                Some(&p),
                None
            ),
            "Clear the source marks of Source Cut"
        );
    }

    #[test]
    fn grade_effect_requests_and_effects_palette_clear_describe_cleanly() {
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.add", json!({ "clip": "c1", "kind": "glow" })),
                None,
                None
            ),
            "Add an effect to the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.set", json!({ "timeline": true })),
                None,
                None
            ),
            "Change an effect of the timeline grade"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.key", json!({ "clip": "c1", "at": "0f" })),
                None,
                None
            ),
            "Change an effect keyframe of the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.reset", json!({ "clip": "c1" })),
                None,
                None
            ),
            "Reset an effect of the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.remove", json!({ "clip": "c1" })),
                None,
                None
            ),
            "Remove an effect from the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req(
                    "grade.clear",
                    json!({ "clips": ["c1"], "palette": "effects" })
                ),
                None,
                None
            ),
            "Reset the effect of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req(
                    "grade.clear",
                    json!({ "timeline": true, "palette": "effects" })
                ),
                None,
                None
            ),
            "Reset the effect of the timeline grade"
        );
    }
}
