use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How the viewer's timecode field counts (decision D91).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimecodeDisplay {
    #[default]
    Auto,
    SourceTimecode,
    SourceFrame,
    RecordTimecode,
    RecordFrame,
    Timer1,
    Timer2,
}

/// What the single viewer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewerMode {
    #[serde(alias = "source", alias = "clip")]
    SourceClip,
    #[serde(alias = "tape")]
    SourceTape,
    #[serde(alias = "multi")]
    MultiSource,
    Timeline,
}

impl ViewerMode {
    pub fn is_source(self) -> bool {
        self != Self::Timeline
    }
}

/// How much of the window the viewer fills.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewerFrame {
    #[default]
    Page,
    Enhanced,
    FullScreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewerFrameKey {
    FullScreen,
    Enhanced,
    Escape,
}

pub fn viewer_frame_after(frame: ViewerFrame, key: ViewerFrameKey) -> ViewerFrame {
    match key {
        ViewerFrameKey::Escape => ViewerFrame::Page,
        ViewerFrameKey::FullScreen => match frame {
            ViewerFrame::FullScreen => ViewerFrame::Page,
            ViewerFrame::Page | ViewerFrame::Enhanced => ViewerFrame::FullScreen,
        },
        ViewerFrameKey::Enhanced => match frame {
            ViewerFrame::Enhanced => ViewerFrame::Page,
            ViewerFrame::Page | ViewerFrame::FullScreen => ViewerFrame::Enhanced,
        },
    }
}

/// How a video clip of the timeline shows its pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipView {
    /// A row of its frames along its length.
    #[default]
    Filmstrip,
    /// Its color, with its first frame at its start and its last frame at
    /// its end. A short clip shows only its first frame.
    Thumbnail,
    /// Horizontal strip of representative per-frame colors sampled across the clip.
    ColorStrip,
    /// Only its color.
    None,
}

/// How the horizontal scroll bar under the Edit page timeline displays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScrollbarMode {
    /// A compact horizontal scroll bar with a thumb for the visible range
    /// and a mark when the playhead is out of view.
    #[default]
    Standard,
    /// A taller scroll bar showing clip color blocks and the first frame of
    /// each video clip across the whole timeline.
    Thumbnail,
    /// A taller scroll bar showing a continuous filmstrip of video frames
    /// across the whole timeline.
    Filmstrip,
}

impl ScrollbarMode {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Thumbnail, Self::Filmstrip];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Thumbnail => "Thumbnail",
            Self::Filmstrip => "Filmstrip",
        }
    }
}

/// How audio waveforms render frequency content across timeline clips and
/// viewers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaveformStyle {
    /// Layered three-band waveform (bass, mid, treble) using the theme's
    /// spectral band colors.
    #[default]
    Spectral,
    /// Layered three-band waveform (bass, mid, treble) using neutral tonal
    /// luminance shades.
    Tonal,
    /// Single-color amplitude waveform.
    Classic,
}

impl WaveformStyle {
    pub const ALL: [Self; 3] = [Self::Spectral, Self::Tonal, Self::Classic];

    pub fn label(self) -> &'static str {
        match self {
            Self::Spectral => "Spectral (3-Band)",
            Self::Tonal => "Tonal (3-Band)",
            Self::Classic => "Classic",
        }
    }
}

/// How the Timeline Viewer compares the timeline with its linked offline
/// reference clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OfflineCompare {
    /// No offline reference comparison overlay on the Timeline Viewer.
    #[default]
    Off,
    /// A horizontal split wipe between the timeline and the offline
    /// reference clip.
    Wipe,
    /// A blend between the timeline and the offline reference clip.
    Mix,
    /// The pixel difference between the timeline and the offline reference
    /// clip.
    Difference,
}

impl OfflineCompare {
    pub const ALL: [Self; 4] = [Self::Off, Self::Wipe, Self::Mix, Self::Difference];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Wipe => "Wipe",
            Self::Mix => "Mix",
            Self::Difference => "Difference",
        }
    }
}

/// The color of the clear parts in the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewerBackground {
    /// Solid black.
    #[default]
    Black,
    /// A grey checkerboard.
    Checkerboard,
    /// Mid-grey.
    Grey,
    /// Bright red.
    AlertRed,
}

/// A page of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    /// The timeline, the viewer and the Media tab.
    #[default]
    Cut,
    /// The Media tab, a Source Viewer and a Timeline Viewer, the
    /// Inspector, and one tall timeline with full track headers and the
    /// keyframe tray.
    Edit,
    /// The node editor of a clip's composition, its viewer and its
    /// Inspector.
    Effects,
    /// The primary correction of the clip at the playhead or of the
    /// timeline, its viewer and the timeline.
    Color,
    /// The render settings, the viewer and the timeline with the range to
    /// render, and the render queue.
    Export,
    /// The audio tracks as tall rows, with a header for each track, the
    /// meters and the viewer at the top, and the Mixer at the right.
    Audio,
}

/// A zoom of a node editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeZoom {
    /// One step larger.
    In,
    /// One step smaller.
    Out,
    /// All the nodes in view, as large as they fit.
    Fit,
    /// The usual size.
    Original,
}

/// The viewers that the effects page shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Viewers {
    /// The two viewers, side by side.
    #[default]
    Both,
    /// Only the left viewer.
    Left,
    /// Only the right viewer.
    Right,
}

/// The unit of the time ruler in the Keyframes tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimeRulerUnit {
    /// Timecode (`HH:MM:SS:FF`).
    #[default]
    Seconds,
    /// Frame numbers.
    Frames,
}

/// A window `gui.show` opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GuiPanel {
    /// Quick Export.
    #[serde(alias = "quick-export")]
    QuickExport,
    /// Export jobs with their progress.
    Jobs,
    /// The Mixer: track faders, mute, solo and meters.
    Mixer,
    /// The Bus Format window: the buses of the open timeline. Each change
    /// in it applies at once.
    BusFormat,
    /// The Bus Assign window: routes audio tracks and buses to bus outputs
    /// and sends.
    BusAssign,
    /// The VCA Assign window: assigns audio tracks, buses and VCAs to VCA
    /// groups (`VCA1` to `VCA128`).
    VcaAssign,
    /// Application preferences.
    Preferences,
    /// Keyboard Customization: the keys of each action.
    KeyboardCustomization,
    /// The keyboard shortcuts.
    Help,
    /// The undo history.
    History,
    /// The Transcription window: the words of the source clip or the
    /// timeline, from their media's transcripts.
    Transcription,
    /// Known Voices: saved voice signatures recognized across projects.
    Voices,
    /// The metadata strip at the top of the Media tab: the selected
    /// media's format at a glance.
    Metadata,
    /// Clip Info: all that is known of the media selected in the pool, its
    /// file read again (`media.details`).
    ClipInfo,
    /// Manage Render Cache: the render cache of each project that vidcut
    /// opened on this computer (`cache.list`), to clear (`cache.clear`).
    ManageRenderCache,
    /// Media Storage browser: folders and files on disk, such as rendered
    /// outputs revealed from the render queue.
    MediaStorage,
    /// The Media tab. `gui.close` hides the pool, and the viewer takes
    /// its room.
    Media,
    /// The Sync Bin tab, in the Media tab's place: a row for each camera of
    /// the bin, and a grid of the cameras in the viewer.
    SyncBin,
    /// The Sync Clips window: lines up the files of the current bin by hand
    /// or by Auto Sync, and saves them as a synced group.
    SyncClips,
    /// The Transitions tab, in the Media tab's place: the transitions to
    /// drag onto an edit.
    Transitions,
    /// The Audio Transitions bin of the Edit page's Effects Library: the
    /// cross fades to drag onto an audio edit.
    AudioTransitions,
    /// The Titles tab, in the Media tab's place: the kinds of title to
    /// drag onto the timeline.
    Titles,
    /// The Effects tab, in the Media tab's place: the effects to drag
    /// onto a clip.
    Effects,
    /// The Generators page of the Effects tab: the generators to drag onto
    /// the timeline.
    Generators,
    /// The Inspector tab, in the Media tab's place: the transform, crop
    /// and Dynamic Zoom of the selected clips, as numbers to type or drag.
    Inspector,
    /// The Keyframes tab: the keyed values of the first selected clip. On
    /// the Edit page it is a panel of its own at the left of the viewers.
    /// On the other pages it takes the Media tab's place.
    Keyframes,
    /// The keyframe tray under the timeline's tracks: the keyed values of
    /// the selected clips, on the timeline's time.
    KeyframeTray,
    /// The Keyframes tab in a window of its own, on the Edit page. Closing
    /// it puts the tab back in its panel.
    KeyframeWindow,
    /// The viewer's Transform handles on the selected clip: move, zoom,
    /// stretch and turn its picture.
    Transform,
    /// The viewer's Crop handles on the selected clip, one on each side.
    Crop,
    /// The viewer's Dynamic Zoom boxes on the selected clip: the start box
    /// and the end box.
    DynamicZoom,
    /// The viewer's Speed tool on the selected clip: Add Speed Point, the
    /// speed keyframe buttons, Speed as a multiplier, Duration and Reset.
    SpeedTool,
    /// The viewer's Color tool on the selected clip: the switch, Auto Color
    /// and Reset of the Auto Color tool of node 1.
    ColorTool,
    /// The viewer's Smart Reframe box: the box on the frame that Reframe
    /// sends as the `reference` of `picture.reframe`.
    SmartReframe,
    /// The viewer's effect handle: a handle on the point of the effect that
    /// the Inspector picked, when it is on and has one. The clip is the one
    /// selected clip, or the topmost clip at the playhead when none is
    /// selected. A drag on the handle sends `effects.set` with that point.
    EffectsOverlay,
    /// The viewer's Tools row: Transform, Crop, Dynamic Zoom, Color, Effects
    /// Overlay and Smart Reframe, the flips, Swap, the ease, Auto Color and
    /// Reset.
    Tools,
    /// The text of a title, to edit in place in the viewer, with a caret at
    /// its end: the first selected title at the playhead, else the topmost
    /// title there. The Title section of the Inspector opens with it.
    /// Typing changes the title as `titles.set` with `text` does, and
    /// `gui.close` puts the change in.
    TitleText,
    /// The text of a `text_plus` node, to edit in place in the viewer of the
    /// effects page, with a caret at its end: the `text_plus` node that the
    /// viewer shows the controls of last. Typing changes the node as
    /// `comp.set` with `text` does, and `gui.close` puts the change in.
    TextPlusText,
    /// The Select Tool window of the effects page: it finds a tool by its
    /// name or its kind, and adds it as a click in the Effects Library does.
    SelectTool,
    /// The Effects Search window: it finds an effect by its name or its group,
    /// and adds it to the first selected clip with a picture.
    EffectsSearch,
    /// The Equalizer window of a track with sound: the switch, the Type,
    /// the curve and the bands of its equalizer.
    Equalizer,
    /// The Dynamics window of an audio track (`A1`) or bus (`B1`): the switch,
    /// presets, Make Up gain, meters, and modules.
    Dynamics,
    /// The Path Settings window of an audio track (`A1`): input Trim gain,
    /// Polarity invert, and the Insert bypass switch.
    PathSettings,
    /// The Bus Sends window of an audio track (`A1`) or bus (`B1`): Mute, Pre,
    /// Send Level and Pan for each send of the strip.
    BusSends,
    /// The Pan window of a track with sound: the switch and Left/Right of
    /// its pan. That of a bus that outputs to another bus has Left/Right
    /// only.
    Pan,
    /// The Dialogue Leveler window of a track with sound: the switch,
    /// Mode, the three processes and Output Gain.
    DialogueLeveler,
    /// The window of an insert of an audio track (`A1`) or bus (`B1`): the
    /// controls of its effect.
    Insert,
    /// The window of an audio plugin on a clip: its switch, reset,
    /// parameters and native plugin window button.
    Plugin,
    /// The meter panel at the top of the Audio page: a meter for each audio
    /// track and for the mix, and the viewer.
    Meters,
    /// The Source Viewer of the Edit page, beside the Timeline Viewer.
    /// `gui.close` gives Single Viewer Mode: one viewer, which shows the
    /// source or the timeline, as Q or `viewer.set` picks.
    SourceViewer,
    /// The Effects Library of the Edit page, in the place of the Media
    /// Pool: a bin list, and the transitions, titles, generators and
    /// effects of the chosen bin. On the Edit page, `transitions`,
    /// `audio_transitions`, `titles`, `generators` and `effects` open it at
    /// their bin.
    EffectsLibrary,
    /// The Edit Index of the Edit page, in the place of the Media Pool: a
    /// row for each clip and transition of the timeline, as
    /// `timeline.index` gives them.
    EditIndex,
    /// The Tracks tab of the Index of the Edit page: a row for each track,
    /// with its name and its switches.
    TrackIndex,
    /// The Markers tab of the Index of the Edit page: a row for each marker
    /// of the timeline.
    MarkerIndex,
    /// The Audio Track mode of the Source Viewer of the Edit page: the
    /// waveform of each sound channel of the open clip, under a line of the
    /// whole clip. `gui.close` shows the picture again.
    AudioTrack,
    /// The Offline mode of the Source Viewer of the Edit page: shows the
    /// timeline's linked offline reference clip synced to the playhead, with
    /// offset and comparison controls. `gui.close` shows the source again.
    Offline,
    /// The universal command palette: fuzzy search for actions, settings, pages, and layouts.
    CommandPalette,
}

/// The rows that the Edit Index shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IndexFilter {
    /// Each clip and each transition.
    #[default]
    All,
    /// The clips and the transitions of the video tracks.
    Video,
    /// The clips and the transitions of the audio tracks.
    Audio,
    /// The clips whose media has a flag of this color. Left out: a flag of
    /// any color.
    Flags {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips with a marker of this color in the part of their media
    /// that they show. Left out: a marker of any color.
    Markers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips with this clip color. Left out: any clip color.
    ClipColors {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The two clips of each through edit: a cut that `edit.join` removes.
    ThroughEdits,
    /// The clips whose media is offline.
    Offline,
    /// The clips with a speed other than 100%, a speed ramp or a freeze
    /// frame.
    Speed,
    /// The clips with a composite mode other than Normal, or an opacity
    /// other than 100.
    Composite,
    /// The clips with a changed transform.
    Transform,
    /// The clips with effects on their picture.
    Filters,
    /// The stills, and the clips with a freeze frame.
    Stills,
    /// The compound clips.
    Compounds,
}

/// A column of the Edit Index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexColumn {
    /// `#`: the number of the event.
    Number,
    /// `V`: the track.
    Track,
    /// `C`: C for a clip, D for a transition.
    Kind,
    /// `Dur`: the frames of a transition.
    Frames,
    SourceIn,
    SourceOut,
    RecordDuration,
    RecordIn,
    RecordOut,
    Name,
    /// The first frame of the media of the clip.
    SourceStart,
    /// The end of the media of the clip.
    SourceEnd,
    /// The length of the media of the clip.
    SourceDuration,
    Codec,
    SourceFps,
    Resolution,
    /// The colors of the flags of the clip, then those of the markers in it.
    Color,
    /// The notes of the markers in the clip: those of its media, then
    /// those of the timeline.
    Notes,
    /// The keywords of the markers in the clip.
    MarkerKeywords,
}

impl IndexColumn {
    pub const ALL: [IndexColumn; 19] = [
        IndexColumn::Number,
        IndexColumn::Track,
        IndexColumn::Kind,
        IndexColumn::Frames,
        IndexColumn::SourceIn,
        IndexColumn::SourceOut,
        IndexColumn::RecordDuration,
        IndexColumn::RecordIn,
        IndexColumn::RecordOut,
        IndexColumn::Name,
        IndexColumn::SourceStart,
        IndexColumn::SourceEnd,
        IndexColumn::SourceDuration,
        IndexColumn::Codec,
        IndexColumn::SourceFps,
        IndexColumn::Resolution,
        IndexColumn::Color,
        IndexColumn::Notes,
        IndexColumn::MarkerKeywords,
    ];

    pub fn title(self) -> &'static str {
        match self {
            IndexColumn::Number => "#",
            IndexColumn::Track => "V",
            IndexColumn::Kind => "C",
            IndexColumn::Frames => "Dur",
            IndexColumn::SourceIn => "Source In",
            IndexColumn::SourceOut => "Source Out",
            IndexColumn::RecordDuration => "Record Duration",
            IndexColumn::RecordIn => "Record In",
            IndexColumn::RecordOut => "Record Out",
            IndexColumn::Name => "Name",
            IndexColumn::SourceStart => "Source Start",
            IndexColumn::SourceEnd => "Source End",
            IndexColumn::SourceDuration => "Source Duration",
            IndexColumn::Codec => "Codec",
            IndexColumn::SourceFps => "Source FPS",
            IndexColumn::Resolution => "Resolution",
            IndexColumn::Color => "Color",
            IndexColumn::Notes => "Notes",
            IndexColumn::MarkerKeywords => "Marker Keywords",
        }
    }
}

/// Media tab sort orders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PoolSort {
    /// Import order.
    #[default]
    Added,
    Name,
    Duration,
    /// The file's modification time.
    Date,
    /// The label of the file's start timecode; media without one count
    /// as 00:00:00:00 (decision D59).
    Timecode,
    /// The camera name, then the start timecode. Media without a name come
    /// first.
    Camera,
    /// The day of Date Created, then the start timecode. Media without a
    /// date come first.
    DateTime,
    /// The bin, then the start timecode.
    Bin,
    /// The scene, the shot, then the take. Media without one come first.
    SceneShot,
    /// The Clip Color, then the start timecode. Media without a color come
    /// first.
    ClipColor,
    /// The media with no fresh proxy, then those with one.
    OnlineStatus,
}

/// How the Media tab shows its items (spec §3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PoolMode {
    /// Pictures in a grid (the Grid button).
    #[default]
    Thumbnail,
    /// A strip of each one's pictures, as wide as the pool.
    Filmstrip,
    /// A row for each, its details in columns.
    List,
    /// A card for each: a picture that scrubs, a line that follows the sort,
    /// its start timecode, Date Created and camera, its scene, shot and take,
    /// and its name and comment. By `name`, the cards go by first letter
    /// under a heading, and by timecode inside a letter; Source Tape takes
    /// that order. By `date`, they go under a heading for each day. By
    /// `timecode`, they go under a heading for each Date Created, and by
    /// timecode inside a date. By `camera`, `date_time`, `bin`, `scene_shot`,
    /// `clip_color` and `online_status`, they go under a heading for each
    /// value.
    Metadata,
}

/// What a click or a drag on the selected motion path in the viewer does.
/// On a part that a track found, a drag moves the nearest frame and no
/// other frame. A drag of a bend moves the bend.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PathTool {
    /// A click or a drag on a gap adds a bend there.
    InsertAndModify,
    /// A drag moves a point of the path and adds no bend.
    #[default]
    ModifyOnly,
}

/// What `gui.screenshot` captures.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotTarget {
    /// The viewer picture as displayed (works while the window is hidden).
    #[default]
    Viewer,
    /// The whole window (needs it to be visible).
    Window,
}
