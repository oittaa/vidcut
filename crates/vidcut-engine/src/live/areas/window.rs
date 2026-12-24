use std::sync::Arc;
use std::time::SystemTime;
use vidcut_base::{Error, Result};
use vidcut_commands::{
    Answer, Envelope, GuiPanel, Request, Response, ScreenshotTarget, ViewerMode, WindowAnswer,
    WindowCommand,
};
use vidcut_edit::editor::{
    resolve_bus_or_track, resolve_track, resolve_track_or_vca, resolve_track_there,
};
use vidcut_project::Project;
use vidcut_project::model::{AngleChoice, AngleStep, ClipId, Marks, SheetId};

use crate::live::handle::Until;
use crate::live::helpers::{edit_only, no_project};
use crate::live::owners::jobs::{GuiReply, JobWork, LayoutOp};
use crate::live::owners::playback::player;
use crate::live::{
    DynamicTrim, GuiChange, Job, Live, LocalPieces, MAX_SPEED, Msg, Origin, PageTime, PlayerId,
    Screens, StackedTimelinesChange, Step, TIMELINE, TRACKER_SCALE_MOST, TrimEditor, WindowChange,
};
use vidcut_bridge::JobKind;

fn resolve_track_ref(
    p: Option<&Project>,
    sheet_id: &SheetId,
    track: &vidcut_commands::TrackOrBusRef,
) -> Result<vidcut_project::model::TrackId> {
    use vidcut_project::model::BusOrTrack;
    let p = p.ok_or_else(|| Error::invalid("Open a project first"))?;
    match track {
        vidcut_commands::TrackOrBusRef::Id(BusOrTrack::Track(id)) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| t.id)
            .ok_or_else(|| Error::not_found(format!("no track {id}"))),
        vidcut_commands::TrackOrBusRef::Slot(slot) => p
            .tracks(sheet_id)
            .by_slot(*slot)
            .map(|t| t.id)
            .ok_or_else(|| Error::not_found(format!("no track {slot}"))),
        vidcut_commands::TrackOrBusRef::Id(BusOrTrack::Bus(id)) => {
            Err(Error::not_found(format!("no track {id}")))
        }
        vidcut_commands::TrackOrBusRef::Name(name) => {
            Err(Error::not_found(format!("no track {name}")))
        }
    }
}

fn resolve_bus_or_track_ref(
    p: Option<&Project>,
    sheet_id: &SheetId,
    track: &vidcut_commands::TrackOrBusRef,
) -> Result<vidcut_project::model::BusOrTrack> {
    let p = p.ok_or_else(|| Error::invalid("Open a project first"))?;
    resolve_bus_or_track(p, sheet_id, track)
}

fn resolve_track_or_vca_ref(
    p: Option<&Project>,
    sheet_id: &SheetId,
    strip: &vidcut_commands::TrackOrVcaRef,
) -> Result<vidcut_project::model::TrackOrVca> {
    let p = p.ok_or_else(|| Error::invalid("Open a project first"))?;
    resolve_track_or_vca(p, sheet_id, strip)
}

pub(in crate::live) fn inspector_track_target(
    p: Option<&Project>,
    sheet_id: &SheetId,
    track: Option<vidcut_commands::TrackOrBusRef>,
) -> Result<Option<vidcut_project::model::TrackId>> {
    match track {
        None => Ok(None),
        Some(vidcut_commands::TrackOrBusRef::Name(s)) if s.is_empty() => Ok(None),
        Some(t) => resolve_track_ref(p, sheet_id, &t).map(Some),
    }
}

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    let sheet_id = &live.sheet();
    match envelope.request {
        Request::Window(WindowCommand::ViewerGuides(patch)) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            match job.pieces.record("settings", || {
                live.settings
                    .set_guides_cmd(&patch, envelope.dry_run, tx.as_ref())
            }) {
                Ok((a, reloaded)) => {
                    if let Some(reloaded) = reloaded
                        && !live.headless
                        && live.apply_preferences(reloaded)
                    {
                        live.dirty = true;
                    }
                    Step::Now(Ok(Response {
                        result: Answer::Window(WindowAnswer::ViewerGuides(a)),
                        ..Response::default()
                    }))
                }
                Err(e) => Step::Now(Err(e)),
            }
        }
        Request::Window(WindowCommand::ViewerScopes(patch)) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            match job.pieces.record("settings", || {
                live.settings
                    .set_scopes_cmd(&patch, envelope.dry_run, tx.as_ref())
            }) {
                Ok((a, reloaded)) => {
                    if let Some(reloaded) = reloaded
                        && !live.headless
                        && live.apply_preferences(reloaded)
                    {
                        live.dirty = true;
                    }
                    Step::Now(Ok(Response {
                        result: Answer::Window(WindowAnswer::ViewerScopes(a)),
                        ..Response::default()
                    }))
                }
                Err(e) => Step::Now(Err(e)),
            }
        }
        Request::Window(WindowCommand::ViewerSet(vidcut_commands::ViewerSet {
            mut mode,
            display,
            reset_timer1,
            paste,
            angle,
            alone,
            multicam,
            tracks,
            multicam_grid,
            multicam_page,
        })) => {
            live.follow_page();
            if let Some(t) = tracks {
                live.workspace.set_angle_tracks(t);
            }
            if let Some(on) = multicam {
                live.workspace.set_multicam(on);
                mode = mode.or(on.then_some(ViewerMode::Timeline));
            }
            if let Some(g) = multicam_grid {
                let angles = live.grid_angles();
                live.workspace.set_multicam_grid(g, angles, live.held_now());
            }
            if let Some(c) = multicam_page {
                let (shown, pages) = (live.shown_page(), live.grid_pages());
                live.workspace.set_multicam_page(match c {
                    AngleChoice::Number(n) => n.clamp(1, pages),
                    AngleChoice::Step(AngleStep::Next) => (shown + 1).min(pages),
                    AngleChoice::Step(AngleStep::Previous) => (shown - 1).max(1),
                });
            }
            let grid = multicam_grid.is_some() || multicam_page.is_some();
            let rest = mode.is_some()
                || display.is_some()
                || reset_timer1
                || paste.is_some()
                || angle.is_some()
                || alone.is_some();
            match rest || (multicam.is_none() && tracks.is_none() && !grid) {
                true => live.viewer_set(
                    mode,
                    display,
                    reset_timer1,
                    paste,
                    angle,
                    alone,
                    &job.pieces,
                ),
                false => {
                    live.dirty = true;
                    Step::Now(Ok(live.state_response_as(WindowAnswer::ViewerSet)))
                }
            }
        }
        Request::Window(WindowCommand::ViewerMarksSet(vidcut_commands::ViewerMarksSet {
            mark_in,
            out,
            duration,
            ripple,
            slip,
            alone,
        })) => {
            let marks = (mark_in.as_ref(), out.as_ref(), duration.as_ref());
            Step::Now(match live.open_timeline_clip().cloned() {
                Some(t) => live.trim_timeline_clip(&t, marks, (ripple, slip, alone), &job.pieces),
                None if ripple || slip || alone => Err(Error::usage(
                    "ripple, slip and alone go with a timeline clip in the viewer",
                )),
                None => live.viewer_marks_set(marks.0, marks.1, marks.2, &job.pieces),
            })
        }
        Request::Window(WindowCommand::ViewerMarksClear {})
            if live.open_timeline_clip().is_some() =>
        {
            Step::Now(Err(Error::invalid(
                "a timeline clip keeps its In and Out: set new ones to trim it",
            )))
        }
        Request::Window(WindowCommand::ViewerMarksClear {}) if live.open_compound().is_some() => {
            let compound = live.open_compound().map(vidcut_commands::TimelineRef::Id);
            let clear = super::media::marks_clear_request(None, compound, None);
            Step::Now(
                live.edit_recorded(Envelope::new(clear), Origin::Session, &job.pieces)
                    .map(|mut r| {
                        r.result = Answer::Window(WindowAnswer::ViewerMarksClear(None));
                        r
                    }),
            )
        }
        Request::Window(WindowCommand::ViewerMarksClear {})
            if live.open_source_timeline().is_some() =>
        {
            let timeline = live
                .open_source_timeline()
                .map(vidcut_commands::TimelineRef::Id);
            let clear = super::media::marks_clear_request(None, None, timeline);
            Step::Now(
                live.edit_recorded(Envelope::new(clear), Origin::Session, &job.pieces)
                    .map(|mut r| {
                        r.result = Answer::Window(WindowAnswer::ViewerMarksClear(None));
                        r
                    }),
            )
        }
        Request::Window(WindowCommand::ViewerMarksClear {}) => {
            live.workspace.set_viewer_marks(Marks::default());
            live.sync_loop();
            live.dirty = true;
            Step::Now(Ok(Response {
                result: Answer::Window(WindowAnswer::ViewerMarksClear(Some(
                    vidcut_commands::MediaMarksAnswer::from(&Marks::default()),
                ))),
                ..Response::default()
            }))
        }
        Request::Window(WindowCommand::ViewerLoad(vidcut_commands::ViewerLoad {
            media,
            clip,
            compound,
            timeline,
            generator,
            settings,
            at,
        })) => match live.viewer_load(
            media,
            clip.as_ref(),
            compound.as_ref(),
            timeline.as_ref(),
            (generator, &settings),
            at.as_ref(),
        ) {
            Ok(motion) => live
                .end_multicam()
                .shown_as(motion, WindowAnswer::ViewerLoad),
            Err(e) => Step::Now(Err(e)),
        },
        Request::Window(WindowCommand::ViewerMatchFrame {
            clip,
            viewer,
            inner,
        }) => {
            if let Err(e) = live.use_viewer(viewer) {
                return Step::Now(Err(e));
            }
            let opens = clip.is_some() || inner || live.workspace.viewer() == ViewerMode::Timeline;
            match live.match_frame(clip.as_ref(), inner, &job.pieces) {
                Ok(motion) if opens => live
                    .end_multicam()
                    .shown_as(motion, WindowAnswer::ViewerMatchFrame),
                Ok(motion) => live.shown_as(motion, WindowAnswer::ViewerMatchFrame),
                Err(e) => Step::Now(Err(e)),
            }
        }
        Request::Window(WindowCommand::ViewerSwap {}) => {
            match live.swap_timeline_source(&job.pieces) {
                Ok(motion) => live
                    .end_multicam()
                    .shown_as(motion, WindowAnswer::ViewerSwap),
                Err(e) => Step::Now(Err(e)),
            }
        }
        Request::Window(WindowCommand::ViewerFrame { mode }) => {
            live.workspace.set_viewer_frame(mode);
            Step::Now(Ok(live.state_response_as(WindowAnswer::ViewerFrame)))
        }
        Request::Window(WindowCommand::PlayerPlay {
            speed,
            viewer,
            smooth,
        }) => {
            if let Err(e) = live.use_viewer(viewer) {
                return Step::Now(Err(e));
            }
            let omitted = speed.is_none();
            let speed = speed.unwrap_or(1.0);
            if !speed.is_finite() || speed == 0.0 || speed.abs() > MAX_SPEED {
                return Step::Now(Err(Error::usage(format!(
                    "speed must be non-zero, within ±{MAX_SPEED}"
                ))));
            }
            if omitted && live.playback.fast_review() {
                live.play_reviewed();
            } else {
                live.playback.set_review_speed(None);
                live.play_with(speed, smooth);
            }
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerPlay)))
        }
        Request::Window(WindowCommand::PlayerPause { viewer }) => {
            if let Err(e) = live.use_viewer(viewer) {
                return Step::Now(Err(e));
            }
            live.playback.set_review_speed(None);
            live.playback.pause();
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerPause)))
        }
        Request::Window(WindowCommand::PlayerToggle { viewer }) => {
            if let Err(e) = live.use_viewer(viewer) {
                return Step::Now(Err(e));
            }
            if live.playback.playing() {
                live.playback.set_review_speed(None);
                live.playback.pause();
            } else if live.playback.fast_review() {
                live.play_reviewed();
            } else {
                live.playback.set_review_speed(None);
                live.play(1.0);
            }
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerToggle)))
        }
        Request::Window(WindowCommand::PlayerSeek { at, viewer, .. }) => {
            if let Err(e) = live.use_viewer(viewer) {
                return Step::Now(Err(e));
            }
            let id = PlayerId::of(live.workspace.viewer());
            let target = match live.viewer_context() {
                Ok(c) => c.resolve_from(&at, live.playback.position(id)),
                Err(e) => return Step::Now(Err(e)),
            };
            match target {
                Ok(frame) => {
                    let motion = live.seek(id, frame, true);
                    live.shown_as(motion, WindowAnswer::PlayerSeek)
                }
                Err(e) => Step::Now(Err(e.into())),
            }
        }
        Request::Window(WindowCommand::PlayerStep(vidcut_commands::PlayerStep {
            frames,
            viewer,
        })) => {
            if let Err(e) = live.use_viewer(viewer) {
                return Step::Now(Err(e));
            }
            let id = PlayerId::of(live.workspace.viewer());
            if id == PlayerId::Timeline && live.playback.timeline_due() {
                live.refresh_timeline(None);
            }
            let motion = live.playback.step(frames);
            live.shown_as(Some(motion), WindowAnswer::PlayerStep)
        }
        Request::Window(WindowCommand::PlayerState {}) => {
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerState)))
        }
        Request::Window(WindowCommand::PlayerAudioScrubbing { on }) => {
            live.playback.toggle_audio_scrubbing(on);
            Step::Now(Ok(
                live.state_response_as(WindowAnswer::PlayerAudioScrubbing)
            ))
        }
        Request::Window(WindowCommand::PlayerPostRoll { on }) => {
            if live.playback.set_playback_post_roll(on) {
                live.schedule_timeline();
            }
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerPostRoll)))
        }
        Request::Window(WindowCommand::PlayerLoop { on }) => {
            live.playback.toggle_looping(on);
            live.sync_loop();
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerLoop)))
        }
        Request::Window(WindowCommand::PlayerBounds {
            from,
            to,
            looping,
            ping_pong,
        }) => {
            let wrap = match (looping, ping_pong) {
                (false, _) => player::Wrap::Stop,
                (true, false) => player::Wrap::Loop,
                (true, true) => player::Wrap::PingPong,
            };
            let bounds = match (from, to) {
                (Some(a), Some(b)) if b > a => Some(((a, b), wrap)),
                (None, None) => None,
                _ => {
                    return Step::Now(Err(Error::usage(
                        "player.bounds needs both from and to, with to after from",
                    )));
                }
            };
            live.playback.set_bounds(bounds);
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerBounds)))
        }
        Request::Window(WindowCommand::PlayerFastReview { on }) => {
            live.playback.toggle_fast_review(on);
            let id = PlayerId::of(live.workspace.viewer());
            let snap = live.playback.snap(id);
            let playing = snap.playing && !live.playback.recording();
            if live.playback.fast_review() {
                if playing && (snap.speed - 1.0).abs() < 0.001 {
                    live.play_reviewed();
                }
            } else if live.playback.take_review_speed().is_some() && playing {
                live.play(1.0);
            }
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerFastReview)))
        }
        Request::Window(WindowCommand::PlayerStats { show }) => {
            live.settings.toggle_stats(show);
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerStats)))
        }
        Request::Window(WindowCommand::PlayerMute { mute }) => {
            let mute = mute.unwrap_or(!live.playback.muted());
            live.playback.set_muted(mute);
            Step::Now(Ok(live.state_response_as(WindowAnswer::PlayerMute)))
        }
        Request::Window(WindowCommand::GuiScreenshot { out, target }) => match target {
            ScreenshotTarget::Viewer => {
                if live.settled() {
                    let id = live.capture_viewer();
                    Step::Wait(Until::Capture {
                        id,
                        out,
                        player: Some(PlayerId::of(live.workspace.viewer())),
                    })
                } else {
                    Step::Wait(Until::Settled { out })
                }
            }
            ScreenshotTarget::Window => {
                let id = live.next_capture;
                live.next_capture += 1;
                let tx = live.tx.clone();
                live.renderer.capture_window(Box::new(move |result| {
                    let _ = tx.send(Msg::Captured { id, result });
                }));
                Step::Wait(Until::Capture {
                    id,
                    out,
                    player: None,
                })
            }
        },
        Request::Window(WindowCommand::GuiLog { since, limit }) => {
            let kept = vidcut_log::commands_after(since.unwrap_or(0));
            let limit = limit.unwrap_or(100).max(1);
            let skip = kept.len().saturating_sub(limit);
            let entries: Vec<vidcut_commands::GuiLogEntry> = kept[skip..]
                .iter()
                .map(|k| {
                    let c = &k.command;
                    let time = k.time.duration_since(SystemTime::UNIX_EPOCH);
                    vidcut_commands::GuiLogEntry {
                        seq: k.seq,
                        time: time.map_or(0.0, |d| d.as_secs_f64()),
                        origin: c.origin.to_string(),
                        method: c.name.to_string(),
                        summary: c.summary.clone(),
                        ok: c.error.is_none(),
                        rev: c.rev,
                        changed: c.changed,
                        nanos: u64::try_from(c.took.as_nanos()).unwrap_or(u64::MAX),
                        error: c.error.clone(),
                    }
                })
                .collect();
            Step::Now(Ok(Response {
                result: Answer::Window(WindowAnswer::GuiLog(entries)),
                ..Response::default()
            }))
        }
        Request::Window(WindowCommand::GuiWindow(vidcut_commands::GuiWindow {
            size,
            position,
            minimized,
            maximized,
            fullscreen,
        })) => {
            if let Some([w, h]) = size
                && !(w >= 320.0 && h >= 240.0 && w <= 16384.0 && h <= 16384.0)
            {
                return Step::Now(Err(Error::usage(
                    "size must be within 320x240..16384x16384",
                )));
            }
            if let Some([x, y]) = position
                && !(x.abs() <= 65536.0 && y.abs() <= 65536.0)
            {
                return Step::Now(Err(Error::usage("position must be within -65536..65536")));
            }
            live.renderer.window(WindowChange {
                size,
                position,
                minimized,
                maximized,
                fullscreen,
            });
            Step::Now(Ok(Response {
                result: Answer::Window(WindowAnswer::GuiWindow),
                ..Response::default()
            }))
        }
        Request::Window(WindowCommand::GuiQuit {}) => {
            live.renderer.quit();
            Step::Now(Ok(Response {
                result: Answer::Window(WindowAnswer::GuiQuit),
                ..Response::default()
            }))
        }
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::Inspector,
            track,
            ..
        })) => match inspector_track_target(live.project.project(), sheet_id, track) {
            Ok(target) => {
                live.gui_state_change(vec![GuiChange::InspectTrack(target)], WindowAnswer::GuiShow)
            }
            Err(e) => Step::Now(Err(e)),
        },
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::Equalizer,
            track,
            ..
        })) => match track {
            Some(t) => match resolve_track_ref(live.project.project(), sheet_id, &t) {
                Ok(id) => {
                    live.gui_state_change(vec![GuiChange::Equalizer(id)], WindowAnswer::GuiShow)
                }
                Err(e) => Step::Now(Err(e)),
            },
            None => Step::Now(Err(Error::usage("give the track of the equalizer"))),
        },
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::Dynamics,
            track,
            ..
        })) => match track {
            Some(t) => match resolve_bus_or_track_ref(live.project.project(), sheet_id, &t) {
                Ok(id) => {
                    live.gui_state_change(vec![GuiChange::Dynamics(id)], WindowAnswer::GuiShow)
                }
                Err(e) => Step::Now(Err(e)),
            },
            None => Step::Now(Err(Error::usage(
                "give the track or the bus of the dynamics",
            ))),
        },
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::PathSettings,
            track,
            ..
        })) => match track {
            Some(t) => match resolve_track_ref(live.project.project(), sheet_id, &t) {
                Ok(id) => {
                    live.gui_state_change(vec![GuiChange::PathSettings(id)], WindowAnswer::GuiShow)
                }
                Err(e) => Step::Now(Err(e)),
            },
            None => Step::Now(Err(Error::usage("give the track of Path Settings"))),
        },
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::BusSends,
            track,
            ..
        })) => match track {
            Some(t) => match live.project.project() {
                Some(p) if !p.compound_path.is_empty() => {
                    Step::Now(Err(Error::invalid("Close the compound clip first")))
                }
                p => match resolve_bus_or_track_ref(p, sheet_id, &t) {
                    Ok(id) => {
                        live.gui_state_change(vec![GuiChange::BusSends(id)], WindowAnswer::GuiShow)
                    }
                    Err(e) => Step::Now(Err(e)),
                },
            },
            None => Step::Now(Err(Error::usage("give the track or bus of Bus Sends"))),
        },
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::Pan,
            track,
            ..
        })) => match track {
            Some(t) => match resolve_bus_or_track_ref(live.project.project(), sheet_id, &t) {
                Ok(id) => live.gui_state_change(vec![GuiChange::Pan(id)], WindowAnswer::GuiShow),
                Err(e) => Step::Now(Err(e)),
            },
            None => Step::Now(Err(Error::usage("give the track or the bus of the pan"))),
        },
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::DialogueLeveler,
            track,
            ..
        })) => match track {
            Some(t) => match resolve_track_ref(live.project.project(), sheet_id, &t) {
                Ok(id) => {
                    live.gui_state_change(vec![GuiChange::Leveler(id)], WindowAnswer::GuiShow)
                }
                Err(e) => Step::Now(Err(e)),
            },
            None => Step::Now(Err(Error::usage("give the track of the Dialogue Leveler"))),
        },
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::Insert,
            track,
            insert,
            native,
            ..
        })) => match (track, insert) {
            (Some(t), Some(n)) => {
                match resolve_bus_or_track_ref(live.project.project(), sheet_id, &t) {
                    Ok(id) => live.gui_state_change(
                        vec![GuiChange::Insert(id, n, native)],
                        WindowAnswer::GuiShow,
                    ),
                    Err(e) => Step::Now(Err(e)),
                }
            }
            _ => Step::Now(Err(Error::usage(
                "give the track or bus and the number of the insert",
            ))),
        },
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
            panel: GuiPanel::Plugin,
            clip,
            plugin,
            native,
            ..
        })) => match (clip, plugin) {
            (Some(c), Some(n)) => match live.clip_of(&c) {
                Ok(id) => live.gui_state_change(
                    vec![GuiChange::Plugin(id, n, native)],
                    WindowAnswer::GuiShow,
                ),
                Err(e) => Step::Now(Err(e)),
            },
            _ => Step::Now(Err(Error::usage(
                "give the clip and the number of the audio plugin",
            ))),
        },
        Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow { panel, .. })) => {
            live.gui_state_change(vec![GuiChange::Show(panel)], WindowAnswer::GuiShow)
        }
        Request::Window(WindowCommand::GuiClose { panel }) => {
            live.gui_state_change(vec![GuiChange::Close(panel)], WindowAnswer::GuiClose)
        }
        Request::Window(WindowCommand::GuiViewerOverlay { on }) => live.gui_state_change(
            vec![GuiChange::ViewerOverlay(on)],
            WindowAnswer::GuiViewerOverlay,
        ),
        Request::Window(WindowCommand::GuiAutomation { tracks, pencil }) => {
            let resolved: Result<std::collections::BTreeMap<_, _>> = tracks
                .into_iter()
                .map(|(k, v)| {
                    Ok((
                        resolve_track_or_vca_ref(live.project.project(), sheet_id, &k)?,
                        v,
                    ))
                })
                .collect();
            match resolved {
                Ok(tracks) => live.gui_state_change(
                    vec![GuiChange::Automation(tracks, pencil)],
                    WindowAnswer::GuiAutomation,
                ),
                Err(e) => Step::Now(Err(e)),
            }
        }
        Request::Window(WindowCommand::GuiMixer { vca }) => {
            live.gui_state_change(vec![GuiChange::MixerVca(vca)], WindowAnswer::GuiMixer)
        }
        Request::Window(WindowCommand::GuiElasticView { clip }) => {
            let clip = match clip.map(|c| live.clip_of(&c)).transpose() {
                Ok(clip) => clip,
                Err(e) => return Step::Now(Err(e)),
            };
            live.gui_state_change(
                vec![GuiChange::ElasticView(clip)],
                WindowAnswer::GuiElasticView,
            )
        }
        Request::Window(WindowCommand::GuiPage(vidcut_commands::GuiPage {
            tracker_height,
            tracker_zoom,
            ..
        })) if [tracker_height, tracker_zoom]
            .into_iter()
            .flatten()
            .any(|v| !(1.0..=TRACKER_SCALE_MOST).contains(&v)) =>
        {
            Step::Now(Err(Error::usage(format!(
                "`tracker_height` and `tracker_zoom` are from 1 to {TRACKER_SCALE_MOST}"
            ))))
        }
        Request::Window(WindowCommand::GuiPage(vidcut_commands::GuiPage {
            page,
            grade,
            layer,
            palette,
            primaries,
            curve,
            curve_mode,
            curve_splines,
            curve_histogram,
            curve_expanded,
            soft_clip,
            window,
            tracker_finds,
            tracker_frame,
            tracker_height,
            tracker_zoom,
            mask_settings,
            mask_overlay,
            show_strokes,
            jobs,
            job_details,
            clips,
            clip_label,
            edit_job,
            show_all_projects,
            review_before_upload,
            approve_review,
            refresh_queue,
            reveal_job,
            group,
        })) => {
            let mut changes: Vec<GuiChange> = (grade.map(GuiChange::Grade).into_iter())
                .chain(layer.map(GuiChange::Layer))
                .chain(palette.map(GuiChange::Palette))
                .chain(primaries.map(GuiChange::Primaries))
                .chain(curve.map(GuiChange::Curve))
                .chain(curve_mode.map(GuiChange::CurveMode))
                .chain(curve_splines.map(GuiChange::CurveSplines))
                .chain(curve_histogram.map(GuiChange::CurveHistogram))
                .chain(curve_expanded.map(GuiChange::CurveExpanded))
                .chain(soft_clip.map(GuiChange::SoftClip))
                .chain(window.map(GuiChange::Window))
                .chain(tracker_finds.map(GuiChange::TrackerFinds))
                .chain(tracker_frame.map(GuiChange::TrackerFrame))
                .chain(tracker_height.map(GuiChange::TrackerHeight))
                .chain(tracker_zoom.map(GuiChange::TrackerZoom))
                .chain(mask_settings.map(GuiChange::MaskSettings))
                .chain(mask_overlay.map(GuiChange::MaskOverlay))
                .chain(show_strokes.map(GuiChange::ShowStrokes))
                .chain(jobs.map(GuiChange::QueueJobs))
                .chain(job_details.map(GuiChange::JobDetails))
                .chain(show_all_projects.map(GuiChange::ShowAllProjects))
                .chain(review_before_upload.map(GuiChange::ReviewBeforeUpload))
                .chain(
                    refresh_queue
                        .filter(|&on| on)
                        .map(|_| GuiChange::RefreshQueue),
                )
                .chain(clips.map(GuiChange::Clips))
                .chain(clip_label.map(GuiChange::ClipLabel))
                .chain(group.map(GuiChange::ColorGroup))
                .collect();
            changes.push(GuiChange::Page(page));
            if let Some(job) = edit_job {
                changes.push(GuiChange::EditJob(job));
            }
            if let Some(job) = approve_review {
                changes.push(GuiChange::ApproveReview(job));
            }
            if let Some(job) = reveal_job {
                changes.push(GuiChange::RevealJob(job));
            }
            live.gui_state_change(changes, WindowAnswer::GuiPage)
        }
        Request::Window(WindowCommand::GuiNodes(vidcut_commands::GuiNodes {
            nodes,
            active,
            element,
            path,
            path_tool,
        })) => {
            let elements = 1..=vidcut_project::model::ShadingElement::ELEMENTS;
            if element.is_some_and(|e| !elements.contains(&e)) {
                return Step::Now(Err(Error::usage(
                    "a text's shading elements are 1 to 8".to_string(),
                )));
            }
            let changes = std::iter::once(GuiChange::Nodes(nodes, active.unwrap_or(true)))
                .chain(element.map(GuiChange::Element))
                .chain(path.map(GuiChange::Path))
                .chain(path_tool.map(GuiChange::PathTool))
                .collect();
            live.gui_state_change(changes, WindowAnswer::GuiNodes)
        }
        Request::Window(WindowCommand::GuiGradeNodes { nodes, current }) => live.gui_state_change(
            vec![GuiChange::GradeNodes(nodes, current)],
            WindowAnswer::GuiGradeNodes,
        ),
        Request::Window(WindowCommand::GuiNodeView { zoom, list, wide }) => {
            let change = GuiChange::NodeView { zoom, list, wide };
            live.gui_state_change(vec![change], WindowAnswer::GuiNodeView)
        }
        Request::Window(WindowCommand::GuiViewers { left, right, shown }) => {
            let change = GuiChange::Viewers { left, right, shown };
            live.gui_state_change(vec![change], WindowAnswer::GuiViewers)
        }
        Request::Window(WindowCommand::GuiGallery(vidcut_commands::GuiGallery {
            album,
            albums,
            memories,
            album_sort,
            album_sort_order,
            preview_memory,
        })) => {
            if !live.headless {
                live.refresh_powergrades();
            }
            let change = GuiChange::Gallery {
                album,
                albums,
                memories,
                album_sort,
                album_sort_order,
                preview_memory,
            };
            live.gui_state_change(vec![change], WindowAnswer::GuiGallery)
        }
        Request::Window(WindowCommand::GuiWipe(vidcut_commands::GuiWipe {
            on,
            still,
            style,
            invert,
            position,
            angle,
            box_rect,
        })) => {
            if position.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v)) {
                return Step::Now(Err(Error::usage("position must be from 0 to 1")));
            }
            if angle.is_some_and(|v| !v.is_finite() || !(-180.0..=180.0).contains(&v)) {
                return Step::Now(Err(Error::usage("angle must be from -180 to 180")));
            }
            if box_rect.is_some_and(|r| !r.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)))
            {
                return Step::Now(Err(Error::usage("box_rect values must be from 0 to 1")));
            }
            let change = GuiChange::Wipe {
                on,
                still,
                style,
                invert,
                position,
                angle,
                box_rect,
            };
            live.gui_state_change(vec![change], WindowAnswer::GuiWipe)
        }
        Request::Window(WindowCommand::GuiSplitScreen { on, mode, outline }) => {
            let change = GuiChange::SplitScreen { on, mode, outline };
            live.gui_state_change(vec![change], WindowAnswer::GuiSplitScreen)
        }
        Request::Window(WindowCommand::GuiPageTime { at, fast, speed }) => {
            if speed.is_some_and(|s| !s.is_finite() || s.abs() > MAX_SPEED) {
                return Step::Now(Err(Error::usage(format!(
                    "speed must be within -{MAX_SPEED}..{MAX_SPEED}"
                ))));
            }
            let time = PageTime { at, fast, speed };
            live.gui_state_change(vec![GuiChange::PageTime(time)], WindowAnswer::GuiPageTime)
        }
        Request::Window(WindowCommand::GuiKeyframes(vidcut_commands::GuiKeyframes {
            tab_filter,
            tray_filter,
            params,
            ruler,
            legacy_speed_mode,
            reset,
        })) => {
            let change = GuiChange::Keyframes {
                tab_filter,
                tray_filter,
                params,
                ruler,
                legacy_speed_mode,
                reset,
            };
            live.gui_state_change(vec![change], WindowAnswer::GuiKeyframes)
        }
        Request::Window(WindowCommand::GuiState {}) => {
            live.gui_state_change(Vec::new(), WindowAnswer::GuiState)
        }
        Request::Window(WindowCommand::GuiOnly {
            video_only,
            audio_only,
        }) => match edit_only(
            live.workspace.video_only(),
            live.workspace.audio_only(),
            video_only,
            audio_only,
        ) {
            Ok((video, audio)) => {
                live.workspace.set_edit_only(video, audio);
                Step::Now(Ok(Response {
                    result: Answer::Window(WindowAnswer::GuiOnly(vidcut_commands::GuiOnlyAnswer {
                        video_only: video,
                        audio_only: audio,
                    })),
                    ..Response::default()
                }))
            }
            Err(message) => Step::Now(Err(Error::usage(message))),
        },
        Request::Window(WindowCommand::GuiSourceTracks { off, rows }) => {
            let mut next = live.workspace.source_controls().clone();
            if let Some(off) = off {
                next.off = off;
            }
            if let Some(rows) = rows {
                next.rows = rows;
            }
            match next.checked() {
                Ok(()) => {
                    live.workspace.set_source_controls(next.clone());
                    Step::Now(Ok(Response {
                        result: Answer::Window(WindowAnswer::GuiSourceTracks(next)),
                        ..Response::default()
                    }))
                }
                Err(message) => Step::Now(Err(Error::usage(message))),
            }
        }
        Request::Window(WindowCommand::GuiTarget { track }) => {
            let Some(id) = live
                .project
                .project()
                .and_then(|p| resolve_track_there(p, sheet_id, &track).ok())
            else {
                return Step::Now(Err(Error::not_found(format!("there is no {track}"))));
            };
            live.gui_state_change(vec![GuiChange::Target(id)], WindowAnswer::GuiTarget)
        }
        Request::Window(WindowCommand::GuiTimeline {
            options,
            track_heights,
        }) => {
            let heights: Result<std::collections::BTreeMap<_, _>> = track_heights
                .into_iter()
                .map(|(name, h)| {
                    let p = live
                        .project
                        .project()
                        .ok_or_else(|| Error::not_found(format!("no track {name}")))?;
                    Ok((resolve_track(p, sheet_id, &name)?, h))
                })
                .collect();
            match heights {
                Ok(heights) => live.gui_state_change(
                    vec![GuiChange::Timeline(options, heights)],
                    WindowAnswer::GuiTimeline,
                ),
                Err(e) => Step::Now(Err(e)),
            }
        }
        Request::Window(WindowCommand::GuiStackedTimelines(
            vidcut_commands::GuiStackedTimelines {
                action,
                pane,
                tab,
                timeline,
                to_pane,
                to_tab,
                source,
            },
        )) => live.gui_state_change(
            vec![GuiChange::StackedTimelines(StackedTimelinesChange {
                action,
                pane,
                tab,
                timeline,
                to_pane,
                to_tab,
                source,
            })],
            WindowAnswer::GuiStackedTimelines,
        ),
        Request::Window(WindowCommand::GuiAudioZoom { seconds }) => live.gui_state_change(
            vec![GuiChange::AudioZoom(seconds)],
            WindowAnswer::GuiAudioZoom,
        ),
        Request::Window(WindowCommand::GuiOfflineRef {
            compare,
            position,
            invert,
        }) => {
            if position.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v)) {
                return Step::Now(Err(Error::usage("position must be from 0 to 1")));
            }
            let change = GuiChange::OfflineRef {
                compare,
                position,
                invert,
            };
            live.gui_state_change(vec![change], WindowAnswer::GuiOfflineRef)
        }
        Request::Window(WindowCommand::GuiWorkspace {
            dual_screen,
            full_screen_timeline,
            primary_display,
        }) => {
            let screens = Screens {
                dual: dual_screen,
                timeline: full_screen_timeline,
                display: primary_display,
            };
            live.gui_state_change(
                vec![GuiChange::Workspace(screens)],
                WindowAnswer::GuiWorkspace,
            )
        }
        Request::Window(WindowCommand::GuiLayoutLock { locked }) => {
            let (cur_locked, cur_active, cur_modified) = match live.renderer.gui_state() {
                Some(s) => (s.layout_locked, s.active_layout, s.layout_modified),
                None => (
                    live.settings.layout_locked(),
                    live.settings.active_layout().to_owned(),
                    false,
                ),
            };
            if envelope.dry_run {
                let next = locked.unwrap_or(!cur_locked);
                return Step::Now(Ok(Response {
                    result: Answer::Window(WindowAnswer::GuiLayoutLock(
                        vidcut_commands::GuiLayoutLockAnswer {
                            locked: next,
                            active: cur_active,
                            modified: cur_modified,
                        },
                    )),
                    dry_run: true,
                    ..Response::default()
                }));
            }
            Step::Job(
                JobKind::Layout,
                Box::new(JobWork::Layout {
                    renderer: Arc::clone(&live.renderer),
                    op: LayoutOp::Lock { locked },
                }),
            )
        }
        Request::Window(WindowCommand::GuiLayoutList {}) => {
            let layouts = job
                .pieces
                .record("settings", vidcut_storage::settings::layouts::list);
            let (locked, active, modified) = match live.renderer.gui_state() {
                Some(s) => (s.layout_locked, s.active_layout, s.layout_modified),
                None => (
                    live.settings.layout_locked(),
                    live.settings.active_layout().to_owned(),
                    false,
                ),
            };
            Step::Now(Ok(Response {
                result: Answer::Window(WindowAnswer::GuiLayoutList(
                    vidcut_commands::GuiLayoutListAnswer {
                        locked,
                        active,
                        modified,
                        layouts,
                    },
                )),
                ..Response::default()
            }))
        }
        Request::Window(WindowCommand::GuiLayoutSave { name, overwrite }) => {
            let name = match vidcut_settings::looks::checked_name("layout", &name) {
                Ok(n) => n,
                Err(e) => return Step::Now(Err(e)),
            };
            if envelope.dry_run {
                if !overwrite
                    && job
                        .pieces
                        .record("settings", || {
                            vidcut_storage::settings::layouts::find_existing(&name)
                        })
                        .is_some()
                {
                    return Step::Now(Err(Error::conflict(format!(
                        "layout {name:?} already exists"
                    ))));
                }
                let layouts = job
                    .pieces
                    .record("settings", vidcut_storage::settings::layouts::list);
                return Step::Now(Ok(Response {
                    result: Answer::Window(WindowAnswer::GuiLayoutSave(
                        vidcut_commands::GuiLayoutSaveAnswer {
                            active: name.clone(),
                            name,
                            layouts,
                        },
                    )),
                    dry_run: true,
                    ..Response::default()
                }));
            }
            Step::Job(
                JobKind::Layout,
                Box::new(JobWork::Layout {
                    renderer: Arc::clone(&live.renderer),
                    op: LayoutOp::Save { name, overwrite },
                }),
            )
        }
        Request::Window(WindowCommand::GuiLayoutLoad { name }) => {
            let name = match vidcut_settings::looks::checked_name("layout", &name) {
                Ok(n) => n,
                Err(e) => return Step::Now(Err(e)),
            };
            let cur_locked = live
                .renderer
                .gui_state()
                .map_or(live.settings.layout_locked(), |s| s.layout_locked);
            if envelope.dry_run {
                let preset = match job.pieces.record("settings", || {
                    vidcut_storage::settings::layouts::load(&name)
                }) {
                    Ok(p) => p,
                    Err(e) => return Step::Now(Err(e)),
                };
                return Step::Now(Ok(Response {
                    result: Answer::Window(WindowAnswer::GuiLayoutLoad(
                        vidcut_commands::GuiLayoutLoadAnswer {
                            active: name.clone(),
                            name,
                            locked: cur_locked,
                            page: preset.page,
                        },
                    )),
                    dry_run: true,
                    ..Response::default()
                }));
            }
            Step::Job(
                JobKind::Layout,
                Box::new(JobWork::Layout {
                    renderer: Arc::clone(&live.renderer),
                    op: LayoutOp::Load { name },
                }),
            )
        }
        Request::Window(WindowCommand::GuiLayoutDelete { name }) => {
            let name = match vidcut_settings::looks::checked_name("layout", &name) {
                Ok(n) => n,
                Err(e) => return Step::Now(Err(e)),
            };
            if envelope.dry_run {
                if job
                    .pieces
                    .record("settings", || {
                        vidcut_storage::settings::layouts::find_existing(&name)
                    })
                    .is_none()
                {
                    return Step::Now(Err(Error::not_found(format!("no saved layout {name:?}"))));
                }
                let cur_active = live.renderer.gui_state().map_or_else(
                    || live.settings.active_layout().to_owned(),
                    |s| s.active_layout,
                );
                let was_active = cur_active.to_lowercase() == name.to_lowercase();
                let layouts = job
                    .pieces
                    .record("settings", vidcut_storage::settings::layouts::list);
                return Step::Now(Ok(Response {
                    result: Answer::Window(WindowAnswer::GuiLayoutDelete(
                        vidcut_commands::GuiLayoutDeleteAnswer {
                            deleted: name,
                            active: if was_active {
                                String::new()
                            } else {
                                cur_active
                            },
                            layouts,
                        },
                    )),
                    dry_run: true,
                    ..Response::default()
                }));
            }
            Step::Job(
                JobKind::Layout,
                Box::new(JobWork::Layout {
                    renderer: Arc::clone(&live.renderer),
                    op: LayoutOp::Delete { name },
                }),
            )
        }
        Request::Window(WindowCommand::GuiLayoutReset {}) => {
            let cur_locked = live
                .renderer
                .gui_state()
                .map_or(live.settings.layout_locked(), |s| s.layout_locked);
            if envelope.dry_run {
                return Step::Now(Ok(Response {
                    result: Answer::Window(WindowAnswer::GuiLayoutReset(
                        vidcut_commands::GuiLayoutResetAnswer {
                            reset: true,
                            locked: cur_locked,
                            active: String::new(),
                        },
                    )),
                    dry_run: true,
                    ..Response::default()
                }));
            }
            Step::Job(
                JobKind::Layout,
                Box::new(JobWork::Layout {
                    renderer: Arc::clone(&live.renderer),
                    op: LayoutOp::Reset,
                }),
            )
        }
        Request::Window(WindowCommand::GuiInspectorPin { clip, pinned }) => {
            let p = live.project.project();
            let cur = live
                .renderer
                .gui_state()
                .and_then(|s| s.pinned_clip)
                .filter(|&id| p.is_some_and(|p| p.clip(sheet_id, id).is_some()));
            let playhead = Some(live.playback.position(TIMELINE));
            let target: Option<ClipId> = match pinned {
                Some(false) => None,
                Some(true) => {
                    let Some(p) = p else {
                        return Step::Now(Err(no_project()));
                    };
                    match clip {
                        Some(cref) => {
                            let id = match vidcut_edit::editor::resolve_clip(
                                p, sheet_id, &cref, playhead,
                            ) {
                                Ok(id) => id,
                                Err(e) => return Step::Now(Err(e)),
                            };
                            Some(id)
                        }
                        None => match live
                            .workspace
                            .selection()
                            .clips()
                            .iter()
                            .find(|&id| p.clip(sheet_id, id).is_some_and(|c| c.video))
                            .or(live.workspace.selection().clips().first())
                        {
                            Some(id) => Some(id),
                            None => {
                                return Step::Now(Err(Error::usage("no clip selected to pin")));
                            }
                        },
                    }
                }
                None => match clip {
                    Some(cref) => {
                        let Some(p) = p else {
                            return Step::Now(Err(no_project()));
                        };
                        let id =
                            match vidcut_edit::editor::resolve_clip(p, sheet_id, &cref, playhead) {
                                Ok(id) => id,
                                Err(e) => return Step::Now(Err(e)),
                            };
                        if cur == Some(id) { None } else { Some(id) }
                    }
                    None => {
                        if cur.is_some() {
                            None
                        } else {
                            let Some(p) = p else {
                                return Step::Now(Err(no_project()));
                            };
                            let Some(id) = live
                                .workspace
                                .selection()
                                .clips()
                                .iter()
                                .find(|&id| p.clip(sheet_id, id).is_some_and(|c| c.video))
                                .or(live.workspace.selection().clips().first())
                            else {
                                return Step::Now(Err(Error::usage("no clip selected to pin")));
                            };
                            Some(id)
                        }
                    }
                },
            };
            if envelope.dry_run {
                return Step::Now(Ok(Response {
                    result: Answer::Window(WindowAnswer::GuiInspectorPin(
                        vidcut_commands::GuiInspectorPinAnswer {
                            pinned: target.is_some(),
                            clip: target,
                        },
                    )),
                    dry_run: true,
                    ..Response::default()
                }));
            }
            live.gui_change(
                vec![GuiChange::InspectorPin(target)],
                GuiReply::InspectorPin,
            )
        }
        Request::Window(WindowCommand::GuiTrimEditor(vidcut_commands::GuiTrimEditor {
            at,
            track,
            by,
            side,
            transition,
            close,
        })) => {
            if close {
                live.renderer.trim_editor(TrimEditor::Close);
                return Step::Now(Ok(Response {
                    result: Answer::Window(WindowAnswer::GuiTrimEditor),
                    ..Response::default()
                }));
            }
            let p = match live.project.project() {
                Some(p) => p,
                None => return Step::Now(Err(no_project())),
            };
            let (track_id, track_name) = match track {
                Some(r) => match resolve_track_there(p, sheet_id, &r) {
                    Ok(id) => (
                        id,
                        p.tracks(sheet_id)
                            .place_of(id)
                            .unwrap_or_else(|| r.to_string()),
                    ),
                    Err(_) => {
                        return Step::Now(Err(Error::usage(format!("there is no {r}"))));
                    }
                },
                None => match p
                    .tracks(sheet_id)
                    .id_of_slot(vidcut_project::model::TrackSlot::MAIN)
                {
                    Some(id) => (id, vidcut_project::model::MAIN.to_string()),
                    None => return Step::Now(Err(Error::usage("there is no V1"))),
                },
            };
            if p.tracks(sheet_id)
                .by_id(track_id)
                .is_none_or(|t| t.clips.is_empty())
            {
                return Step::Now(Err(Error::usage(format!("{track_name} has no clips"))));
            }
            let at = match at {
                Some(t) => match p
                    .time_context(sheet_id, Some(live.playback.position(TIMELINE)))
                    .resolve(&t)
                {
                    Ok(f) => Some(f),
                    Err(e) => return Step::Now(Err(e.into())),
                },
                None => None,
            };
            live.renderer.trim_editor(TrimEditor::Open {
                at,
                track: track_id,
                by,
                side,
                transition,
            });
            Step::Now(Ok(Response {
                result: Answer::Window(WindowAnswer::GuiTrimEditor),
                ..Response::default()
            }))
        }
        Request::Window(WindowCommand::GuiDynamicTrim(vidcut_commands::GuiDynamicTrim {
            on,
            side,
            mode,
            run,
            step,
        })) => {
            if let Some(r) = run
                && !(-MAX_SPEED..=MAX_SPEED).contains(&r)
            {
                return Step::Now(Err(Error::usage(format!(
                    "Dynamic Trim runs at up to {MAX_SPEED} times normal speed, either way"
                ))));
            }
            live.renderer.dynamic_trim(DynamicTrim {
                on,
                side,
                mode,
                run,
                step,
            });
            Step::Now(Ok(Response {
                result: Answer::Window(WindowAnswer::GuiDynamicTrim),
                ..Response::default()
            }))
        }
        Request::Window(WindowCommand::GuiEditTool { tool }) => {
            live.gui_state_change(vec![GuiChange::EditTool(tool)], WindowAnswer::GuiEditTool)
        }
        request @ Request::Window(
            WindowCommand::FrameRender { .. } | WindowCommand::FrameScope { .. },
        ) => live.project_task(
            Envelope {
                request,
                ..envelope
            },
            job,
        ),
        request => live.default_step(
            Envelope {
                request,
                ..envelope
            },
            job,
        ),
    }
}

type LayoutChange = Option<(Option<bool>, Option<String>)>;

pub(in crate::live) fn run_layout(
    renderer: &dyn crate::live::Renderer,
    op: LayoutOp,
    _pieces: &mut LocalPieces,
) -> (Result<Response>, LayoutChange, LayoutChange) {
    let mut persist = None;
    let mut update = None;
    let res = match op {
        LayoutOp::Lock { locked } => (|| {
            let s =
                crate::live::viewer::gui_roundtrip(renderer, vec![GuiChange::LayoutLock(locked)])?;
            persist = Some((Some(s.layout_locked), None));
            update = Some((Some(s.layout_locked), None));
            Ok(Response {
                result: Answer::Window(WindowAnswer::GuiLayoutLock(
                    vidcut_commands::GuiLayoutLockAnswer {
                        locked: s.layout_locked,
                        active: s.active_layout,
                        modified: s.layout_modified,
                    },
                )),
                ..Response::default()
            })
        })(),
        LayoutOp::Save { name, overwrite } => (|| {
            if !overwrite
                && _pieces
                    .record("settings", || {
                        vidcut_storage::settings::layouts::find_existing(&name)
                    })
                    .is_some()
            {
                return Err(Error::conflict(format!("layout {name:?} already exists")));
            }
            let snap = crate::live::viewer::gui_roundtrip(renderer, Vec::new())?;
            _pieces.record("settings", || {
                vidcut_storage::settings::layouts::save(&name, &snap.layout_snapshot, overwrite)
            })?;
            let s = crate::live::viewer::gui_roundtrip(
                renderer,
                vec![GuiChange::LayoutSaved {
                    name: name.clone(),
                    preset: Box::new(snap.layout_snapshot),
                }],
            )?;
            persist = Some((None, Some(name.clone())));
            update = Some((None, Some(s.active_layout.clone())));
            let layouts = _pieces.record("settings", vidcut_storage::settings::layouts::list);
            Ok(Response {
                result: Answer::Window(WindowAnswer::GuiLayoutSave(
                    vidcut_commands::GuiLayoutSaveAnswer {
                        name,
                        active: s.active_layout,
                        layouts,
                    },
                )),
                ..Response::default()
            })
        })(),
        LayoutOp::Load { name } => (|| {
            let preset = _pieces.record("settings", || {
                vidcut_storage::settings::layouts::load(&name)
            })?;
            let s = crate::live::viewer::gui_roundtrip(
                renderer,
                vec![GuiChange::LayoutLoad {
                    name: name.clone(),
                    preset: Box::new(preset),
                }],
            )?;
            persist = Some((None, Some(name.clone())));
            update = Some((None, Some(s.active_layout.clone())));
            Ok(Response {
                result: Answer::Window(WindowAnswer::GuiLayoutLoad(
                    vidcut_commands::GuiLayoutLoadAnswer {
                        name,
                        locked: s.layout_locked,
                        active: s.active_layout,
                        page: s.page,
                    },
                )),
                ..Response::default()
            })
        })(),
        LayoutOp::Delete { name } => (|| {
            if _pieces
                .record("settings", || {
                    vidcut_storage::settings::layouts::find_existing(&name)
                })
                .is_none()
            {
                return Err(Error::not_found(format!("no saved layout {name:?}")));
            }
            let snap = crate::live::viewer::gui_roundtrip(renderer, Vec::new())?;
            let was_active = snap.active_layout.to_lowercase() == name.to_lowercase();
            _pieces.record("settings", || {
                vidcut_storage::settings::layouts::delete(&name)
            })?;
            let s = crate::live::viewer::gui_roundtrip(
                renderer,
                vec![GuiChange::LayoutDeleted(name.clone())],
            )?;
            if was_active {
                persist = Some((None, Some(String::new())));
            }
            update = Some((None, Some(s.active_layout.clone())));
            let layouts = _pieces.record("settings", vidcut_storage::settings::layouts::list);
            Ok(Response {
                result: Answer::Window(WindowAnswer::GuiLayoutDelete(
                    vidcut_commands::GuiLayoutDeleteAnswer {
                        deleted: name,
                        active: s.active_layout,
                        layouts,
                    },
                )),
                ..Response::default()
            })
        })(),
        LayoutOp::Reset => (|| {
            let s = crate::live::viewer::gui_roundtrip(renderer, vec![GuiChange::LayoutReset])?;
            persist = Some((None, Some(String::new())));
            update = Some((None, Some(s.active_layout.clone())));
            Ok(Response {
                result: Answer::Window(WindowAnswer::GuiLayoutReset(
                    vidcut_commands::GuiLayoutResetAnswer {
                        reset: true,
                        locked: s.layout_locked,
                        active: s.active_layout,
                    },
                )),
                ..Response::default()
            })
        })(),
    };
    (res, persist, update)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_project_task(
    project: &Project,
    path: &std::path::Path,
    envelope: &Envelope,
    sheet_id: &SheetId,
    prefs: &std::sync::Arc<vidcut_settings::preferences::Preferences>,
    caches: &crate::caches::EngineCaches,
    load_error: Option<&Error>,
    pieces: &mut LocalPieces,
) -> Result<Response> {
    let decoding = crate::system::GpuDecoding::of(&prefs.gpu);
    match &envelope.request {
        Request::Window(WindowCommand::FrameRender(vidcut_commands::FrameRender {
            at,
            out,
            media,
            generator,
            settings,
            width,
            viewer: true,
        })) => {
            if media.is_some() {
                return Err(Error::invalid(
                    "the viewer draws the timeline: leave out media",
                ));
            }
            if vidcut_edit::ops::generators::source_of(*generator, settings)?.is_some() {
                return Err(Error::invalid(
                    "the viewer draws the timeline: leave out generator",
                ));
            }
            let a = pieces.record("renderer", || -> Result<_> {
                crate::session::masks_made(project, sheet_id, path, prefs)?;
                crate::live::draw::render(
                    project,
                    sheet_id,
                    at,
                    out,
                    *width,
                    None,
                    (decoding.on, prefs.viewer.upscale),
                    &caches.render,
                )
            })?;
            Ok(Response {
                result: Answer::Window(WindowAnswer::FrameRender(Box::new(a))),
                ..Response::default()
            })
        }
        Request::Window(WindowCommand::FrameRender(vidcut_commands::FrameRender {
            at,
            out,
            media,
            generator,
            settings,
            width,
            viewer: false,
        })) => {
            let generator = vidcut_edit::ops::generators::source_of(*generator, settings)?;
            let a = pieces.record("export", || -> Result<_> {
                crate::session::masks_made(project, sheet_id, path, prefs)?;
                crate::export::frame(
                    project,
                    sheet_id,
                    at,
                    out,
                    *media,
                    generator.as_ref(),
                    *width,
                    None,
                    &decoding,
                    &caches.render,
                )
            })?;
            Ok(Response {
                result: Answer::Window(WindowAnswer::FrameRender(Box::new(a))),
                ..Response::default()
            })
        }
        Request::Window(WindowCommand::FrameScope(vidcut_commands::FrameScope {
            at,
            out,
            scope,
            width,
            height,
        })) => {
            let a = pieces.record("renderer", || -> Result<_> {
                crate::session::masks_made(project, sheet_id, path, prefs)?;
                if let Some(e) = load_error {
                    return Err(e.clone());
                }
                crate::live::draw::scope(
                    project,
                    sheet_id,
                    at,
                    out,
                    *scope,
                    (*width, *height),
                    (decoding.on, prefs.viewer.upscale, prefs.viewer.scopes),
                    &caches.render,
                )
            })?;
            Ok(Response {
                result: Answer::Window(WindowAnswer::FrameScope(Box::new(a))),
                ..Response::default()
            })
        }
        _ => unreachable!("checked by dispatch"),
    }
}
