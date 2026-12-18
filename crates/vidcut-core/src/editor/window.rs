use serde_json::Value;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{Request, TimelineRef, TrackOrVcaRef, TrackRef, WindowCommand};
use vidcut_project::model::{MediaId, SheetId, TrackOrVca};

use crate::describe::{Words, compact_request, fallback, frames, serde_str};

pub(super) fn try_edit(request: &Request) -> Option<Result<Value>> {
    let Request::Window(_) = request else {
        return None;
    };
    Some(Err(Error::internal(format!(
        "{} is not a mutation",
        request.method()
    ))))
}

pub(super) fn try_query(request: &Request) -> Option<Result<Value>> {
    let Request::Window(cmd) = request else {
        return None;
    };
    Some(match cmd {
        WindowCommand::FrameRender(_)
        | WindowCommand::FrameScope(_)
        | WindowCommand::ViewerGuides(_)
        | WindowCommand::ViewerScopes(_) => Err(Error::internal(format!(
            "{} is answered by the session, not the editor",
            request.method()
        ))),
        _ => Err(Error::no_instance(format!(
            "{} controls a running vidcut GUI; open the project with `vidcut -p FILE` \
             (the CLI forwards to it automatically)",
            request.method()
        ))),
    })
}

pub(crate) fn describe(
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
