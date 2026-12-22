use vidcut_commands::{
    EditPointAnswer, GuiStateAnswer, PlayerStateAnswer, Response, TimecodeDisplay, TrackNames,
    WindowAnswer,
};
use vidcut_project::model::MAIN;

pub(super) fn print(method: &str, r: &Response, answer: &WindowAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        WindowAnswer::FrameRender(a) => println!(
            "wrote {} (frame {}, {}x{})",
            a.path.display(),
            a.frame,
            a.width,
            a.height
        ),
        WindowAnswer::FrameScope(a) => println!(
            "wrote {} ({} of frame {}, {}, {}x{})",
            a.path.display(),
            serde_name(serde_json::json!(a.scope)),
            a.frame,
            a.colors,
            a.width,
            a.height
        ),
        WindowAnswer::ViewerGuides(a) => println!(
            "guides: {}",
            serde_json::to_string(&a.guides).unwrap_or_default()
        ),
        WindowAnswer::ViewerScopes(a) => println!(
            "scopes: {}",
            serde_json::to_string(&a.scopes).unwrap_or_default()
        ),
        WindowAnswer::PlayerStats(s) => {
            println!("{}", state_line(s));
            if let Some(stats) = &s.stats {
                for (heading, rows) in stats.groups() {
                    println!("  {heading}");
                    for (label, fact) in rows {
                        println!("    {label:<12}  {fact}");
                    }
                }
            }
        }
        WindowAnswer::PlayerState(s)
        | WindowAnswer::PlayerPlay(s)
        | WindowAnswer::PlayerPause(s)
        | WindowAnswer::PlayerToggle(s)
        | WindowAnswer::PlayerSeek(s)
        | WindowAnswer::PlayerStep(s)
        | WindowAnswer::PlayerMute(s)
        | WindowAnswer::PlayerAudioScrubbing(s)
        | WindowAnswer::PlayerPostRoll(s)
        | WindowAnswer::PlayerLoop(s)
        | WindowAnswer::PlayerBounds(s)
        | WindowAnswer::ViewerSet(s)
        | WindowAnswer::ViewerLoad(s)
        | WindowAnswer::ViewerMatchFrame(s)
        | WindowAnswer::ViewerSwap(s) => println!("{}", state_line(s)),
        WindowAnswer::GuiScreenshot(a) => {
            println!("wrote {} ({}x{})", a.path.display(), a.width, a.height);
        }
        WindowAnswer::GuiLog(entries) => {
            for e in entries {
                let status = match e.error.as_deref() {
                    Some(err) => format!("  ERROR {err}"),
                    None => String::new(),
                };
                println!("#{:<5} {:<7} {}{}", e.seq, e.origin, e.summary, status);
            }
        }
        WindowAnswer::GuiQuit
        | WindowAnswer::GuiWindow
        | WindowAnswer::GuiTrimEditor
        | WindowAnswer::GuiDynamicTrim => println!("ok {method}"),
        WindowAnswer::GuiLayoutLock(a) => {
            println!("layout {}", if a.locked { "locked" } else { "unlocked" })
        }
        WindowAnswer::GuiLayoutList(a) => {
            let active = if a.active.is_empty() {
                "-"
            } else {
                a.active.as_str()
            };
            println!(
                "active {active}, locked {}: {}",
                if a.locked { "yes" } else { "no" },
                if a.layouts.is_empty() {
                    "-".to_string()
                } else {
                    a.layouts.join(", ")
                }
            );
        }
        WindowAnswer::GuiLayoutSave(a) => println!("ok {method} {}", a.name),
        WindowAnswer::GuiLayoutLoad(a) => println!("ok {method} {}", a.name),
        WindowAnswer::GuiLayoutDelete(a) => println!("ok {method} {}", a.deleted),
        WindowAnswer::GuiLayoutReset(_) => println!("ok {method} default"),
        WindowAnswer::GuiInspectorPin(a) => {
            let clip = a
                .clip
                .map_or_else(|| "selection".to_string(), |c| c.to_string());
            match (r.dry_run, a.pinned) {
                (true, true) => println!("would pin inspector to {clip}"),
                (true, false) => println!("would unpin inspector"),
                (false, true) => println!("inspector pinned to {clip}"),
                (false, false) => println!("inspector unpinned"),
            }
        }
        WindowAnswer::GuiState(s)
        | WindowAnswer::GuiShow(s)
        | WindowAnswer::GuiClose(s)
        | WindowAnswer::GuiViewerOverlay(s)
        | WindowAnswer::GuiTarget(s)
        | WindowAnswer::GuiTimeline(s)
        | WindowAnswer::GuiStackedTimelines(s)
        | WindowAnswer::GuiAudioZoom(s)
        | WindowAnswer::GuiOfflineRef(s)
        | WindowAnswer::GuiWorkspace(s)
        | WindowAnswer::GuiPage(s)
        | WindowAnswer::GuiNodes(s)
        | WindowAnswer::GuiGradeNodes(s)
        | WindowAnswer::GuiNodeView(s)
        | WindowAnswer::GuiGallery(s)
        | WindowAnswer::GuiViewers(s)
        | WindowAnswer::GuiPageTime(s)
        | WindowAnswer::GuiKeyframes(s) => print_gui_state(s, &r.track_names),
        other => println!(
            "{}",
            serde_json::to_string_pretty(&vidcut_json::answer_to_public_json(
                &vidcut_commands::Answer::Window(other.clone()),
                &r.track_names
            ))
            .unwrap_or_default()
        ),
    }
}

pub(super) fn state_line(v: &PlayerStateAnswer) -> String {
    let player = |tc: &str, pos: i64, frames: i64, playing: bool, speed: f64, err: Option<&str>| {
        let what = if playing {
            if speed != 1.0 {
                format!("playing {speed:+}x")
            } else {
                "playing".to_string()
            }
        } else {
            "stopped".to_string()
        };
        let mut s = format!("{tc} ({pos}/{frames}) {what}");
        if let Some(e) = err {
            s.push_str(&format!(" ERROR {e}"));
        }
        s
    };
    let source = &v.source;
    let source_text = match source.media {
        Some(m) => {
            let frame = source
                .source_frame
                .map_or_else(|| "null".to_string(), |f| f.to_string());
            format!("{} {m} @{frame}", source.content)
        }
        None => "source -".to_string(),
    };
    let count = match v.timecode_display {
        TimecodeDisplay::Auto => String::new(),
        other => format!(", {}", serde_name(serde_json::json!(other))),
    };
    format!(
        "viewer {}{}{} | timeline {} | {} {}",
        serde_name(serde_json::json!(v.viewer)),
        count,
        if v.looping { ", looping" } else { "" },
        player(
            &v.timeline.position_tc,
            v.timeline.position,
            v.timeline.frames,
            v.timeline.playing,
            v.timeline.speed,
            v.timeline.error.as_deref()
        ),
        source_text,
        if source.loaded {
            player(
                &source.position_tc,
                source.position,
                source.frames,
                source.playing,
                source.speed,
                source.error.as_deref(),
            )
        } else {
            String::new()
        }
    )
    .trim_end()
    .to_string()
}

fn on_off(v: bool) -> &'static str {
    if v { "on" } else { "off" }
}

fn serde_name(v: serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    }
}

fn format_edit(e: &EditPointAnswer, names: &TrackNames) -> String {
    format!(
        "{} {} {}",
        e.at,
        names.track_name(e.track),
        serde_name(serde_json::json!(e.side))
    )
}

fn format_edits(edits: &[EditPointAnswer], names: &TrackNames) -> String {
    if edits.is_empty() {
        "-".into()
    } else {
        edits
            .iter()
            .map(|e| format_edit(e, names))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn print_gui_state(v: &GuiStateAnswer, names: &TrackNames) {
    let t = &v.timeline.base;
    let grade_nodes: Vec<String> = v.grade_nodes.iter().map(ToString::to_string).collect();
    println!("page {}", serde_name(serde_json::json!(v.page)));
    println!(
        "effects clip {}, nodes {}, active {}",
        v.clip.map_or_else(|| "-".into(), |c| c.to_string()),
        if v.nodes.is_empty() {
            "-".to_string()
        } else {
            v.nodes.join(" ")
        },
        v.node.as_deref().unwrap_or("-")
    );
    println!(
        "effects viewers left {}, right {}, shown {}",
        v.viewers.left.as_deref().unwrap_or("-"),
        v.viewers.right.as_deref().unwrap_or("-"),
        serde_name(serde_json::json!(v.viewers.shown))
    );
    println!(
        "color grade {}, palette {} ({}), window {}, nodes {}, current {}",
        serde_name(serde_json::json!(v.grade)),
        serde_name(serde_json::json!(v.palette)),
        serde_name(serde_json::json!(v.primaries)),
        v.window,
        if grade_nodes.is_empty() {
            "-".to_string()
        } else {
            grade_nodes.join(" ")
        },
        v.grade_node.map_or_else(|| "-".into(), |n| n.to_string())
    );
    if let Some(time) = &v.time {
        println!(
            "effects playhead {} (source {}..{}, In {}, Out {}), speed {}, loop {}",
            time.at,
            time.first,
            time.last,
            time.mark_in,
            time.out,
            time.speed,
            match (time.looping, time.ping_pong) {
                (false, _) => "off",
                (true, false) => "on",
                (true, true) => "ping pong",
            }
        );
    }
    println!(
        "edit {}",
        v.edit
            .as_ref()
            .map_or_else(|| "-".into(), |e| format_edit(e, names))
    );
    println!("edits {}", format_edits(&v.edits, names));
    println!(
        "target {}",
        v.target
            .map_or_else(|| MAIN.to_string(), |id| names.track_name(id))
    );
    println!(
        "timeline zoom {} px/frame, fixed playhead {}, snap {}, trim to audio {}, linked selection {}, safe edit {}",
        t.zoom,
        on_off(t.fixed_playhead),
        on_off(t.snap),
        on_off(t.trim_to_audio),
        on_off(t.linked_selection),
        on_off(t.safe_edit)
    );
    println!(
        "clips show names {}, durations {}, status {}, pictures as {}, waveforms {}",
        on_off(t.names),
        on_off(t.durations),
        on_off(t.status),
        serde_name(serde_json::json!(t.clip_view)),
        on_off(t.waveforms)
    );
    println!(
        "edit page tracks: video {} pt, audio {} pt, subtitles {}, fixed playhead at {}",
        t.video_height,
        t.audio_height,
        on_off(t.subtitle_tracks),
        t.fixed_at
    );
    println!(
        "waveforms: style {}, non-rectified {}, full {}, borders {}, zoom {}",
        serde_name(serde_json::json!(t.waveform_style)),
        on_off(t.non_rectified),
        on_off(t.full_waveforms),
        on_off(t.waveform_borders),
        t.waveform_zoom
    );
    println!(
        "boring detector {} (longer than {} s, shorter than {} frames)",
        on_off(t.boring),
        t.boring_secs,
        t.jump_frames
    );
    println!("subtitle tracks minimized {}", on_off(t.minimize_subtitles));
    let st = &v.stacked_timelines;
    let panes: Vec<String> = st
        .panes
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let tabs: Vec<String> = p
                .tabs
                .iter()
                .enumerate()
                .map(|(ti, tab)| {
                    let name = tab.map_or_else(|| "-".to_string(), |id| id.to_string());
                    if ti == p.active_tab {
                        format!("*{name}")
                    } else {
                        name
                    }
                })
                .collect();
            let mark = if i == st.active_pane { "*" } else { "" };
            format!("{mark}p{i}[{}]", tabs.join(","))
        })
        .collect();
    let src = if st.source_open {
        st.source_timeline
            .map_or_else(|| "-".to_string(), |id| id.to_string())
    } else {
        "off".to_string()
    };
    println!(
        "stacked timelines {} ({}, source {})",
        on_off(t.stacked_timelines),
        panes.join(" "),
        src
    );
    println!(
        "viewer background {}, scrollbar {}, offline compare {} ({:.0}%{})",
        serde_name(serde_json::json!(v.timeline.viewer_background)),
        serde_name(serde_json::json!(t.scrollbar_mode)),
        serde_name(serde_json::json!(v.offline_ref.compare)),
        v.offline_ref.position * 100.0,
        if v.offline_ref.invert {
            ", inverted"
        } else {
            ""
        }
    );
    let windows: Vec<String> = v
        .windows
        .iter()
        .map(|p| serde_name(serde_json::json!(p)))
        .collect();
    println!(
        "windows {}",
        if windows.is_empty() {
            "-".to_string()
        } else {
            windows.join(" ")
        }
    );
    println!("audio track zoom {} s", v.audio_zoom);
    println!(
        "dual screen {}, full screen timeline {}, primary display {}",
        on_off(v.dual_screen),
        on_off(v.full_screen_timeline),
        v.primary_display.as_deref().unwrap_or("-")
    );
    let hidden = v.hidden_overlay.map(|p| serde_name(serde_json::json!(p)));
    println!("hidden overlay {}", hidden.as_deref().unwrap_or("-"));
    println!(
        "layout locked {}, active {}, modified {}",
        on_off(v.layout_locked),
        if v.active_layout.is_empty() {
            "-"
        } else {
            v.active_layout.as_str()
        },
        on_off(v.layout_modified),
    );
}
