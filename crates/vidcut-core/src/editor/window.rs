use vidcut_base::error::{Error, Result};
use vidcut_commands::{GuiPanel, Page, Request, TrackNames, WindowAnswer, WindowCommand};
use vidcut_project::model::{MediaId, SheetId};
use vidcut_project::scopes::Scope;

use crate::describe::{Words, frames};

pub(super) fn try_edit(request: &Request) -> Option<Result<(WindowAnswer, TrackNames)>> {
    let Request::Window(_) = request else {
        return None;
    };
    Some(Err(Error::internal(format!(
        "{} is not a mutation",
        request.method()
    ))))
}

pub(super) fn try_query(request: &Request) -> Option<Result<(WindowAnswer, TrackNames)>> {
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

pub(crate) fn describe(d: &Words<'_>, sheet_id: &SheetId, cmd: &WindowCommand) -> String {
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
            scope_name(*scope),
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
            None => "Viewer guides".into(),
        },
        WindowCommand::ViewerScopes(_) => "Viewer scopes".into(),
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
        WindowCommand::ViewerFrame { mode } => {
            format!("Viewer frame: {}", viewer_frame_name(*mode))
        }
        WindowCommand::PlayerPlay { .. } => "Play".into(),
        WindowCommand::PlayerPause { .. } => "Pause".into(),
        WindowCommand::PlayerToggle { .. } => "Play or pause".into(),
        WindowCommand::PlayerSeek { at, .. } => format!("Go to {}", d.time(sheet_id, Some(at))),
        WindowCommand::PlayerStep(vidcut_commands::PlayerStep { frames: n, .. }) => {
            format!("Step {}", frames(*n))
        }
        WindowCommand::PlayerState {} => "Player state".into(),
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
        WindowCommand::PlayerBounds {
            from: Some(from),
            to: Some(to),
            looping,
            ping_pong,
        } => {
            let mut parts = vec![format!("from={from}"), format!("to={to}")];
            if *looping {
                parts.push("loop".into());
            }
            if *ping_pong {
                parts.push("ping_pong".into());
            }
            format!("Play bounds: {}", parts.join(" "))
        }
        WindowCommand::PlayerBounds { .. } => "Play bounds".into(),
        WindowCommand::PlayerFastReview { on } => match on {
            Some(true) => "Fast review on".into(),
            Some(false) => "Fast review off".into(),
            None => "Fast review on or off".into(),
        },
        WindowCommand::GuiShow(vidcut_commands::GuiShow { panel, .. }) => {
            format!("Show {}", panel_name(*panel))
        }
        WindowCommand::GuiClose { panel } => format!("Close {}", panel_name(*panel)),
        WindowCommand::GuiViewerOverlay { on } => match on {
            Some(true) => "Viewer overlay on".into(),
            Some(false) => "Viewer overlay off".into(),
            None => "Viewer overlay on or off".into(),
        },
        WindowCommand::GuiPage(vidcut_commands::GuiPage { page, .. }) => {
            format!("Show the {} page", page_name(*page))
        }
        WindowCommand::GuiNodes(vidcut_commands::GuiNodes { nodes, .. }) => {
            match nodes.as_slice() {
                [] => "Select no nodes".into(),
                n => format!("Select nodes {}", n.join(", ")),
            }
        }
        WindowCommand::GuiNodeView { .. } => "Node view".into(),
        WindowCommand::GuiGallery(_) => "Gallery".into(),
        WindowCommand::GuiWipe(_) => "Gallery wipe".into(),
        WindowCommand::GuiSplitScreen { .. } => "Split screen".into(),
        WindowCommand::GuiViewers { left, right, shown } => {
            let mut parts = Vec::new();
            if let Some(l) = left {
                parts.push(format!("left={l}"));
            }
            if let Some(r) = right {
                parts.push(format!("right={r}"));
            }
            if let Some(s) = shown {
                parts.push(format!("shown={}", viewers_name(*s)));
            }
            if parts.is_empty() {
                "Viewers".into()
            } else {
                format!("Viewers: {}", parts.join(" "))
            }
        }
        WindowCommand::GuiGradeNodes { nodes, .. } => match nodes.as_slice() {
            [] => "Select no grade nodes".into(),
            list => format!(
                "Select grade nodes {}",
                list.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        WindowCommand::GuiPageTime { at, fast, speed } => {
            let mut parts = Vec::new();
            if let Some(at) = at {
                parts.push(format!("at={at}"));
            }
            if *fast {
                parts.push("fast".into());
            }
            if let Some(speed) = speed {
                parts.push(format!("speed={speed}"));
            }
            if parts.is_empty() {
                "Effects page playhead".into()
            } else {
                format!("Effects page playhead: {}", parts.join(" "))
            }
        }
        WindowCommand::GuiKeyframes(_) => "Keyframes view".into(),
        WindowCommand::GuiState {} => "GUI state".into(),
        WindowCommand::GuiOnly {
            video_only,
            audio_only,
        } => match (video_only, audio_only) {
            (Some(true), _) => "Video only on".into(),
            (Some(false), _) => "Video only off".into(),
            (_, Some(true)) => "Audio only on".into(),
            (_, Some(false)) => "Audio only off".into(),
            _ => "Source edit filter".into(),
        },
        WindowCommand::GuiSourceTracks { .. } => "Source tracks".into(),
        WindowCommand::GuiAutomation { tracks, pencil } => {
            let mut parts: Vec<String> = tracks
                .0
                .iter()
                .map(|(k, _)| d.track_or_vca_name(sheet_id, k))
                .collect();
            if let Some(on) = pencil {
                parts.push(if *on { "pencil on" } else { "pencil off" }.into());
            }
            if parts.is_empty() {
                "Automation view".into()
            } else {
                format!("Automation view: {}", parts.join(", "))
            }
        }
        WindowCommand::GuiMixer { vca } => match vca {
            Some(true) => "Show VCA row".into(),
            Some(false) => "Hide VCA row".into(),
            None => "Mixer view".into(),
        },
        WindowCommand::GuiElasticView { clip } => match clip {
            Some(_) => "Show Elastic View".into(),
            None => "Close Elastic View".into(),
        },
        WindowCommand::GuiTarget { track } => {
            format!("Target track {}", d.track_name(sheet_id, track))
        }
        WindowCommand::GuiTimeline { track_heights, .. } => {
            if track_heights.is_empty() {
                "Timeline view".into()
            } else {
                let names: Vec<String> = track_heights
                    .keys()
                    .map(|k| d.track_name(sheet_id, k))
                    .collect();
                format!("Timeline view: {}", names.join(", "))
            }
        }
        WindowCommand::GuiStackedTimelines(p) => match &p.timeline {
            Some(t) => format!("Stacked timelines: {}", d.timeline(std::slice::from_ref(t))),
            None => "Stacked timelines".into(),
        },
        WindowCommand::GuiAudioZoom { seconds } => {
            format!("Audio Track zoom: {} s", num(*seconds))
        }
        WindowCommand::GuiOfflineRef { .. } => "Offline reference view".into(),
        WindowCommand::GuiWorkspace {
            dual_screen,
            full_screen_timeline,
            primary_display,
        } => {
            let mut parts = Vec::new();
            if let Some(v) = dual_screen {
                parts.push(format!("dual_screen={v}"));
            }
            if let Some(v) = full_screen_timeline {
                parts.push(format!("full_screen_timeline={v}"));
            }
            if let Some(name) = primary_display {
                parts.push(format!("primary_display={name}"));
            }
            if parts.is_empty() {
                "Edit page layout".into()
            } else {
                format!("Edit page layout: {}", parts.join(" "))
            }
        }
        WindowCommand::GuiLayoutLock { locked } => match locked {
            Some(true) => "Lock workspace layout".into(),
            Some(false) => "Unlock workspace layout".into(),
            None => "Toggle workspace layout lock".into(),
        },
        WindowCommand::GuiLayoutList {} => "List workspace layouts".into(),
        WindowCommand::GuiLayoutSave { name, .. } => format!("Save workspace layout {name}"),
        WindowCommand::GuiLayoutLoad { name } => format!("Load workspace layout {name}"),
        WindowCommand::GuiLayoutDelete { name } => format!("Delete workspace layout {name}"),
        WindowCommand::GuiLayoutReset {} => "Reset workspace layout".into(),
        WindowCommand::GuiInspectorPin { pinned, .. } => match pinned {
            Some(true) => "Pin inspector".into(),
            Some(false) => "Unpin inspector".into(),
            None => "Toggle inspector pin".into(),
        },
        WindowCommand::GuiTrimEditor(p) => match &p.track {
            Some(t) => format!("Trim editor: {}", d.track_name(sheet_id, t)),
            None if p.close => "Close Trim editor".into(),
            None => "Trim editor".into(),
        },
        WindowCommand::GuiDynamicTrim { .. } => "Dynamic Trim".into(),
        WindowCommand::GuiEditTool { .. } => "gui.edit_tool".into(),
        WindowCommand::GuiWindow(_) => "Window".into(),
        WindowCommand::GuiQuit {} => "Quit".into(),
        WindowCommand::GuiLog { .. } => "Command log".into(),
        WindowCommand::GuiScreenshot { .. } => "Screenshot".into(),
    }
}

fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        v.to_string()
    }
}

fn scope_name(scope: Scope) -> &'static str {
    match scope {
        Scope::Waveform => "waveform",
        Scope::Parade => "parade",
        Scope::Vectorscope => "vectorscope",
        Scope::Histogram => "histogram",
        Scope::Chromaticity => "chromaticity",
    }
}

fn viewer_frame_name(mode: vidcut_commands::ViewerFrame) -> &'static str {
    match mode {
        vidcut_commands::ViewerFrame::Page => "page",
        vidcut_commands::ViewerFrame::Enhanced => "enhanced",
        vidcut_commands::ViewerFrame::FullScreen => "full_screen",
    }
}

fn viewers_name(v: vidcut_commands::Viewers) -> &'static str {
    match v {
        vidcut_commands::Viewers::Both => "both",
        vidcut_commands::Viewers::Left => "left",
        vidcut_commands::Viewers::Right => "right",
    }
}

fn page_name(page: Page) -> &'static str {
    match page {
        Page::Cut => "cut",
        Page::Edit => "edit",
        Page::Effects => "effects",
        Page::Color => "color",
        Page::Audio => "audio",
        Page::Export => "export",
    }
}

fn panel_name(panel: GuiPanel) -> &'static str {
    match panel {
        GuiPanel::QuickExport => "quick_export",
        GuiPanel::Jobs => "jobs",
        GuiPanel::Mixer => "mixer",
        GuiPanel::BusFormat => "bus_format",
        GuiPanel::BusAssign => "bus_assign",
        GuiPanel::VcaAssign => "vca_assign",
        GuiPanel::Preferences => "preferences",
        GuiPanel::KeyboardCustomization => "keyboard_customization",
        GuiPanel::Help => "help",
        GuiPanel::History => "history",
        GuiPanel::Transcription => "transcription",
        GuiPanel::Voices => "voices",
        GuiPanel::Metadata => "metadata",
        GuiPanel::ClipInfo => "clip_info",
        GuiPanel::ManageRenderCache => "manage_render_cache",
        GuiPanel::MediaStorage => "media_storage",
        GuiPanel::Media => "media",
        GuiPanel::SyncBin => "sync_bin",
        GuiPanel::SyncClips => "sync_clips",
        GuiPanel::Transitions => "transitions",
        GuiPanel::AudioTransitions => "audio_transitions",
        GuiPanel::Titles => "titles",
        GuiPanel::Effects => "effects",
        GuiPanel::Generators => "generators",
        GuiPanel::Inspector => "inspector",
        GuiPanel::Keyframes => "keyframes",
        GuiPanel::KeyframeTray => "keyframe_tray",
        GuiPanel::KeyframeWindow => "keyframe_window",
        GuiPanel::Transform => "transform",
        GuiPanel::Crop => "crop",
        GuiPanel::DynamicZoom => "dynamic_zoom",
        GuiPanel::SpeedTool => "speed_tool",
        GuiPanel::ColorTool => "color_tool",
        GuiPanel::SmartReframe => "smart_reframe",
        GuiPanel::EffectsOverlay => "effects_overlay",
        GuiPanel::Tools => "tools",
        GuiPanel::TitleText => "title_text",
        GuiPanel::TextPlusText => "text_plus_text",
        GuiPanel::SelectTool => "select_tool",
        GuiPanel::EffectsSearch => "effects_search",
        GuiPanel::Equalizer => "equalizer",
        GuiPanel::Dynamics => "dynamics",
        GuiPanel::PathSettings => "path_settings",
        GuiPanel::BusSends => "bus_sends",
        GuiPanel::Pan => "pan",
        GuiPanel::DialogueLeveler => "dialogue_leveler",
        GuiPanel::Insert => "insert",
        GuiPanel::Plugin => "plugin",
        GuiPanel::Meters => "meters",
        GuiPanel::SourceViewer => "source_viewer",
        GuiPanel::EffectsLibrary => "effects_library",
        GuiPanel::EditIndex => "edit_index",
        GuiPanel::TrackIndex => "track_index",
        GuiPanel::MarkerIndex => "marker_index",
        GuiPanel::AudioTrack => "audio_track",
        GuiPanel::Offline => "offline",
        GuiPanel::CommandPalette => "command_palette",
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
