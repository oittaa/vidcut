use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_commands::{
    EditPointAnswer, GuiStateAnswer, PlayerStateAnswer, TrackNames, WindowAnswer,
};
use vidcut_project::automation::Param;
use vidcut_project::model::MAIN;

use super::json_err;

pub(crate) fn player_state_public_json(a: &PlayerStateAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(auto) = &a.automation_clipboard {
        v["automation_clipboard"] = json!({
            "track": auto.track.public_name(names),
            "param": auto.param,
            "params": auto.params,
        });
    }
    v
}

fn edit_point_public_json(e: &EditPointAnswer, names: &TrackNames) -> Value {
    json!({
        "at": e.at,
        "track": names.track_name(e.track),
        "side": e.side,
    })
}

fn gui_state_public_json(a: &GuiStateAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    v["edit"] = match &a.edit {
        Some(e) => edit_point_public_json(e, names),
        None => Value::Null,
    };
    v["edits"] = Value::Array(
        a.edits
            .iter()
            .map(|e| edit_point_public_json(e, names))
            .collect(),
    );
    v["target"] = json!(
        a.target
            .map_or_else(|| MAIN.to_string(), |id| names.track_name(id))
    );
    let heights: BTreeMap<String, f32> = a
        .timeline
        .base
        .track_heights
        .iter()
        .map(|(&id, &h)| (names.track_name(id), h))
        .collect();
    if let Some(tl) = v.get_mut("timeline").and_then(Value::as_object_mut) {
        tl.insert("track_heights".into(), json!(heights));
    }
    let rows: BTreeMap<String, Param> = a
        .automation_rows
        .iter()
        .map(|e| (e.target.public_name(names), e.param))
        .collect();
    v["automation_rows"] = json!(rows);
    v["inspected_track"] = json!(a.inspected_track.map(|id| names.track_name(id)));
    v
}

fn parse<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(json_err)
}

pub(super) fn to_ipc_json(a: &WindowAnswer) -> Value {
    match a {
        WindowAnswer::FrameRender(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::FrameScope(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::ViewerMarksSet(m) | WindowAnswer::ViewerMarksClear(m) => {
            serde_json::to_value(m).unwrap_or_default()
        }
        WindowAnswer::ViewerGuides(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::ViewerScopes(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::ViewerSet(s)
        | WindowAnswer::ViewerFrame(s)
        | WindowAnswer::ViewerLoad(s)
        | WindowAnswer::ViewerMatchFrame(s)
        | WindowAnswer::ViewerSwap(s)
        | WindowAnswer::PlayerPlay(s)
        | WindowAnswer::PlayerPause(s)
        | WindowAnswer::PlayerToggle(s)
        | WindowAnswer::PlayerSeek(s)
        | WindowAnswer::PlayerStep(s)
        | WindowAnswer::PlayerState(s)
        | WindowAnswer::PlayerMute(s)
        | WindowAnswer::PlayerStats(s)
        | WindowAnswer::PlayerAudioScrubbing(s)
        | WindowAnswer::PlayerPostRoll(s)
        | WindowAnswer::PlayerLoop(s)
        | WindowAnswer::PlayerBounds(s)
        | WindowAnswer::PlayerFastReview(s) => serde_json::to_value(s).unwrap_or_default(),
        WindowAnswer::GuiScreenshot(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiLog(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiWindow
        | WindowAnswer::GuiQuit
        | WindowAnswer::GuiTrimEditor
        | WindowAnswer::GuiDynamicTrim => Value::Null,
        WindowAnswer::GuiOnly(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiSourceTracks(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiLayoutLock(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiLayoutList(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiLayoutSave(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiLayoutLoad(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiLayoutDelete(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiLayoutReset(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiInspectorPin(a) => serde_json::to_value(a).unwrap_or_default(),
        WindowAnswer::GuiShow(s)
        | WindowAnswer::GuiClose(s)
        | WindowAnswer::GuiViewerOverlay(s)
        | WindowAnswer::GuiPage(s)
        | WindowAnswer::GuiNodes(s)
        | WindowAnswer::GuiNodeView(s)
        | WindowAnswer::GuiGallery(s)
        | WindowAnswer::GuiWipe(s)
        | WindowAnswer::GuiSplitScreen(s)
        | WindowAnswer::GuiViewers(s)
        | WindowAnswer::GuiGradeNodes(s)
        | WindowAnswer::GuiPageTime(s)
        | WindowAnswer::GuiKeyframes(s)
        | WindowAnswer::GuiState(s)
        | WindowAnswer::GuiAutomation(s)
        | WindowAnswer::GuiMixer(s)
        | WindowAnswer::GuiElasticView(s)
        | WindowAnswer::GuiTarget(s)
        | WindowAnswer::GuiTimeline(s)
        | WindowAnswer::GuiStackedTimelines(s)
        | WindowAnswer::GuiAudioZoom(s)
        | WindowAnswer::GuiOfflineRef(s)
        | WindowAnswer::GuiWorkspace(s)
        | WindowAnswer::GuiEditTool(s) => serde_json::to_value(s).unwrap_or_default(),
    }
}

pub(super) fn to_public_json(a: &WindowAnswer, names: &TrackNames) -> Value {
    match a {
        WindowAnswer::ViewerSet(s)
        | WindowAnswer::ViewerFrame(s)
        | WindowAnswer::ViewerLoad(s)
        | WindowAnswer::ViewerMatchFrame(s)
        | WindowAnswer::ViewerSwap(s)
        | WindowAnswer::PlayerPlay(s)
        | WindowAnswer::PlayerPause(s)
        | WindowAnswer::PlayerToggle(s)
        | WindowAnswer::PlayerSeek(s)
        | WindowAnswer::PlayerStep(s)
        | WindowAnswer::PlayerState(s)
        | WindowAnswer::PlayerMute(s)
        | WindowAnswer::PlayerStats(s)
        | WindowAnswer::PlayerAudioScrubbing(s)
        | WindowAnswer::PlayerPostRoll(s)
        | WindowAnswer::PlayerLoop(s)
        | WindowAnswer::PlayerBounds(s)
        | WindowAnswer::PlayerFastReview(s) => player_state_public_json(s, names),
        WindowAnswer::GuiScreenshot(a) => json!({
            "path": a.path,
            "width": a.width,
            "height": a.height,
            "state": player_state_public_json(&a.state, names),
        }),
        WindowAnswer::GuiShow(s)
        | WindowAnswer::GuiClose(s)
        | WindowAnswer::GuiViewerOverlay(s)
        | WindowAnswer::GuiPage(s)
        | WindowAnswer::GuiNodes(s)
        | WindowAnswer::GuiNodeView(s)
        | WindowAnswer::GuiGallery(s)
        | WindowAnswer::GuiWipe(s)
        | WindowAnswer::GuiSplitScreen(s)
        | WindowAnswer::GuiViewers(s)
        | WindowAnswer::GuiGradeNodes(s)
        | WindowAnswer::GuiPageTime(s)
        | WindowAnswer::GuiKeyframes(s)
        | WindowAnswer::GuiState(s)
        | WindowAnswer::GuiAutomation(s)
        | WindowAnswer::GuiMixer(s)
        | WindowAnswer::GuiElasticView(s)
        | WindowAnswer::GuiTarget(s)
        | WindowAnswer::GuiTimeline(s)
        | WindowAnswer::GuiStackedTimelines(s)
        | WindowAnswer::GuiAudioZoom(s)
        | WindowAnswer::GuiOfflineRef(s)
        | WindowAnswer::GuiWorkspace(s)
        | WindowAnswer::GuiEditTool(s) => gui_state_public_json(s, names),
        other => to_ipc_json(other),
    }
}

pub(super) fn from_ipc_json(method: &str, value: Value) -> Result<WindowAnswer> {
    Ok(match method {
        "frame.render" => WindowAnswer::FrameRender(Box::new(parse(value)?)),
        "frame.scope" => WindowAnswer::FrameScope(Box::new(parse(value)?)),
        "viewer.set" => WindowAnswer::ViewerSet(Box::new(parse(value)?)),
        "viewer.marks.set" => WindowAnswer::ViewerMarksSet(parse(value)?),
        "viewer.marks.clear" => WindowAnswer::ViewerMarksClear(parse(value)?),
        "viewer.guides" => WindowAnswer::ViewerGuides(parse(value)?),
        "viewer.scopes" => WindowAnswer::ViewerScopes(parse(value)?),
        "viewer.frame" => WindowAnswer::ViewerFrame(Box::new(parse(value)?)),
        "viewer.load" => WindowAnswer::ViewerLoad(Box::new(parse(value)?)),
        "viewer.match_frame" => WindowAnswer::ViewerMatchFrame(Box::new(parse(value)?)),
        "viewer.swap" => WindowAnswer::ViewerSwap(Box::new(parse(value)?)),
        "player.play" => WindowAnswer::PlayerPlay(Box::new(parse(value)?)),
        "player.pause" => WindowAnswer::PlayerPause(Box::new(parse(value)?)),
        "player.toggle" => WindowAnswer::PlayerToggle(Box::new(parse(value)?)),
        "player.seek" => WindowAnswer::PlayerSeek(Box::new(parse(value)?)),
        "player.step" => WindowAnswer::PlayerStep(Box::new(parse(value)?)),
        "player.state" => WindowAnswer::PlayerState(Box::new(parse(value)?)),
        "player.mute" => WindowAnswer::PlayerMute(Box::new(parse(value)?)),
        "player.stats" => WindowAnswer::PlayerStats(Box::new(parse(value)?)),
        "player.audio_scrubbing" => WindowAnswer::PlayerAudioScrubbing(Box::new(parse(value)?)),
        "player.post_roll" => WindowAnswer::PlayerPostRoll(Box::new(parse(value)?)),
        "player.loop" => WindowAnswer::PlayerLoop(Box::new(parse(value)?)),
        "player.bounds" => WindowAnswer::PlayerBounds(Box::new(parse(value)?)),
        "player.fast_review" => WindowAnswer::PlayerFastReview(Box::new(parse(value)?)),
        "gui.screenshot" => WindowAnswer::GuiScreenshot(Box::new(parse(value)?)),
        "gui.log" => WindowAnswer::GuiLog(parse(value)?),
        "gui.window" => WindowAnswer::GuiWindow,
        "gui.quit" => WindowAnswer::GuiQuit,
        "gui.show" => WindowAnswer::GuiShow(Box::new(parse(value)?)),
        "gui.close" => WindowAnswer::GuiClose(Box::new(parse(value)?)),
        "gui.viewer_overlay" => WindowAnswer::GuiViewerOverlay(Box::new(parse(value)?)),
        "gui.page" => WindowAnswer::GuiPage(Box::new(parse(value)?)),
        "gui.nodes" => WindowAnswer::GuiNodes(Box::new(parse(value)?)),
        "gui.node_view" => WindowAnswer::GuiNodeView(Box::new(parse(value)?)),
        "gui.gallery" => WindowAnswer::GuiGallery(Box::new(parse(value)?)),
        "gui.wipe" => WindowAnswer::GuiWipe(Box::new(parse(value)?)),
        "gui.split_screen" => WindowAnswer::GuiSplitScreen(Box::new(parse(value)?)),
        "gui.viewers" => WindowAnswer::GuiViewers(Box::new(parse(value)?)),
        "gui.grade_nodes" => WindowAnswer::GuiGradeNodes(Box::new(parse(value)?)),
        "gui.page_time" => WindowAnswer::GuiPageTime(Box::new(parse(value)?)),
        "gui.keyframes" => WindowAnswer::GuiKeyframes(Box::new(parse(value)?)),
        "gui.state" => WindowAnswer::GuiState(Box::new(parse(value)?)),
        "gui.only" => WindowAnswer::GuiOnly(parse(value)?),
        "gui.source_tracks" => WindowAnswer::GuiSourceTracks(parse(value)?),
        "gui.automation" => WindowAnswer::GuiAutomation(Box::new(parse(value)?)),
        "gui.mixer" => WindowAnswer::GuiMixer(Box::new(parse(value)?)),
        "gui.elastic_view" => WindowAnswer::GuiElasticView(Box::new(parse(value)?)),
        "gui.target" => WindowAnswer::GuiTarget(Box::new(parse(value)?)),
        "gui.timeline" => WindowAnswer::GuiTimeline(Box::new(parse(value)?)),
        "gui.stacked_timelines" => WindowAnswer::GuiStackedTimelines(Box::new(parse(value)?)),
        "gui.audio_zoom" => WindowAnswer::GuiAudioZoom(Box::new(parse(value)?)),
        "gui.offline_ref" => WindowAnswer::GuiOfflineRef(Box::new(parse(value)?)),
        "gui.workspace" => WindowAnswer::GuiWorkspace(Box::new(parse(value)?)),
        "gui.layout.lock" => WindowAnswer::GuiLayoutLock(parse(value)?),
        "gui.layout.list" => WindowAnswer::GuiLayoutList(parse(value)?),
        "gui.layout.save" => WindowAnswer::GuiLayoutSave(parse(value)?),
        "gui.layout.load" => WindowAnswer::GuiLayoutLoad(parse(value)?),
        "gui.layout.delete" => WindowAnswer::GuiLayoutDelete(parse(value)?),
        "gui.layout.reset" => WindowAnswer::GuiLayoutReset(parse(value)?),
        "gui.inspector.pin" => WindowAnswer::GuiInspectorPin(parse(value)?),
        "gui.trim_editor" => WindowAnswer::GuiTrimEditor,
        "gui.dynamic_trim" => WindowAnswer::GuiDynamicTrim,
        "gui.edit_tool" => WindowAnswer::GuiEditTool(Box::new(parse(value)?)),
        _ => {
            return Err(vidcut_base::Error::internal(format!(
                "unknown window method {method}"
            )));
        }
    })
}
