use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::ClipId;
use vidcut_project::time::{Keyword, TimeContext, TimeSpec};

use crate::area::{Area, push_clip_ref};
use crate::types::{
    AutomationRows, ClipRef, EditTool, FrameRender, FrameScope, GuiDynamicTrim, GuiGallery,
    GuiKeyframes, GuiNodes, GuiPage, GuiPanel, GuiShow, GuiStackedTimelines, GuiTrimEditor,
    GuiWindow, GuiWipe, NodeZoom, OfflineCompare, PlayerStep, ScreenshotTarget, TimelineOptions,
    TrackRef, ViewerFrame, ViewerLoad, ViewerMarksSet, ViewerMode, ViewerSet, Viewers,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
pub enum WindowCommand {
    /// Render one frame as PNG: the timeline at `at`, with `media` that
    /// media's frame at `at` (source time), or with `generator` the frame of
    /// that generator as a source of 5 s.
    #[serde(rename = "frame.render")]
    FrameRender(FrameRender),
    /// Render one scope of the viewer picture as PNG: the timeline at `at`,
    /// drawn as the viewer draws it, with no window. The scope reads the
    /// picture through the Scopes LUT of the project. The answer gives the
    /// timeline color space and the marks of the scale.
    #[serde(rename = "frame.scope")]
    FrameScope(FrameScope),
    /// What the viewer shows, and how its timecode field counts.
    /// `mode` is `source_clip`, `source_tape`, `multi_source`, or `timeline`.
    /// Omitted, the viewer stays.
    /// `display` is the count (decision D91). Omitted, the count stays.
    /// `reset_timer1` stores the playhead on screen as Timer 1's zero for that player.
    /// The zero lasts for this session.
    /// `paste` seeks that playhead to a copied count, read in the display this call leaves.
    /// Give one of `mode`, `display`, `reset_timer1`, `paste`, `angle`,
    /// `alone`, `multicam`, `tracks`, `multicam_grid` or `multicam_page`.
    #[serde(rename = "viewer.set")]
    ViewerSet(ViewerSet),
    /// Set the In and/or Out of the Multi Source viewer, of a generator or a
    /// timeline clip open as the source, or of a compound clip open in the
    /// Source viewer. `out` is exclusive. In the Multi Source viewer they are
    /// frames of its scroll area and hold for each camera. The files' own
    /// source marks do not change. A change of bin clears them. A
    /// generator's marks last until another source opens, and they are not
    /// in the project. A compound clip's marks are in the project, as
    /// `media.marks.set` sets them. A timeline clip's marks are its ends: a
    /// new In or Out trims the clip, as `edit.trim` does. Without `ripple`,
    /// the clip keeps its place, so a gap opens or the next clip is
    /// overwritten. A linked clip on a locked track stays as it is, also
    /// with `ripple`. An In that would start the clip or a linked clip
    /// before 0 stops where the earliest of them starts at 0. The answer
    /// gives the marks after the trim.
    #[serde(rename = "viewer.marks.set")]
    ViewerMarksSet(ViewerMarksSet),
    /// Clear the In and Out of the Multi Source viewer, of a generator open as
    /// the source, or of a compound clip open in the Source viewer. A
    /// timeline clip keeps its marks.
    #[serde(rename = "viewer.marks.clear")]
    ViewerMarksClear {},
    /// Viewer framing and safe-area guides (decision D90). Stored in
    /// preferences, not the project. A field that is left out stays as it is.
    /// With no fields, toggles framing guides on or off.
    #[serde(rename = "viewer.guides")]
    ViewerGuides(vidcut_settings::preferences::GuidesPatch),
    /// The scopes of the viewer: a waveform, a parade, a vectorscope, a
    /// histogram and a CIE chromaticity scope of its picture, in the
    /// timeline color space, and the scale of the waveform, the parade and
    /// the histogram. Stored in preferences, not the project. A
    /// field that is left out stays as it is. With no fields, tells which
    /// scopes are on.
    #[serde(rename = "viewer.scopes")]
    ViewerScopes(vidcut_settings::preferences::ScopesPatch),
    /// Full screen or the enhanced viewer.
    /// `full_screen` fills the display with the viewer (Shift+F).
    /// `enhanced` fills the page with the viewer (Alt+F).
    /// `page` is the usual layout. Esc in the GUI returns to `page`.
    /// The choice lasts for this session. It is not in the project.
    #[serde(rename = "viewer.frame")]
    ViewerFrame { mode: ViewerFrame },
    /// Open a media item in the viewer as Source Clip, optionally at a source
    /// time. With `generator`, open that generator as a source of 5 s. With
    /// `compound`, open a compound clip of the Media tab. With `timeline`,
    /// open a project timeline in the Source Viewer. With `clip`, open
    /// the file of a timeline clip. The open timeline does not change.
    #[serde(rename = "viewer.load")]
    ViewerLoad(ViewerLoad),
    /// Match Frame (F). From the timeline: the file of the clip at the
    /// playhead opens as Source Clip, with the range of the clip as its In
    /// and Out, at the frame in line with the timeline playhead. The clip is
    /// a selected clip at the playhead on any track, else the clip on the
    /// highest video track with Auto Select on, else on the lowest audio
    /// track with Auto Select on. A compound clip opens as itself, with the
    /// range of the timeline clip as its In and Out. Before frame 0 of the
    /// file, the source playhead goes to frame 0. With a compound clip as
    /// Source Clip, a frame inside it that shows the same frame comes
    /// first. From Source Clip: the timeline playhead goes to the next
    /// frame that shows the frame of the source playhead, first in a copy
    /// of the compound clip.
    #[serde(rename = "viewer.match_frame")]
    ViewerMatchFrame {
        /// A timeline clip to match from, as Alt and a double-click do: an
        /// id (`c3`), or the clip under a frame of a track (`V1@1m`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The viewer to match from. Default: the viewer with the focus.
        #[serde(default)]
        viewer: Option<ViewerMode>,
        /// Open the clip inside a compound clip or nested timeline (Match Frame
        /// to Source Clip). From Source Clip: the clip inside the compound clip
        /// or timeline at the source playhead, and the timeline playhead stays.
        #[serde(default)]
        inner: bool,
    },
    /// Swap the timeline loaded in the Source Viewer with the open timeline
    /// (Ctrl+Page Up). Refused when no timeline is open in the Source Viewer.
    #[serde(rename = "viewer.swap")]
    ViewerSwap {},
    /// Play the viewer (`speed` < 0 plays backwards). With `viewer`, switch to it first.
    #[serde(rename = "player.play")]
    PlayerPlay {
        #[serde(default)]
        speed: Option<f64>,
        #[serde(default)]
        viewer: Option<ViewerMode>,
        /// Update playback speed without resetting the current play epoch or busy video decode.
        #[serde(default)]
        smooth: bool,
    },
    #[serde(rename = "player.pause")]
    PlayerPause {
        #[serde(default)]
        viewer: Option<ViewerMode>,
    },
    /// Play/stop (Space).
    #[serde(rename = "player.toggle")]
    PlayerToggle {
        #[serde(default)]
        viewer: Option<ViewerMode>,
    },
    /// Move the playhead and wait until the frame is shown. Times are relative
    /// to the viewer's content (`+10f` and `-2s` are relative to the playhead).
    /// `fast` marks a scrub (a drag of the playhead): it is left out of the
    /// command log. Every seek shows its exact frame.
    #[serde(rename = "player.seek")]
    PlayerSeek {
        at: TimeSpec,
        #[serde(default)]
        viewer: Option<ViewerMode>,
        #[serde(default)]
        fast: bool,
    },
    /// Step frames (negative: backwards).
    #[serde(rename = "player.step")]
    PlayerStep(PlayerStep),
    /// Viewer mode, both playheads, the source clip and selection.
    /// `timecode` is the text in the timecode field, or `-`.
    /// `timecode_display` is how that field counts (decision D91).
    /// `timer1_origin` is each player's Timer 1 zero, `source` and
    /// `timeline`, or null until a reset. The zeros last for this session.
    /// `bounds` is what `player.bounds` holds, or null.
    #[serde(rename = "player.state")]
    PlayerState {},
    /// Mute what the viewer plays, without changing the project (the monitoring
    /// mute next to the meter). Without `mute`, toggles.
    #[serde(rename = "player.mute")]
    PlayerMute {
        #[serde(default)]
        mute: Option<bool>,
    },
    /// Stats for nerds: a panel over the viewer of what its player does
    /// (the picture, how it was made, its decoder, pictures kept, the sound,
    /// the renderer).
    /// Without `show`, toggles. `player.state` has the same as `stats`.
    #[serde(rename = "player.stats")]
    PlayerStats {
        #[serde(default)]
        show: Option<bool>,
    },
    /// Audio scrubbing (decision D42): frame steps and moves of a paused
    /// playhead play the sound of the frame arrived at. On by default; not
    /// saved with the project. Without `on`, toggles (Shift+S).
    #[serde(rename = "player.audio_scrubbing")]
    PlayerAudioScrubbing {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Playback post-roll: play past the end of the last clip in the timeline
    /// for `editing.post_roll_secs` of black and silence. Off by default; not
    /// saved with the project. Without `on`, toggles.
    #[serde(rename = "player.post_roll")]
    PlayerPostRoll {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Loop playback (decision D51): play that reaches the end goes on from
    /// the start, and with both In and Out set, play that reaches the Out
    /// goes on from the In; backward, the other way round. Off by default;
    /// not saved with the project. Without `on`, toggles (Ctrl+/).
    #[serde(rename = "player.loop")]
    PlayerLoop {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Hold play of the timeline from `from` to `to` (frames, `to` is the
    /// first frame after). Play that starts inside stops at the ends, or
    /// with `loop` on goes on from the other end. With `ping_pong` on too,
    /// it turns back at the ends. Play forward from the last frame starts
    /// at `from`, and play backward from `from` starts at the last frame.
    /// The effects page holds play to its clip. Without `from` and `to`,
    /// play is not held. Answers what `player.state` does.
    #[serde(rename = "player.bounds")]
    PlayerBounds {
        #[serde(default)]
        from: Option<i64>,
        #[serde(default)]
        to: Option<i64>,
        #[serde(default, rename = "loop")]
        looping: bool,
        #[serde(default)]
        ping_pong: bool,
    },
    /// Fast Review (decision D97): Play and Space run a long clip faster than
    /// a short one. A clip of 10 seconds or less plays at 1×. A longer clip
    /// plays at its seconds divided by 10, at most 8×. J and L keep their
    /// shuttle speeds. Off by default. Not saved. Without `on`, toggles.
    #[serde(rename = "player.fast_review")]
    PlayerFastReview {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Save a PNG of the viewer (the frame as shown) or of the whole window.
    #[serde(rename = "gui.screenshot")]
    GuiScreenshot {
        out: PathBuf,
        #[serde(default)]
        target: ScreenshotTarget,
    },
    /// The GUI's command log: recent requests from every client, oldest first.
    #[serde(rename = "gui.log")]
    GuiLog {
        /// Only entries after this sequence number.
        #[serde(default)]
        since: Option<u64>,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Change the window: inner `size` and outer `position` in logical pixels
    /// (`[w, h]`, `[x, y]`; Wayland can't place a window), minimize (Wayland
    /// can't un-minimize), maximize, fullscreen.
    #[serde(rename = "gui.window")]
    GuiWindow(GuiWindow),
    /// Close the GUI.
    #[serde(rename = "gui.quit")]
    GuiQuit {},
    /// Open a window for the person at the GUI: `quick_export`, `jobs`,
    /// `mixer`, `preferences`, `history` (the undo history),
    /// `help` (the keyboard shortcuts, and what each upscaler and Retime
    /// Process does), `transcription` (the words of the
    /// source clip or the timeline), `metadata` (the strip at the top of the
    /// Media tab), `clip_info` (the media selected in the pool),
    /// `media` (`gui.close` hides the pool, and the viewer takes its room),
    /// `transitions`, `titles`, `inspector` or `keyframes` (tabs in the Media
    /// tab's place), or the
    /// viewer's `transform`, `crop` or `dynamic_zoom` handles on the selected
    /// clip (the topmost clip at the playhead when none is selected), the
    /// viewer's `color_tool` (the switch, Auto Color and Reset of the Auto
    /// Color tool of node 1), the viewer's `effects_overlay` (a handle on
    /// the point of the effect that the Inspector picked), the viewer's
    /// `smart_reframe` box (the `reference` that Reframe sends), `tools`,
    /// the viewer's row of Transform, Crop, Dynamic Zoom, Color, Effects
    /// Overlay, Smart Reframe and their buttons, `title_text` (the text of
    /// the selected title, or of the topmost title at the playhead, to edit
    /// in place in the viewer), `text_plus_text` (the text of a `text_plus`
    /// node, to edit in place in the viewer of the effects page),
    /// `select_tool` (a tool to add on the effects page), `equalizer` (the
    /// Equalizer window of `track`), `dynamics` (the Dynamics window of
    /// `track`), `pan` (the Pan window of `track`, or of a bus that outputs
    /// to another bus, as `B2`), or `meters` (the meter
    /// panel of the `audio` page). On the `audio` page, `mixer`, `meters`,
    /// `media` and `inspector` are the panels of that page. Answers what
    /// `gui.state` does.
    #[serde(rename = "gui.show")]
    GuiShow(GuiShow),
    /// Close a window `gui.show` opens. Answers what `gui.state` does.
    #[serde(rename = "gui.close")]
    GuiClose { panel: GuiPanel },
    /// Toggle On/Off of View > Viewer Overlay, as the `viewer_overlay` key
    /// does. `on: false` hides the handles of the viewer's tool and keeps
    /// the tool: its button dims, and `gui.state` gives it as
    /// `hidden_overlay`. `on: true` shows the handles again. Left out, it
    /// hides them or shows them. Answers what `gui.state` does.
    #[serde(rename = "gui.viewer_overlay")]
    GuiViewerOverlay {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Show a page of the window: `cut`; `effects`, the node editor of
    /// the composition of the topmost clip at the playhead; `color`, the
    /// primary correction of that clip or of the timeline; `audio`, the
    /// audio tracks as tall rows with their meters and the Mixer; or
    /// `export`, the render settings and the render queue. Answers what
    /// `gui.state` does.
    #[serde(rename = "gui.page")]
    GuiPage(GuiPage),
    /// Select nodes in the node editor of the effects page, by name. The
    /// last one is the active node. An empty list selects none. Answers
    /// what `gui.state` does.
    #[serde(rename = "gui.nodes")]
    GuiNodes(GuiNodes),
    /// The node editor of the shown page. Each value left out stays.
    /// Answers what `gui.state` does.
    #[serde(rename = "gui.node_view")]
    GuiNodeView {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<NodeZoom>,
        /// The nodes of the color page as a list, from the last node at the
        /// top to node 1 at the bottom.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        list: Option<bool>,
        /// The node editor of the color page in the place of the viewer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wide: Option<bool>,
    },
    /// The Gallery of the Color page. `album` shows that album (`a1` or
    /// `p1`), `albums` shows or hides the list of albums, `memories` shows
    /// or hides the memories, `album_sort` and `album_sort_order` sort the
    /// Albums list, and `preview_memory` toggles Preview Memory. Each value
    /// left out stays. Answers what `gui.state` does.
    #[serde(rename = "gui.gallery")]
    GuiGallery(GuiGallery),
    /// The Gallery Image Wipe of the Color viewer. Each value left out
    /// stays. Answers what `gui.state` does.
    #[serde(rename = "gui.wipe")]
    GuiWipe(GuiWipe),
    /// Split Screen comparison of the Color viewer. Each value left out
    /// stays. Answers what `gui.state` does.
    #[serde(rename = "gui.split_screen")]
    GuiSplitScreen {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<vidcut_project::model::SplitScreenMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<bool>,
    },
    /// The two viewers of the effects page. `left` and `right` name the
    /// node that each viewer shows. An empty name empties the viewer.
    /// `shown` shows the two viewers or only one. Each value left out
    /// stays. Answers what `gui.state` does.
    #[serde(rename = "gui.viewers")]
    GuiViewers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        left: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        right: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shown: Option<Viewers>,
    },
    /// Select nodes in the node editor of the color page, by number. The
    /// palette then shows the last one, or `current`. An empty list with no
    /// `current` selects none. Answers what `gui.state` does.
    #[serde(rename = "gui.grade_nodes")]
    GuiGradeNodes {
        /// Left out, the list is empty.
        #[serde(default)]
        nodes: Vec<u32>,
        /// The current node, when it is not one of `nodes`. The palette
        /// shows it, and a delete of the selected nodes keeps it. With an
        /// empty `nodes`, it is the one selected node.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<u32>,
    },
    /// The playhead of the effects page. It moves over the whole source of
    /// the clip: the head before its In and the tail after its Out too.
    /// `at` moves it, in frames from the In (negative: in the head).
    /// `fast` marks a scrub: it is left out of the command log. `speed`
    /// plays it (negative: backward, 0 stops). Play forward from the tail
    /// starts at the In, and play backward from the head starts at the Out.
    /// Play in the head and the tail has no sound. Inside the clip, play
    /// follows the Loop of its composition (`comp.loop`). Answers what
    /// `gui.state` does.
    #[serde(rename = "gui.page_time")]
    GuiPageTime {
        #[serde(default)]
        at: Option<i64>,
        #[serde(default)]
        fast: bool,
        #[serde(default)]
        speed: Option<f64>,
    },
    /// The display options of the Keyframes tab and the keyframe tray.
    /// `tab_filter` and `tray_filter` choose which parameter tracks show.
    /// `params` sets the parameters shown when a filter is `selected`.
    /// `ruler` sets the time ruler unit of the Keyframes tab (`seconds` or
    /// `frames`). `legacy_speed_mode` switches the Retime Speed curve between
    /// eased ramps (false) and flat stepped sections (true). `reset` restores
    /// the Keyframe UI options to their defaults.
    /// Each value left out stays. Answers what `gui.state` does.
    #[serde(rename = "gui.keyframes")]
    GuiKeyframes(GuiKeyframes),
    /// What only the GUI keeps: the page, the clip of the effects page, its
    /// nodes selected, its viewers and its playhead (`time`, in frames from
    /// the In), the
    /// grade of the color page, its node stack `layer` and its nodes
    /// selected (`grade_nodes`), the edit points selected, the target track, the timeline's zoom and
    /// Timeline Options, the windows open, the viewer tool that
    /// `gui.viewer_overlay` hid (`hidden_overlay`), and the selected `jobs`
    /// of the render queue with `job_details`.
    #[serde(rename = "gui.state")]
    GuiState {},
    /// What an edit takes from the source. The two icons at the left of the edit buttons.
    /// `video_only` drops the sound. `audio_only` drops the picture.
    /// The two cannot both be on. Setting one on turns the other off.
    /// A field left out stays as it is.
    /// The choice lasts for this session. It is not in the project.
    #[serde(rename = "gui.only")]
    GuiOnly {
        #[serde(default)]
        video_only: Option<bool>,
        #[serde(default)]
        audio_only: Option<bool>,
    },
    /// The source controls at the left of the track headers. Each edit
    /// gives them as its `source_tracks`. A field left out stays as it is.
    /// The choice lasts for this session. It is not in the project.
    #[serde(rename = "gui.source_tracks")]
    GuiSourceTracks {
        /// The tracks of the source that put nothing on the timeline, as
        /// `["V1", "A2"]`.
        #[serde(default)]
        off: Option<BTreeSet<String>>,
        /// A sound track of the source on the row of another sound track of
        /// the source, as `{"A1": "A2", "A2": "A1"}`. The tracks that it
        /// names change places among their rows. An empty map puts each one
        /// on its own row.
        #[serde(default)]
        rows: Option<BTreeMap<String, String>>,
    },
    /// The automation rows of the timeline of the `audio` page: the
    /// control that the row of each audio track or VCA shows while the
    /// Automation button is on, and the Pencil. Answers what `gui.state` does.
    #[serde(rename = "gui.automation")]
    GuiAutomation {
        /// The control that the row of each audio track (`A1`) or VCA (`VCA1`)
        /// shows, as `{"A1": "fader", "VCA1": "fader"}`. `none` shows the
        /// clips only. A track left out keeps its control.
        #[serde(default, skip_serializing_if = "AutomationRows::is_empty")]
        tracks: AutomationRows,
        /// The Pencil: on, a drag on a row draws points. Left out, it
        /// keeps its state.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pencil: Option<bool>,
    },
    /// Mixer display options kept between runs (the VCA row toggle). Answers
    /// what `gui.state` does.
    #[serde(rename = "gui.mixer")]
    GuiMixer {
        /// Show the VCA row on Mixer strips. Left out, it keeps its state.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vca: Option<bool>,
    },
    /// Elastic View: the one clip that shows its Elastic Wave controls on
    /// the timeline of the `audio` page, as a pick of a mode or the close
    /// button gives. Without `clip`, no clip shows them. It lasts until the
    /// timeline changes. Answers what `gui.state` does.
    #[serde(rename = "gui.elastic_view")]
    GuiElasticView {
        #[serde(default)]
        clip: Option<ClipRef>,
    },
    /// The target track, as a click on a track header's name picks it:
    /// edit functions put clips there (spec D3). Answers what `gui.state`
    /// does.
    #[serde(rename = "gui.target")]
    GuiTarget { track: TrackRef },
    /// The timeline's zoom, Timeline Options and Exclusive Solo, kept
    /// between runs. Answers what `gui.state` does.
    #[serde(rename = "gui.timeline")]
    GuiTimeline {
        #[serde(flatten)]
        options: TimelineOptions,
        /// Heights of single tracks of the open timeline on the Edit page, 22
        /// to 300 points, by track id.
        #[serde(default)]
        track_heights: std::collections::BTreeMap<TrackRef, f32>,
    },
    /// Manage stacked timeline panes, tabs and the read-only Source Timeline
    /// pane on the Edit page. Answers what `gui.state` does.
    #[serde(rename = "gui.stacked_timelines")]
    GuiStackedTimelines(GuiStackedTimelines),
    /// How many seconds the Audio Track mode of the Source Viewer shows
    /// around the playhead: 0.5, 1, 2, 5, 10, 30 or 60. Answers what
    /// `gui.state` does.
    #[serde(rename = "gui.audio_zoom")]
    GuiAudioZoom { seconds: f64 },
    /// The Offline Reference Clip comparison overlay of the Edit page
    /// Timeline Viewer. Each value left out stays. Answers what `gui.state`
    /// does.
    #[serde(rename = "gui.offline_ref")]
    GuiOfflineRef {
        /// Comparison mode: `off`, `wipe`, `mix` or `difference`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compare: Option<OfflineCompare>,
        /// Wipe split or mix blend position, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<f64>,
        /// Swap the timeline and offline reference sides in `wipe` or `mix`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invert: Option<bool>,
    },
    /// The layout of the `edit` page, as the Workspace menu sets it.
    /// `dual_screen` shows the page on two screens: the viewers, the
    /// Inspector and the timeline on the first, and the Media Pool, the
    /// Effects Library, the Index and the Mixer on the second.
    /// `full_screen_timeline` needs `dual_screen`. It gives the first screen
    /// to the timeline and the Inspector, and moves the viewers to the
    /// second screen. A monitor more than twice as wide as it is high shows
    /// the two screens side by side. On other monitors the second screen is
    /// a window. Each value left out stays. Answers what `gui.state` does.
    #[serde(rename = "gui.workspace")]
    GuiWorkspace {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dual_screen: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        full_screen_timeline: Option<bool>,
        /// The name of the monitor for the first screen, as Workspace >
        /// Primary Display lists it. The window goes to that monitor. When
        /// the second screen is on it, the two windows swap places. Not with
        /// `full_screen_timeline`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        primary_display: Option<String>,
    },
    /// Lock or unlock the workspace layout dividers; toggles when omitted.
    #[serde(rename = "gui.layout.lock")]
    GuiLayoutLock {
        #[serde(default)]
        locked: Option<bool>,
    },
    /// List saved workspace layout presets and the current lock/active state.
    #[serde(rename = "gui.layout.list")]
    GuiLayoutList {},
    /// Save the current workspace layout as a named preset.
    #[serde(rename = "gui.layout.save")]
    GuiLayoutSave {
        name: String,
        #[serde(default)]
        overwrite: bool,
    },
    /// Load a named workspace layout preset.
    #[serde(rename = "gui.layout.load")]
    GuiLayoutLoad { name: String },
    /// Delete a named workspace layout preset.
    #[serde(rename = "gui.layout.delete")]
    GuiLayoutDelete { name: String },
    /// Reset workspace panels and splitters to their default arrangement.
    #[serde(rename = "gui.layout.reset")]
    GuiLayoutReset {},
    /// Pin or unpin the Inspector to a clip; toggles the active selection
    /// when `pinned` is omitted.
    #[serde(rename = "gui.inspector.pin")]
    GuiInspectorPin {
        #[serde(default)]
        clip: Option<ClipRef>,
        #[serde(default)]
        pinned: Option<bool>,
    },
    /// The Trim Editor (spec §8.6): the viewer shows the outgoing clip's
    /// last frame beside the incoming clip's first, over their filmstrips,
    /// while the player is stopped. On the Cut page it shows while an edit
    /// is selected. On the Edit page it shows after this request or a
    /// double-click on an edit, until no edit is selected. This
    /// selects the edit of `track` (default V1) nearest `at`, as a click on
    /// it does, or, without `at`, keeps the selected edit (else the one
    /// nearest the playhead). `transition` shows that edit's dissolve
    /// between the filmstrips, as a click on the dissolve does. `by` then
    /// trims the edit as the editor's buttons do: its Out, its In or both,
    /// a roll (`side`). `close` deselects the edit, closing the editor.
    /// `player.state` says what the two-up shows (`two_up`).
    #[serde(rename = "gui.trim_editor")]
    GuiTrimEditor(GuiTrimEditor),
    /// Dynamic Trim (W, spec D32). `on` turns it on, on the selected edit
    /// or clips (else the edit nearest the playhead), and moves the
    /// playhead there; off applies what it trimmed and deselects the edit.
    /// `side` is what it trims of an edit, and `mode` what it does with
    /// selected clips. `run` trims at that speed, as L and J do (negative
    /// backward, up to 64×), playing with sound what the trim changes under
    /// the playhead, and `0` stops and applies, as K does; forward slides
    /// clips right and slips their content right, to earlier frames.
    /// `step` trims that many frames and applies, as K held with a tap of L
    /// or J does. `player.state` says what the two-up shows (`two_up`).
    #[serde(rename = "gui.dynamic_trim")]
    GuiDynamicTrim(GuiDynamicTrim),
    /// The tool of the Edit page's timeline (A, T, B): what a drag or a
    /// click on a clip does there. Answers what `gui.state` does.
    #[serde(rename = "gui.edit_tool")]
    GuiEditTool { tool: EditTool },
}

impl Area for WindowCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::FrameRender(_) => "frame.render",
            Self::FrameScope(_) => "frame.scope",
            Self::ViewerSet(_) => "viewer.set",
            Self::ViewerMarksSet(_) => "viewer.marks.set",
            Self::ViewerMarksClear {} => "viewer.marks.clear",
            Self::ViewerGuides(_) => "viewer.guides",
            Self::ViewerScopes(_) => "viewer.scopes",
            Self::ViewerFrame { .. } => "viewer.frame",
            Self::ViewerLoad(_) => "viewer.load",
            Self::ViewerMatchFrame { .. } => "viewer.match_frame",
            Self::ViewerSwap {} => "viewer.swap",
            Self::PlayerPlay { .. } => "player.play",
            Self::PlayerPause { .. } => "player.pause",
            Self::PlayerToggle { .. } => "player.toggle",
            Self::PlayerSeek { .. } => "player.seek",
            Self::PlayerStep(_) => "player.step",
            Self::PlayerState {} => "player.state",
            Self::PlayerMute { .. } => "player.mute",
            Self::PlayerStats { .. } => "player.stats",
            Self::PlayerAudioScrubbing { .. } => "player.audio_scrubbing",
            Self::PlayerPostRoll { .. } => "player.post_roll",
            Self::PlayerLoop { .. } => "player.loop",
            Self::PlayerBounds { .. } => "player.bounds",
            Self::PlayerFastReview { .. } => "player.fast_review",
            Self::GuiScreenshot { .. } => "gui.screenshot",
            Self::GuiLog { .. } => "gui.log",
            Self::GuiWindow(_) => "gui.window",
            Self::GuiQuit {} => "gui.quit",
            Self::GuiShow(_) => "gui.show",
            Self::GuiClose { .. } => "gui.close",
            Self::GuiViewerOverlay { .. } => "gui.viewer_overlay",
            Self::GuiPage(_) => "gui.page",
            Self::GuiNodes(_) => "gui.nodes",
            Self::GuiNodeView { .. } => "gui.node_view",
            Self::GuiGallery(_) => "gui.gallery",
            Self::GuiWipe(_) => "gui.wipe",
            Self::GuiSplitScreen { .. } => "gui.split_screen",
            Self::GuiViewers { .. } => "gui.viewers",
            Self::GuiGradeNodes { .. } => "gui.grade_nodes",
            Self::GuiPageTime { .. } => "gui.page_time",
            Self::GuiKeyframes(_) => "gui.keyframes",
            Self::GuiState {} => "gui.state",
            Self::GuiOnly { .. } => "gui.only",
            Self::GuiSourceTracks { .. } => "gui.source_tracks",
            Self::GuiAutomation { .. } => "gui.automation",
            Self::GuiMixer { .. } => "gui.mixer",
            Self::GuiElasticView { .. } => "gui.elastic_view",
            Self::GuiTarget { .. } => "gui.target",
            Self::GuiTimeline { .. } => "gui.timeline",
            Self::GuiStackedTimelines(_) => "gui.stacked_timelines",
            Self::GuiAudioZoom { .. } => "gui.audio_zoom",
            Self::GuiOfflineRef { .. } => "gui.offline_ref",
            Self::GuiWorkspace { .. } => "gui.workspace",
            Self::GuiLayoutLock { .. } => "gui.layout.lock",
            Self::GuiLayoutList {} => "gui.layout.list",
            Self::GuiLayoutSave { .. } => "gui.layout.save",
            Self::GuiLayoutLoad { .. } => "gui.layout.load",
            Self::GuiLayoutDelete { .. } => "gui.layout.delete",
            Self::GuiLayoutReset {} => "gui.layout.reset",
            Self::GuiInspectorPin { .. } => "gui.inspector.pin",
            Self::GuiTrimEditor(_) => "gui.trim_editor",
            Self::GuiDynamicTrim(_) => "gui.dynamic_trim",
            Self::GuiEditTool { .. } => "gui.edit_tool",
        }
    }

    fn is_live(&self) -> bool {
        matches!(
            self,
            Self::ViewerSet(_)
                | Self::ViewerMarksSet(_)
                | Self::ViewerMarksClear {}
                | Self::ViewerFrame { .. }
                | Self::ViewerLoad(_)
                | Self::ViewerMatchFrame { .. }
                | Self::ViewerSwap {}
                | Self::PlayerPlay { .. }
                | Self::PlayerPause { .. }
                | Self::PlayerToggle { .. }
                | Self::PlayerSeek { .. }
                | Self::PlayerStep(_)
                | Self::PlayerState {}
                | Self::PlayerMute { .. }
                | Self::PlayerStats { .. }
                | Self::PlayerAudioScrubbing { .. }
                | Self::PlayerPostRoll { .. }
                | Self::PlayerLoop { .. }
                | Self::PlayerBounds { .. }
                | Self::PlayerFastReview { .. }
                | Self::GuiScreenshot { .. }
                | Self::GuiLog { .. }
                | Self::GuiWindow(_)
                | Self::GuiQuit {}
                | Self::GuiShow(_)
                | Self::GuiClose { .. }
                | Self::GuiViewerOverlay { .. }
                | Self::GuiPage(_)
                | Self::GuiNodes(_)
                | Self::GuiGradeNodes { .. }
                | Self::GuiNodeView { .. }
                | Self::GuiGallery(_)
                | Self::GuiWipe(_)
                | Self::GuiSplitScreen { .. }
                | Self::GuiViewers { .. }
                | Self::GuiPageTime { .. }
                | Self::GuiKeyframes(_)
                | Self::GuiState {}
                | Self::GuiOnly { .. }
                | Self::GuiAutomation { .. }
                | Self::GuiMixer { .. }
                | Self::GuiElasticView { .. }
                | Self::GuiSourceTracks { .. }
                | Self::GuiTarget { .. }
                | Self::GuiTimeline { .. }
                | Self::GuiStackedTimelines(_)
                | Self::GuiAudioZoom { .. }
                | Self::GuiOfflineRef { .. }
                | Self::GuiWorkspace { .. }
                | Self::GuiLayoutLock { .. }
                | Self::GuiLayoutList {}
                | Self::GuiLayoutSave { .. }
                | Self::GuiLayoutLoad { .. }
                | Self::GuiLayoutDelete { .. }
                | Self::GuiLayoutReset {}
                | Self::GuiInspectorPin { .. }
                | Self::GuiTrimEditor(_)
                | Self::GuiDynamicTrim(_)
                | Self::GuiEditTool { .. }
        )
    }

    fn is_projectless(&self) -> bool {
        matches!(self, Self::ViewerGuides(_) | Self::ViewerScopes(_))
    }

    fn reads(&self) -> bool {
        matches!(
            self,
            Self::FrameRender(_)
                | Self::FrameScope(_)
                | Self::ViewerGuides(_)
                | Self::ViewerScopes(_)
        )
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::FrameRender(p) => vec![&mut p.out],
            Self::FrameScope(p) => vec![&mut p.out],
            Self::GuiScreenshot { out, .. } => vec![out],
            _ => Vec::new(),
        }
    }

    fn clip_ids(&self, out: &mut Vec<ClipId>) {
        match self {
            Self::ViewerLoad(p) => {
                if let Some(clip) = &p.clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::GuiShow(p) => {
                if let Some(clip) = &p.clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::ViewerMatchFrame {
                clip: Some(clip), ..
            }
            | Self::GuiElasticView { clip: Some(clip) }
            | Self::GuiInspectorPin {
                clip: Some(clip), ..
            } => push_clip_ref(clip, out),
            _ => {}
        }
    }

    fn defers_timeline_refresh(&self) -> bool {
        matches!(self, Self::PlayerSeek { .. } | Self::PlayerStep { .. })
    }

    fn watches_cancel(&self) -> bool {
        matches!(self, Self::FrameRender(_) | Self::FrameScope(_))
    }

    fn is_quiet_log(&self, is_gui_origin: bool, _dry_run: bool) -> bool {
        matches!(
            self,
            Self::PlayerState {}
                | Self::GuiLog { .. }
                | Self::GuiState {}
                | Self::PlayerPlay { smooth: true, .. }
                | Self::PlayerSeek { fast: true, .. }
                | Self::GuiPageTime { fast: true, .. }
        ) || (is_gui_origin && matches!(self, Self::PlayerBounds { .. }))
    }

    fn bind_playhead(&mut self, context: &TimeContext) {
        let at = match self {
            Self::FrameRender(FrameRender {
                at,
                media: None,
                generator: None,
                ..
            })
            | Self::FrameScope(FrameScope { at, .. }) => Some(at),
            _ => None,
        };
        if let Some(at) = at
            && let Some(playhead) = context.playhead
            && matches!(
                at,
                TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
            )
            && let Ok(f) = context.resolve_from(at, playhead)
        {
            *at = TimeSpec::Frames(f);
        }
    }
}
