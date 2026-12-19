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
            None => {
                let mut f = Fields::new();
                f.opt_disp("enabled", &g.enabled);
                f.opt("framing", &g.framing);
                f.opt_disp("extents", &g.extents);
                f.opt_disp("action", &g.action);
                f.opt_disp("title", &g.title);
                f.opt_disp("center", &g.center);
                f.finish("Viewer guides")
            }
        },
        WindowCommand::ViewerScopes(s) => {
            let mut f = Fields::new();
            f.opt_disp("waveform", &s.waveform);
            f.opt_disp("parade", &s.parade);
            f.opt_disp("vectorscope", &s.vectorscope);
            f.opt_disp("histogram", &s.histogram);
            f.opt_disp("chromaticity", &s.chromaticity);
            f.opt("scale", &s.scale);
            f.opt_disp("video_levels", &s.video_levels);
            f.opt_disp("low_pass", &s.low_pass);
            f.opt("waveform_mode", &s.waveform_mode);
            f.opt_disp("waveform_red", &s.waveform_red);
            f.opt_disp("waveform_green", &s.waveform_green);
            f.opt_disp("waveform_blue", &s.waveform_blue);
            f.opt_disp("waveform_colorize", &s.waveform_colorize);
            f.opt_disp("waveform_extents", &s.waveform_extents);
            f.opt_disp("waveform_brightness", &s.waveform_brightness);
            f.opt_disp("waveform_graticule", &s.waveform_graticule);
            f.opt("parade_mode", &s.parade_mode);
            f.opt_disp("parade_colorize", &s.parade_colorize);
            f.opt_disp("parade_extents", &s.parade_extents);
            f.opt_disp("parade_brightness", &s.parade_brightness);
            f.opt_disp("parade_graticule", &s.parade_graticule);
            f.opt_disp("skin_tone", &s.skin_tone);
            f.opt_disp("vectorscope_colorize", &s.vectorscope_colorize);
            f.opt_disp("vectorscope_extents", &s.vectorscope_extents);
            f.opt_disp("vectorscope_brightness", &s.vectorscope_brightness);
            f.opt_disp("vectorscope_graticule", &s.vectorscope_graticule);
            f.opt_disp("vectorscope_zoom", &s.vectorscope_zoom);
            f.opt_disp("vectorscope_show_graticule", &s.vectorscope_show_graticule);
            f.opt("vectorscope_tone", &s.vectorscope_tone);
            f.opt_disp("vectorscope_low", &s.vectorscope_low);
            f.opt_disp("vectorscope_high", &s.vectorscope_high);
            f.opt("histogram_mode", &s.histogram_mode);
            f.opt_disp("histogram_gain", &s.histogram_gain);
            f.opt_disp("histogram_graticule", &s.histogram_graticule);
            f.opt("chromaticity_mode", &s.chromaticity_mode);
            f.opt("chromaticity_gamut", &s.chromaticity_gamut);
            f.opt_disp("chromaticity_brightness", &s.chromaticity_brightness);
            f.opt_disp("chromaticity_graticule", &s.chromaticity_graticule);
            f.opt_disp("chromaticity_zoom", &s.chromaticity_zoom);
            f.opt_disp(
                "chromaticity_show_graticule",
                &s.chromaticity_show_graticule,
            );
            f.finish("Viewer scopes")
        }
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
        WindowCommand::PlayerBounds {
            from,
            to,
            looping,
            ping_pong,
        } => {
            if from.is_none() && to.is_none() && !*looping && !*ping_pong {
                "Play without bounds".into()
            } else {
                let mut f = Fields::new();
                f.opt_disp("from", from);
                f.opt_disp("to", to);
                f.flag("loop", *looping);
                f.flag("ping_pong", *ping_pong);
                f.finish("Play bounds")
            }
        }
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
        WindowCommand::GuiNodeView { zoom, list, wide } => {
            let mut f = Fields::new();
            f.opt("zoom", zoom);
            f.opt_disp("list", list);
            f.opt_disp("wide", wide);
            f.finish("Node view")
        }
        WindowCommand::GuiGallery(g) => {
            let mut f = Fields::new();
            f.opt_disp("album", &g.album);
            f.opt_disp("albums", &g.albums);
            f.opt_disp("memories", &g.memories);
            f.opt("album_sort", &g.album_sort);
            f.opt("album_sort_order", &g.album_sort_order);
            f.opt_disp("preview_memory", &g.preview_memory);
            f.finish("Gallery")
        }
        WindowCommand::GuiWipe(w) => {
            let mut f = Fields::new();
            f.opt_disp("on", &w.on);
            if let Some(still) = &w.still {
                match still {
                    Some(id) => f.0.push(format!("still={id}")),
                    None => f.0.push("still=none".into()),
                }
            }
            f.opt("style", &w.style);
            f.opt_disp("invert", &w.invert);
            f.opt_disp("position", &w.position);
            f.opt_disp("angle", &w.angle);
            f.opt("box_rect", &w.box_rect);
            f.finish("Gallery wipe")
        }
        WindowCommand::GuiSplitScreen { on, mode, outline } => {
            let mut f = Fields::new();
            f.opt_disp("on", on);
            f.opt("mode", mode);
            f.opt_disp("outline", outline);
            f.finish("Split screen")
        }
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
        WindowCommand::GuiKeyframes(k) => {
            let mut f = Fields::new();
            f.opt("tab_filter", &k.tab_filter);
            f.opt("tray_filter", &k.tray_filter);
            f.opt("params", &k.params);
            f.opt("ruler", &k.ruler);
            f.opt_disp("legacy_speed_mode", &k.legacy_speed_mode);
            f.flag("reset", k.reset);
            f.finish("Keyframes view")
        }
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
        WindowCommand::GuiSourceTracks { off, rows } => {
            let mut f = Fields::new();
            f.opt("off", off);
            f.opt("rows", rows);
            f.finish("Source tracks")
        }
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
        WindowCommand::GuiTimeline {
            options,
            track_heights,
        } => {
            let mut f = Fields::new();
            f.opt_disp("zoom", &options.zoom);
            f.opt_disp("fixed_playhead", &options.fixed_playhead);
            f.opt_disp("snap", &options.snap);
            f.opt_disp("trim_to_audio", &options.trim_to_audio);
            f.opt_disp("linked_selection", &options.linked_selection);
            f.opt_disp("safe_edit", &options.safe_edit);
            f.opt_disp("names", &options.names);
            f.opt_disp("durations", &options.durations);
            f.opt_disp("status", &options.status);
            f.opt_disp("speed_keyframes", &options.speed_keyframes);
            f.opt("clip_view", &options.clip_view);
            f.opt_disp("waveforms", &options.waveforms);
            f.opt_disp("subtitle_tracks", &options.subtitle_tracks);
            f.opt_disp("stacked_timelines", &options.stacked_timelines);
            f.opt_disp("video_height", &options.video_height);
            f.opt_disp("audio_height", &options.audio_height);
            f.opt_disp("fixed_at", &options.fixed_at);
            f.opt_disp("non_rectified", &options.non_rectified);
            f.opt_disp("full_waveforms", &options.full_waveforms);
            f.opt_disp("waveform_borders", &options.waveform_borders);
            f.opt("waveform_style", &options.waveform_style);
            f.opt_disp("waveform_zoom", &options.waveform_zoom);
            f.opt_disp("boring", &options.boring);
            f.opt_disp("boring_secs", &options.boring_secs);
            f.opt_disp("jump_frames", &options.jump_frames);
            f.opt_disp("minimize_subtitles", &options.minimize_subtitles);
            f.opt_disp("exclusive_solo", &options.exclusive_solo);
            f.opt_disp("multiview", &options.multiview);
            f.opt_disp("layers", &options.layers);
            f.opt_disp("layered", &options.layered);
            f.opt_disp("preview_marks", &options.preview_marks);
            f.opt_disp(
                "selection_follows_playhead",
                &options.selection_follows_playhead,
            );
            f.opt("flag_color", &options.flag_color);
            f.opt("hidden_flags", &options.hidden_flags);
            f.opt("viewer_background", &options.viewer_background);
            f.opt("scrollbar_mode", &options.scrollbar_mode);
            f.opt("offline_compare", &options.offline_compare);
            if !track_heights.is_empty() {
                let heights: Vec<String> = track_heights
                    .iter()
                    .map(|(k, v)| format!("{}={v}", d.track_name(sheet_id, k)))
                    .collect();
                f.0.push(format!("track_heights={}", heights.join(",")));
            }
            f.finish("Timeline view")
        }
        WindowCommand::GuiStackedTimelines(p) => {
            let mut f = Fields::new();
            f.0.push(format!("action={:?}", p.action));
            f.opt_disp("pane", &p.pane);
            f.opt_disp("tab", &p.tab);
            if let Some(t) = &p.timeline {
                f.0.push(format!("timeline={}", d.timeline(std::slice::from_ref(t))));
            }
            f.opt_disp("to_pane", &p.to_pane);
            f.opt_disp("to_tab", &p.to_tab);
            f.opt_disp("source", &p.source);
            f.finish("Stacked timelines")
        }
        WindowCommand::GuiAudioZoom { seconds } => {
            format!("Audio Track zoom: {} s", num(*seconds))
        }
        WindowCommand::GuiOfflineRef {
            compare,
            position,
            invert,
        } => {
            let mut f = Fields::new();
            f.opt("compare", compare);
            f.opt_disp("position", position);
            f.opt_disp("invert", invert);
            f.finish("Offline reference view")
        }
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
        WindowCommand::GuiDynamicTrim(p) => {
            let mut f = Fields::new();
            f.opt_disp("on", &p.on);
            f.opt("side", &p.side);
            f.opt("mode", &p.mode);
            f.opt_disp("run", &p.run);
            f.opt_disp("step", &p.step);
            f.finish("Dynamic Trim")
        }
        WindowCommand::GuiEditTool { tool } => format!("gui.edit_tool tool={tool:?}"),
        WindowCommand::GuiWindow(w) => {
            let mut f = Fields::new();
            f.opt("size", &w.size);
            f.opt("position", &w.position);
            f.opt_disp("minimized", &w.minimized);
            f.opt_disp("maximized", &w.maximized);
            f.opt_disp("fullscreen", &w.fullscreen);
            f.finish("Window")
        }
        WindowCommand::GuiQuit {} => "Quit".into(),
        WindowCommand::GuiLog { .. } => "Command log".into(),
        WindowCommand::GuiScreenshot { .. } => "Screenshot".into(),
    }
}

struct Fields(Vec<String>);

impl Fields {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn opt<T: std::fmt::Debug>(&mut self, key: &str, value: &Option<T>) {
        if let Some(v) = value {
            self.0.push(format!("{key}={v:?}"));
        }
    }

    fn opt_disp<T: std::fmt::Display>(&mut self, key: &str, value: &Option<T>) {
        if let Some(v) = value {
            self.0.push(format!("{key}={v}"));
        }
    }

    fn flag(&mut self, key: &str, on: bool) {
        if on {
            self.0.push(key.into());
        }
    }

    fn finish(self, base: &str) -> String {
        if self.0.is_empty() {
            base.into()
        } else {
            format!("{base}: {}", self.0.join(" "))
        }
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
