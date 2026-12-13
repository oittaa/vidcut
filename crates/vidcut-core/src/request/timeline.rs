use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::export::{EncoderChoice, ExportSettings};
use crate::model::{
    EbuLevel, GeneratorKind, LowerThirdLine, TitleAlign, TitleAnchor, TitleKind, TitleStyle,
};
use crate::ops::Edge;
use crate::time::{DurationSpec, RangeSpec, Rational, TimeSpec};

use super::*;

patch_struct! {
    default:
    pub struct TitlesChange {
        text: String,
        kind: TitleKind,
        align: TitleAlign,
        /// The point that goes to its `position`, as in `titles.add`. On a
        /// lower third, this is the lower line's, or the one that `line` names.
        anchor: TitleAnchor,
        style: TitleStyle,
        /// `[x, y]` as fractions of the picture, from -4 to 4 across and
        /// from -3 to 5 down, or `[]` for the kind's usual place.
        position: Vec<f64>,
        /// How much larger its text is drawn, from 1/4 to 4: one number for
        /// both ways, or `[x, y]` across and down. 1 for the usual size.
        zoom: OneOrMany<f64>,
        /// The Zoom link: on or off. Off, Zoom X and Zoom Y change apart in
        /// the Title section. It changes no zoom.
        zoom_link: bool,
        /// Degrees turned counterclockwise; 0 for none.
        rotation: f64,
        /// A title look's name, built in or yours (`looks.list`). Its
        /// opacity goes to the clip's Composite.
        look: String,
        /// The line of a lower third that takes `anchor`, `position`, `zoom`,
        /// `zoom_link` and `rotation`. The two lines then go apart. Without it, the two
        /// lines take `position`, `zoom` and `rotation` together until they
        /// go apart, then the lower line alone. Not with `kind` or `look`.
        line: LowerThirdLine,
    }
}

/// What to export and how.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExportParams {
    /// Output file; for `per_clip`, a directory. A timeline for other editors
    /// instead of media: `.otio` (the edit), `.otioz` (a zip bundle of the edit
    /// and its media) or `.otiod` (the same as a folder). `.tif` and `.exr`
    /// write one file for each frame: `out.tif` gives `out00000000.tif` and so on.
    pub output: PathBuf,
    /// Preset name (see `presets.list`). Default: from the output extension
    /// (`h264-master` settings for video, the matching `audio-*` preset for audio,
    /// `tiff` or `openexr` for frames).
    #[serde(default)]
    pub preset: Option<String>,
    /// Full settings instead of a preset.
    #[serde(default)]
    pub settings: Option<ExportSettings>,
    /// Overrides like `video.quality=20` or `audio.bitrate=192000`.
    /// `null` gives a field its default.
    #[serde(default)]
    pub set: Vec<String>,
    /// Timeline range. Default: In–Out if both marks are set, else everything.
    #[serde(default)]
    pub range: Option<RangeSpec>,
    /// One file per clip (in the range) instead of one file.
    #[serde(default)]
    pub per_clip: bool,
    /// With `per_clip`, only these clips, by id. Each has a frame in the
    /// range. Left out: each clip in the range.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<String>,
    /// With `per_clip`, only the clips of the video tracks that meet this
    /// filter, as the Thumbnail timeline shows them. A job keeps the clips
    /// that meet it at `render.add`, as `clips`. Not with `clips`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_filter: Option<crate::model::ClipFilter>,
    /// Leave the video out.
    #[serde(default)]
    pub audio_only: bool,
    /// Shortcut for `video.encoder`.
    #[serde(default)]
    pub encoder: Option<EncoderChoice>,
    /// Per-clip file name: text with `{source}` (the name of the clip's
    /// source file), `{index}`, `{index:03}`, `{name}`, `{clip}`, `{media}`
    /// and `%` metadata tags. Default: `{source}`. The frame count and
    /// `suffix` follow it.
    #[serde(default)]
    pub name: Option<String>,
    /// Name a single-clip export after the open timeline instead of the file
    /// name in `output`. Not with `per_clip`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timeline_name: bool,
    /// Name each per-clip file after its source file, with no `name`,
    /// frame count or `suffix`. With an image sequence, writes
    /// `<source>.<digits>.<ext>`.
    #[serde(default)]
    pub source_names: bool,
    /// Text added to the file name (supports `%` metadata tags): before the
    /// extension of a movie, or after the frame number of an image sequence.
    /// With `per_clip`, ignored when `source_names` is on; a `unique` suffix
    /// goes after it for movies.
    #[serde(default)]
    pub suffix: Option<String>,
    /// Leave the frame count out of per-clip movie names. The count is the
    /// source timecode of the clip's first frame, in frames of the source,
    /// with `video.filename_digits` digits (8 when unset). A name that ends
    /// in a digit gets `_` before it. With an image sequence, frame numbers
    /// stay and each clip goes into an `Event__TTTT_CCCC` folder.
    #[serde(default)]
    pub no_frame_count: bool,
    /// Put the clip's track and its place on the track (`V1-0001`) before
    /// each per-clip name, or after its `suffix`. With an image sequence,
    /// both `prefix` and `suffix` put `V1-0001_` before the name so the
    /// frame digits stay at the end.
    #[serde(default)]
    pub unique: Option<UniqueAs>,
    /// A relative folder path for exported files inside the output folder
    /// (for output 1 in single-clip exports, or after `source_levels` and
    /// `separate_folders` with `per_clip`).
    #[serde(default)]
    pub subfolder: Option<String>,
    /// Render without timecode: omit the timecode track or header from the
    /// exported media.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_timecode: bool,
    /// Start timeline timecode at: override the start timecode of a
    /// single-clip export for its timecode track, header and image-sequence
    /// frame count. Not with `per_clip`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_tc: Option<TimeSpec>,
    /// With `per_clip`: bake timeline effects into each exported clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timeline_effects: bool,
    /// With `per_clip`: render each clip at the display resolution of its
    /// source media instead of the timeline resolution.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub source_resolution: bool,
    /// Put each per-clip file in a folder of its own: `Event__`, the number
    /// of its track and its place on the track, 4 digits each
    /// (`Event__0001_0002`). It goes in the `source_levels` folders. Not
    /// with `commercial`.
    #[serde(default)]
    pub separate_folders: bool,
    /// Use commercial workflow: with `per_clip`, each clip renders each
    /// version of the kind that it uses, but the versions with Render
    /// Disabled. The first of them goes where `per_clip` puts it. The next
    /// go into the folders `Ev0000.Alt01.FIRST_LAST`, `Ev0000.Alt02.FIRST_LAST`
    /// and so on, after `subfolder`. FIRST and LAST are the first and the
    /// last source frame count of the clip, 8 digits each.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commercial: bool,
    /// Alternative pass offset, with `commercial`: the files of `Alt01` move
    /// their frame count and their start timecode by this length, the files
    /// of `Alt02` by two times this length, and so on. Left out: no offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_offset: Option<DurationSpec>,
    /// With `commercial`: place each reel in a folder of its own
    /// (`DefaultReelNum` when a clip has no reel name).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reel_folders: bool,
    /// With `commercial`: put the files of each clip in a folder
    /// `FIRST_LAST`, in the `source_levels` folders.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clip_folders: bool,
    /// With `commercial`: each folder of a version has the name of the
    /// version.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub version_folders: bool,
    /// The number of folders of each clip's source path to make again in
    /// `output`. 0 makes none.
    #[serde(default)]
    pub source_levels: u32,
    /// How `source_levels` counts. Default: `tail`.
    #[serde(default)]
    pub levels_from: LevelsFrom,
    /// Replace existing output files.
    #[serde(default)]
    pub overwrite: bool,
    /// Return at once with a job id instead of waiting (running GUI only;
    /// see `jobs.*`).
    #[serde(default)]
    pub background: bool,
    /// The subtitle tracks (`S1`) that go out with the export, as
    /// `subtitles_as` says. Files beside media start at zero; beside a
    /// timeline file (`.otio`) they are in its timecode. Default: as files,
    /// none beside media and every track with cues beside a timeline file;
    /// as a stream or burned in, the shown track.
    #[serde(default)]
    pub subtitles: Option<Vec<String>>,
    /// How `subtitles` go out with media. Default: `file`.
    #[serde(default)]
    pub subtitles_as: Option<SubtitlesAs>,
    /// The subtitle files' format. Default: SRT.
    #[serde(default)]
    pub subtitle_format: Option<SubtitleFormat>,
    /// Download Voice Isolation's model and the AI upscalers' weights, each
    /// checked against its SHA-256, and let macOS download its
    /// super-resolution models, if the export needs them and this computer
    /// doesn't have them yet. Without them, the export is an error that says
    /// what would be downloaded.
    #[serde(default)]
    pub download: bool,
    /// More files that the same render writes, each in a format of its own.
    /// The first output is `output`. Not with `per_clip`,
    /// `video.bypass_reencode` or two passes of a CPU encoder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_outputs: Vec<crate::export::MoreOutput>,
}

/// A part of a clip that `clip.paste_attributes` and
/// `clip.remove_attributes` change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipAttribute {
    /// Its own Clip Color.
    ClipColor,
    /// The flags of its media.
    Flags,
    /// The Composite Mode.
    CompositeMode,
    /// The Opacity and its keyframes.
    Opacity,
    /// The Position and its keyframes.
    Position,
    /// The Rotation Angle and its keyframes.
    Rotation,
    /// The Anchor Point and its keyframes.
    Anchor,
    /// The Pitch and its keyframes.
    Pitch,
    /// The Yaw and its keyframes.
    Yaw,
    /// The Zoom X and its keyframes.
    ZoomX,
    /// The Zoom Y and its keyframes.
    ZoomY,
    /// The Crop Left and its keyframes.
    CropLeft,
    /// The Crop Right and its keyframes.
    CropRight,
    /// The Crop Top and its keyframes.
    CropTop,
    /// The Crop Bottom and its keyframes.
    CropBottom,
    /// The Crop Softness and its keyframes.
    CropSoftness,
    /// The Lens Correction distortion and its keyframes.
    Distortion,
    /// The vertical flip.
    FlipVertical,
    /// The horizontal flip.
    FlipHorizontal,
    /// The Retime Process.
    RetimeProcess,
    /// The effects on the picture, with their keyframes.
    VideoEffects,
    /// The grade of the Color page, with its keyframes.
    Grade,
    /// The composition of the Effects page.
    Composition,
    /// The volume and its keyframes.
    Volume,
    /// The compressor, Noise Reduction and the Reverb.
    AudioEffects,
    /// The equalizer.
    Equalizer,
    /// The speed (Retime Effects), including speed keyframes.
    Speed,
    /// Voice Isolation. Only `clip.remove_attributes` takes it.
    VoiceIsolation,
    /// The Dialogue Leveler. Only `clip.remove_attributes` takes it.
    DialogueLeveler,
}

/// Where `edit.change_speed` puts the keyframes in each clip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyTiming {
    /// The same frames from the start of the clip (Maintain Timing).
    #[default]
    Maintain,
    /// Stretch to Fit: the same source frames.
    Stretch,
}

/// Where `clip.paste_attributes` and register pastes put the keyframes in each
/// clip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PasteKeyTiming {
    /// The same frames from the start of the clip (Maintain Timing).
    #[default]
    Maintain,
    /// Stretch to Fit: the same part of the length of the clip.
    Stretch,
    /// Bake values at the clip's opening frame and paste without keyframes.
    None,
}

/// Where `unique` puts the track and the place of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UniqueAs {
    /// `V1-0001_name`.
    Prefix,
    /// `name_V1-0001`.
    Suffix,
}

/// How `source_levels` counts the folders of a source path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LevelsFrom {
    /// The last folders: 1 keeps the folder that holds the file.
    #[default]
    Tail,
    /// The folders after the first levels of the path, with the drive as
    /// level 1: 1 keeps all the folders, 2 also drops the first folder.
    /// Only on a path with a drive letter.
    Head,
}

/// How subtitle tracks go out with an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitlesAs {
    /// A file beside the output for each track (`subtitle_format`).
    File,
    /// A subtitle stream in the output for each track: mov_text in MP4, MOV
    /// and M4A, SubRip in Matroska, WebVTT in WebM.
    Stream,
    /// One track drawn into the picture.
    Burn,
}

/// What kind of track `track.add` makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NewTrack {
    Video,
    Audio,
    Subtitle,
}

/// A part of a clip Ripple Delete Silence cuts: timeline frames
/// `start..end`, `end` excluded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipPart {
    pub clip: ClipRef,
    pub start: TimeSpec,
    pub end: TimeSpec,
}

/// What `clip.normalize` measures and the levels it aims at (decision D80).
/// The loudness modes all measure integrated loudness (ITU-R BS.1770, with
/// its gates), in LUFS; they differ in their target and their peak limit.
/// "fixed" values can't be changed; the others are defaults.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NormalizeMode {
    /// The highest sample, in dBFS. Target -9.
    SamplePeak,
    /// The highest true peak, between the samples too, in dBTP. Target -2.
    TruePeak,
    /// Loudness, target -23 LUFS, no peak limit.
    #[serde(rename = "bs1770_1")]
    Bs1770v1,
    /// Loudness, target -23 LUFS, peak limit -2 dBTP.
    #[serde(rename = "bs1770_4")]
    Bs1770v4,
    /// ATSC A/85: -24 LUFS and -2 dBTP, fixed.
    AtscA85,
    /// EBU R128: -23 LUFS fixed, peak limit -1 dBTP.
    EbuR128,
    /// OP-59: -24 LUFS and -2 dBTP, fixed.
    Op59,
    /// TR-B32: -24 LUFS and -1 dBTP, fixed.
    TrB32,
    /// AGCOM 219/09/CSP: -24 LUFS and -2 dBTP, fixed.
    Agcom,
    /// Netflix: -27 LUFS and -2 dBTP, fixed.
    Netflix,
    /// YouTube: -14 LUFS and -1 dBTP, fixed.
    #[default]
    Youtube,
    /// Disney, stereo: -24 LUFS fixed, no peak limit.
    DisneyStereo,
    /// Disney, 5.1 and up: -27 LUFS and -2 dBTP, fixed.
    DisneySurround,
    /// Tencent Video: target -16 LUFS, peak limit -2 dBTP.
    TencentVideo,
}

/// Where `timeline.import` puts the timeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// A new timeline, named after the file, which opens. A name that
    /// another timeline has is refused.
    #[default]
    New,
    /// Its tracks after the last clip of the open timeline.
    Append,
    /// Its tracks instead of the timeline's clips, markers and marks. A file
    /// with tracks and no clips leaves an empty timeline.
    Replace,
    /// One compound clip after the last clip, holding its tracks.
    Compound,
    /// Only its media, into the pool.
    Media,
}

/// How `edit.resync` brings clips back into sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Resync {
    /// Slip into Place: slip the content of the clip, and keep its place.
    Slip,
    /// Move into Place: move the clip, over what is there.
    Move,
    /// Slip Others into Place: slip the content of each other clip of its
    /// group that is out of sync with it, each by its own offset.
    SlipOthers,
    /// Move Others into Place: move each other clip of its group that is
    /// out of sync with it, each by its own offset, over what is there.
    MoveOthers,
    /// Resync Clip: move the clip until its source timecode is the
    /// timeline timecode, with its linked clips, over what is there. The
    /// source start and the length stay. A clip with a speed change, or
    /// with no source timecode, does not take it.
    Timecode,
}

/// What a trim of an edit moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrimSide {
    /// The outgoing clip's Out.
    Out,
    /// The incoming clip's In.
    In,
    /// Both: a roll.
    #[default]
    Both,
    /// Its audio edit: the edge of a linked sound clip on an audio track,
    /// the J/L handle (decision D20).
    Audio,
}

patch_struct! {
    default:
    /// What `gui.timeline` changes (omitted: stays as it is).
    pub struct TimelineOptions {
        /// The lower timeline's zoom: pixels a frame, 0.01 to 40.
        zoom: f64,
        /// The lower timeline's playhead stays in the middle (decision D1).
        fixed_playhead: bool,
        /// Snap (N).
        snap: bool,
        /// Trim to Audio: during a drag that trims, rolls or slips, the clips
        /// that change show only their sound, as a waveform the full height of
        /// the track.
        trim_to_audio: bool,
        /// Linked Selection: a click selects a clip and the clips linked to it,
        /// and an edit acts on them all. Off, the linked parts show apart, and
        /// each acts alone. The Cut page acts as if it is on; `gui.state` gives
        /// the stored value.
        linked_selection: bool,
        /// Trim with Safe Edit: a trim stops at the neighboring clip.
        safe_edit: bool,
        /// Display Clip Names.
        names: bool,
        /// Display Clip Durations.
        durations: bool,
        /// Display Clip Status.
        status: bool,
        /// Display Speed Keyframes.
        speed_keyframes: bool,
        /// How a video clip shows its pictures.
        clip_view: ClipView,
        /// Display Audio Waveforms. Off, the audio tracks of the Edit page are
        /// at their least height.
        waveforms: bool,
        /// Display Subtitle Tracks: the Edit page shows the subtitle tracks.
        subtitle_tracks: bool,
        /// Display Stacked Timelines: the Edit page shows timeline tabs and
        /// stacked timeline panes.
        stacked_timelines: bool,
        /// The height of each video track of the open timeline on the Edit
        /// page, 22 to 300 points. It also sets the tracks with a height of
        /// their own. Each timeline keeps its own heights.
        video_height: f32,
        /// The height of each audio track of the open timeline on the Edit
        /// page, 22 to 300 points. It also sets the tracks with a height of
        /// their own.
        audio_height: f32,
        /// Where the fixed playhead of the Edit page stands: 0.1 (left) to 0.9
        /// (right) of the width of the tracks.
        fixed_at: f32,
        /// Display Non-Rectified Waveforms: each waveform is centered and
        /// mirrored. Off, it rises from the bottom of the clip.
        non_rectified: bool,
        /// Display Full Waveforms: the waveform of a clip on an audio track
        /// fills the clip. Off, the name of the clip has a band of its own.
        full_waveforms: bool,
        /// Display Waveform Borders: a dark edge around each waveform.
        waveform_borders: bool,
        /// How audio waveforms display frequency bands: `spectral` (3-band
        /// colored), `tonal` (3-band monochrome shades), or `classic`
        /// (single-color amplitude).
        waveform_style: WaveformStyle,
        /// The zoom of the waveforms, 0.25 to 8. 1 shows full scale at the
        /// edge of the clip.
        waveform_zoom: f32,
        /// The Boring Detector (decision D31).
        boring: bool,
        /// Its Boring Clips: clips longer than this many seconds, 1 to 300.
        boring_secs: f64,
        /// Its Jump Cuts: clips shorter than this many frames, 1 to 120.
        jump_frames: i64,
        /// Minimize Subtitle Track: the subtitle tracks drawn shorter.
        minimize_subtitles: bool,
        /// Exclusive Solo: a click on the Solo of a track takes the solo off
        /// each other track that is not Solo Safe.
        exclusive_solo: bool,
        /// Enable Multiview Edit Preview: on the Edit page, the Timeline Viewer
        /// shows two frames during a ripple or a roll, and four during a slip
        /// or a slide. Shift held during the drag shows the frame at the
        /// playhead.
        multiview: bool,
        /// Show Audio Track Layers: on the Edit and Audio pages, each audio
        /// track shows its layers, one row each, under an empty row that takes
        /// drops. Off, the clips on top show as one row. Shown, the edits layer
        /// as with `layered`, and a drop into the empty row layers on both pages.
        layers: bool,
        /// Layered Audio Editing: a drop on an audio track of the Audio page
        /// and a paste there put each clip on a layer above the clips that it
        /// covers. On the Edit and Audio pages, a trim over the next clip and a
        /// drag onto a clip also layer.
        layered: bool,
        /// Show Preview Marks: on the Edit page, three marked points show the
        /// fourth point that they imply, on the Timeline Ruler or in the jog
        /// bar of the Source Viewer.
        preview_marks: bool,
        /// Selection Follows Playhead: on the Edit page, moving the playhead
        /// selects the clip on the highest unlocked Auto Select track under it.
        selection_follows_playhead: bool,
        /// The current flag color, which Mark > Add Flag > Current Selected adds.
        flag_color: String,
        /// The flag colors that the Edit page timeline hides (View > Show
        /// Flags). An empty list shows all.
        hidden_flags: Vec<String>,
        /// The color of the clear parts in the viewer: `black`, `checkerboard`,
        /// `grey` or `alert_red`.
        viewer_background: ViewerBackground,
        /// The display mode of the horizontal scroll bar under the Edit page
        /// timeline: `standard`, `thumbnail` or `filmstrip`.
        scrollbar_mode: ScrollbarMode,
        /// How the Timeline Viewer compares the timeline with its linked
        /// offline reference clip: `off`, `wipe`, `mix` or `difference`.
        offline_compare: OfflineCompare,
        ;
        /// Heights of single tracks of the open timeline on the Edit page, 22
        /// to 300 points, by track id.
        #[serde(default)]
        track_heights: BTreeMap<String, f32>,
    }
}

/// What `gui.stacked_timelines` does with the stacked timeline panes and tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StackedTimelineAction {
    /// Add an empty tab to `pane` (default: active pane) and select it.
    AddTab,
    /// Open `timeline` (id or name) in `tab` of `pane`, or focus/add a tab for it.
    OpenTab,
    /// Make `pane` (and optionally `tab`) the active timeline pane.
    Activate,
    /// Close `tab` (default: active tab) in `pane` (default: active pane).
    CloseTab,
    /// Close every other tab in `pane` (default: active pane) besides `tab`.
    CloseOthers,
    /// Move `tab` of `pane` to `to_pane` at `to_tab`.
    MoveTab,
    /// Add a new stacked timeline pane below, optionally opening `timeline`.
    AddPane,
    /// Close `pane` (default: active pane) when more than one pane is open.
    ClosePane,
    /// Show the timeline's bin in the Media Pool and highlight it.
    FindInPool,
    /// Show, hide or toggle the read-only Source Timeline pane (Alt+Q).
    SourceTimeline,
}

/// What Dynamic Trim does with selected clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DynamicTrimMode {
    /// The clip stays and shows other frames of its media.
    Slip,
    /// The clip keeps its media and moves between its neighbors.
    Slide,
}

/// A clip edge that trims with `edit.trim`, in its `with`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrimEdge {
    pub clip: ClipRef,
    pub edge: Edge,
}

/// The tool of the Edit page's timeline. A drag of the middle of an edit
/// rolls it with each tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditTool {
    /// A drag of a clip's edge trims it with no ripple. A drag of a clip
    /// moves it.
    #[default]
    Selection,
    /// A trim of a clip's edge ripples each unlocked track. A drag of a
    /// clip's upper half slips it, and of its lower half slides it.
    Trim,
    /// A click on a clip cuts it at the frame under the pointer. With Snap
    /// on, the cut snaps to the playhead. With Linked Selection on, the
    /// clips linked to it are cut too.
    Blade,
}

patch_struct! {
    /// The settings of a generator. A kind refuses a setting that it doesn't have.
    pub struct GeneratorSettings {
        /// A `solid_color`'s color: `#rrggbb`, `#rgb` or a name such as `yellow`.
        /// Default: black.
        color: String,
        /// A `four_color_gradient`'s Center X: -1 is the left edge, 0 the middle
        /// and 1 the right edge. A number past an end takes that end. Default: 0.
        center_x: f64,
        /// A `four_color_gradient`'s Center Y: -1 is the top edge, 0 the middle
        /// and 1 the bottom edge. A number past an end takes that end. Default: 0.
        center_y: f64,
        /// A `four_color_gradient`'s upper left color. Default: `#ff0000`.
        upper_left: String,
        /// A `four_color_gradient`'s upper right color. Default: `#ffff00`.
        upper_right: String,
        /// A `four_color_gradient`'s lower left color. Default: `#0000ff`.
        lower_left: String,
        /// A `four_color_gradient`'s lower right color. Default: `#00ffff`.
        lower_right: String,
        /// An `ebu_color_bar`'s Level: the percent of its colored bars, `75` or
        /// `100`. Default: `75`.
        level: EbuLevel,
    }
}

impl GeneratorSettings {
    pub fn named(&self) -> [(&'static str, bool); 8] {
        [
            ("color", self.color.is_some()),
            ("center_x", self.center_x.is_some()),
            ("center_y", self.center_y.is_some()),
            ("upper_left", self.upper_left.is_some()),
            ("upper_right", self.upper_right.is_some()),
            ("lower_left", self.lower_left.is_some()),
            ("lower_right", self.lower_right.is_some()),
            ("level", self.level.is_some()),
        ]
    }
}

/// What to put on the timeline: a media range, a generator, a compound clip or
/// an adjustment clip, and where.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceParams {
    /// Media id (`m1`). Omitted when `tape`, `generator`, `compound`,
    /// `timeline` or `adjustment` is set.
    #[serde(default)]
    pub media: String,
    /// A compound clip of the Media tab (by id or name) as the source. It goes
    /// in as a picture and a sound clip, linked. Its marks (`media.marks.set`
    /// with `compound`) pick the part, as for a media item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    /// A timeline (by id or name) as the source: it goes in as a nested
    /// timeline, as a compound clip does. Default: its In to Out, else all
    /// of it. The open timeline and a timeline that holds it are refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<String>,
    /// Edit the Source Tape In–Out span instead of one media item. Both marks
    /// must be set.
    #[serde(default)]
    pub tape: bool,
    /// Use a generator as the source instead of a media item. The source is
    /// 5 s long and has no sound. The settings below go with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<GeneratorKind>,
    #[serde(flatten)]
    pub settings: GeneratorSettings,
    /// Use an adjustment clip as the source instead of a media item. The source
    /// is 5 s long and has no sound.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    /// Source range (TimeSpecs relative to the source's start). Default: the
    /// source marks of the media or the compound clip, or all of it. For a
    /// generator or adjustment clip: its 5 s. A range on a generator or
    /// adjustment clip can be longer than 5 s.
    #[serde(default)]
    pub range: Option<RangeSpec>,
    /// Leave the audio out (Video Only).
    #[serde(default)]
    pub video_only: bool,
    /// Leave the video out (Audio Only).
    #[serde(default)]
    pub audio_only: bool,
    /// Place only this zero-based audio stream index from a multi-stream media item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_stream: Option<u32>,
    /// The target track. Default: V1, or A1 for audio-only clips
    /// (`edit.append` picks its own audio track for them). The next new
    /// track (`V3` when there are two) is made. The sound of a picture on `Vn`
    /// goes on `An`, linked, and each next sound stream on the next audio
    /// track. On an audio track only the
    /// audio is used. A generator or adjustment clip goes only on a video track.
    #[serde(default)]
    pub track: Option<String>,
    /// With Decompose Compound Clips On Edit on: the timeline track for a
    /// track inside the compound clip, as `{"V2": "V4", "A1": null}`. `null`
    /// leaves that track out. A track that is not named goes on the edit's
    /// track of its kind plus its number minus 1.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inner_tracks: BTreeMap<String, Option<String>>,
    /// The source controls of the track headers: the timeline track for a
    /// track of the source, as `{"A1": "A2", "A2": "A1", "A3": null}`. `null`
    /// leaves that track of the source out, and `"V1": null` leaves out the
    /// picture. `V1` goes on `track` when it is not named. Sound track `An`
    /// goes on the audio track of the picture's number plus n − 1. A track
    /// that is not there is made at the end. With Automatically Create
    /// Tracks on Edit off, that sound track is left out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_tracks: BTreeMap<String, Option<String>>,
    /// The source has an Out and no In. With a timeline In and Out, the
    /// source Out goes on the timeline Out, and the timeline marks give the
    /// length.
    #[serde(default)]
    pub backtime: bool,
    /// A part of the Multi Source viewer: the frames left empty before the
    /// clip. `edit.append`, `edit.smart_insert`, `edit.ripple_overwrite` and
    /// `edit.place_on_top` read it. With it, `edit.place_on_top` keeps the
    /// clip's length between timeline marks.
    #[serde(default)]
    pub lead: Option<i64>,
}

/// The source controls at the left of the track headers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceControls {
    /// The tracks of the source that put nothing on the timeline.
    pub off: BTreeSet<String>,
    /// A sound track of the source on the row of another sound track.
    pub rows: BTreeMap<String, String>,
}

fn sound_number(id: &str) -> Option<usize> {
    id.strip_prefix('A')?
        .parse()
        .ok()
        .filter(|&n| n >= 1 && id == format!("A{n}"))
}

impl SourceControls {
    pub fn checked(&self) -> std::result::Result<(), String> {
        if let Some(bad) = self
            .off
            .iter()
            .find(|id| *id != "V1" && sound_number(id).is_none())
        {
            return Err(format!("{bad} is not a track of a source (V1, A1, A2…)"));
        }
        for (from, to) in &self.rows {
            if sound_number(from).is_none() || sound_number(to).is_none() {
                return Err(format!("{from} cannot go on {to}"));
            }
        }
        let named: BTreeSet<&String> = self.rows.keys().collect();
        let taken: BTreeSet<&String> = self.rows.values().collect();
        if named != taken || taken.len() != self.rows.len() {
            return Err("the rows change places: each row that they name takes one track".into());
        }
        Ok(())
    }

    pub fn picture_leads(&self, picture: bool, audio_only: bool, target: Option<&str>) -> bool {
        picture
            && !audio_only
            && !self.off.contains("V1")
            && !target.is_some_and(|t| t.starts_with('A'))
    }

    pub fn rows_of(
        &self,
        picture: bool,
        sounds: usize,
        audio_only: bool,
        target: Option<&str>,
    ) -> Vec<(String, String)> {
        let video = target.filter(|t| t.starts_with('V')).unwrap_or("V1");
        let base = match self.picture_leads(picture, audio_only, target) {
            true => video[1..].parse().unwrap_or(1),
            false => target.and_then(sound_number).unwrap_or(1),
        };
        let own = |n: usize| format!("A{}", base + n - 1);
        let routed = |n: usize| {
            self.rows
                .get(&format!("A{n}"))
                .and_then(|to| sound_number(to))
                .filter(|&m| m <= sounds)
                .map_or_else(|| own(n), own)
        };
        let mut sound: Vec<String> = (1..=sounds).map(routed).collect();
        let unique: BTreeSet<&String> = sound.iter().collect();
        if unique.len() != sound.len() {
            sound = (1..=sounds).map(own).collect();
        }
        let mut out: Vec<(String, String)> = Vec::new();
        if picture {
            out.push(("V1".into(), video.to_string()));
        }
        out.extend(
            sound
                .into_iter()
                .enumerate()
                .map(|(k, row)| (format!("A{}", k + 1), row)),
        );
        out
    }

    pub fn edit_tracks(
        &self,
        picture: bool,
        rows: &[(String, String)],
    ) -> BTreeMap<String, Option<String>> {
        let mut out = BTreeMap::new();
        if picture && self.off.contains("V1") {
            out.insert("V1".to_string(), None);
        }
        for (id, row) in rows.iter().filter(|(id, _)| id.starts_with('A')) {
            if self.off.contains(id) {
                out.insert(id.clone(), None);
            } else if self.rows.contains_key(id) {
                out.insert(id.clone(), Some(row.clone()));
            }
        }
        out
    }

    pub fn swapped(&self, a: &str, b: &str) -> Self {
        let place = |id: &str| self.rows.get(id).cloned().unwrap_or_else(|| id.to_string());
        let (pa, pb) = (place(a), place(b));
        let mut out = self.clone();
        out.rows.insert(a.to_string(), pb);
        out.rows.insert(b.to_string(), pa);
        out.rows.retain(|from, to| from != to);
        out
    }
}

/// One source to place in a new timeline (`timeline.new`). Give exactly one of
/// `media`, `compound` or `timeline`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimelineSource {
    /// Media id (`m1`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media: String,
    /// A compound clip of the Media Pool, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    /// A timeline of the Media Pool, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<String>,
}

patch_struct! {
    /// A new timeline (File > New Timeline).
    pub struct TimelineNew {
        /// Default: `Timeline N`, with N one more than the count of timelines,
        /// or the first larger number that no timeline has in its name. A name
        /// that another timeline has is refused.
        name: String,
        /// The bin to put it in. Default: the top level.
        bin: String,
        /// Record timecode of its first frame. Default: `01:00:00:00`.
        start_tc: TimeSpec,
        /// Video tracks, from 1 to 99. Default: 1.
        video_tracks: u32,
        /// Audio tracks, from 0 to 999. Default: 1.
        audio_tracks: u32,
        /// Its own settings in the place of the project's: each value given
        /// replaces the project's.
        own: TimelineFormat,
        /// Sources from the Media Pool to append in order to the new timeline.
        clips: Vec<TimelineSource>,
        /// Use each source's marked In and Out when appending `clips`. Default:
        /// `true`.
        use_marks: bool,
    }

    /// A change to a timeline's settings.
    pub struct TimelineSet {
        /// An id like `t2`, or a name. Default: the open timeline.
        timeline: String,
        /// Record timecode of its first frame, e.g. `01:00:00:00`
        /// (`01:00:00;00` drop-frame).
        start_tc: TimeSpec,
        /// `true`: it uses the project's settings again. `false`: it keeps a
        /// copy of the project's settings as its own.
        use_project: bool,
        /// Its own settings: each value given replaces its own, and a timeline
        /// that uses the project's settings gets its own first.
        own: TimelineFormat,
        /// What the Export page renders of it: `entire`, `in_out` or
        /// `filtered`. `entire` also clears its In and Out marks. `filtered`
        /// needs a clip filter, and sets the marks at the span of its clips.
        /// A clip filter of `all` or a new mark makes `filtered` into `in_out`.
        render: crate::model::RenderRange,
        /// The clips that its Thumbnail timeline shows, e.g.
        /// `{"kind": "clip_color", "color": "orange"}`.
        clip_filter: crate::model::ClipFilter,
        /// The bus that playback plays, as its id (`B2`): the monitor menu of
        /// the toolbar. Each timeline keeps its own. An export plays its Output
        /// Tracks instead.
        monitor: String,
        /// The media id (`m<N>`) linked as the timeline's offline reference
        /// clip. An empty string unlinks it.
        offline_ref: String,
        /// Signed frame offset added to the timecode-aligned offline reference
        /// frame. Refused while `offline_offset_locked` is on.
        offline_offset: i64,
        /// Lock or unlock the offline reference clip's frame offset.
        offline_offset_locked: bool,
    }

    /// Settings of a timeline. The frame rate and drop-frame change only while
    /// the timeline has no clips. The size and the color space change at any
    /// time.
    #[derive(Copy)]
    pub struct TimelineFormat {
        fps: Rational,
        /// Frame width, from 256 to 32768. A side under 256 sets both sides to
        /// 256. Else a side over 32768 sets both to 32768.
        width: u32,
        /// Frame height, from 256 to 32768. A side under 256 sets both sides to
        /// 256. Else a side over 32768 sets both to 32768.
        height: u32,
        /// Count record timecode drop-frame: at 29.97, 59.94 and 119.88
        /// (decision D47).
        drop_frame: bool,
        /// The timeline color space (decision D50).
        timeline_colors: crate::model::TimelineColors,
        /// The output color space of exports; `same_as_timeline` follows the
        /// timeline color space.
        output_colors: crate::model::OutputColors,
        /// How the pictures of its clips go into its frame, for the clips that
        /// follow it: `crop` (at their own size), `fit`, `fill` or `stretch`.
        scaling: crate::model::Scaling,
        /// The resize filter for scaled pictures on this timeline, for clips
        /// that follow it: `sharper` (the default), `smoother`, `bicubic`,
        /// `bilinear`, `box`, `lanczos`, `mitchell`, `nearest_neighbor`,
        /// `quadratic` or `sinc`.
        resize_filter: crate::model::ResizeFilter,
    }
}

patch_struct! {
    default:
    pub struct ProjectSet {
        fps: Rational,
        /// Frame width, from 256 to 32768. A side under 256 sets both sides to
        /// 256. Else a side over 32768 sets both to 32768.
        width: u32,
        /// Frame height, from 256 to 32768. A side under 256 sets both sides to
        /// 256. Else a side over 32768 sets both to 32768.
        height: u32,
        sample_rate: u32,
        channels: u16,
        ripple_on: bool,
        /// Position Lock of all tracks: an edit that moves a clip left, right or
        /// to another track, or that ripples, is refused. A delete with `across`
        /// lifts. Replace, slip, roll, Overwrite, a lift and a trim that leaves
        /// a gap still work.
        position_lock: bool,
        /// Automation Follows Edit: the automation of an audio track goes with
        /// the clips under it when they move, are copied or are deleted.
        automation_follows_edit: bool,
        /// Write or Trim: how a pass of automation recording writes.
        automation_mode: crate::automation::RecordMode,
        /// The Touch mode of automation recording.
        automation_touch: crate::automation::Touch,
        /// On Stop: what a pass of automation recording writes after its stop.
        automation_on_stop: crate::automation::OnStop,
        /// The Enables: the whole list of the controls that automation
        /// recording writes. An empty list writes none.
        automation_enables: Vec<crate::automation::Param>,
        /// Count record timecode drop-frame: at 29.97, 59.94 and 119.88 (decision D47).
        /// It changes only while the project has no timelines.
        drop_frame: bool,
        /// Play fresh proxies in the preview. Export still reads the originals.
        use_proxies: bool,
        /// The timeline color space: every mix happens in it, and each export
        /// converts to its own colors (decision D50).
        timeline_colors: crate::model::TimelineColors,
        /// The output color space of exports; `same_as_timeline` follows the
        /// timeline color space.
        output_colors: crate::model::OutputColors,
        /// How the pictures of clips go into the frame of each timeline that
        /// uses the project's settings, for the clips that follow it: `crop`
        /// (at their own size, with no resizing), `fit` (the default), `fill`
        /// or `stretch`.
        scaling: crate::model::Scaling,
        /// The resize filter for scaled pictures on timelines that use the
        /// project's settings: `sharper` (the default), `smoother`, `bicubic`,
        /// `bilinear`, `box`, `lanczos`, `mitchell`, `nearest_neighbor`,
        /// `quadratic` or `sinc`.
        resize_filter: crate::model::ResizeFilter,
        /// The Retime Process of the clips that follow the project: `auto`
        /// (the default), `nearest`, `frame_blend`, `ai_fast`, `ai_slow` or
        /// `macos`. `auto` gives slow motion the AI of the computer that plays
        /// or exports, and Nearest to the rest.
        retime: crate::model::ProjectRetime,
        /// The upscaler for the media that follow the project:
        /// `auto` (the default: the scaler of macOS on macOS, `ai_fast`
        /// elsewhere), `macos`, `ai_slow`, `ai_fast` or `classic`.
        upscaler: crate::model::ProjectUpscaler,
        /// The render cache: `off` (the default), `smart` or `user`. It makes
        /// the parts that are slow to make in the background, for the viewer.
        render_cache: crate::model::RenderCache,
        /// Input LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the pictures
        /// of each clip go through just after their conversion into the timeline
        /// color space, in the viewer and in each export. A media item's own input
        /// LUT replaces it on that media's clips. Gaps, generators, titles and
        /// adjustment clips do not get it. A file that can't be read is refused,
        /// with the reason. An empty path clears it.
        input_lut: PathBuf,
        /// Output LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the whole
        /// timeline goes through after its subtitles, before each output's colors,
        /// in the viewer and in each export. A file that can't be read is refused,
        /// with the reason. An empty path clears it.
        output_lut: PathBuf,
        /// Video Monitor LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the
        /// monitored picture goes through after every other step. It is only for
        /// monitoring: no export, render cache or proxy gets it. The viewer of the
        /// Color page shows it while the Color Viewer LUT follows it. A file that
        /// can't be read is refused, with the reason. An empty path clears it.
        video_monitor_lut: PathBuf,
        /// Color Viewer LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the
        /// viewer of the Color page goes through after every other step, in place
        /// of the Video Monitor LUT. The other viewers and the exports do not get
        /// it. An empty path gives that viewer no LUT. A file that can't be read is
        /// refused, with the reason.
        color_viewer_lut: PathBuf,
        /// Scopes LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that the scopes
        /// read the picture through. Nothing else gets it. An empty path makes the
        /// scopes read the picture as it is, as in a new project. A file that
        /// can't be read is refused, with the reason.
        scopes_lut: PathBuf,
        /// The `start` and `end` that each new keyframe of a grade gets, each
        /// from 0 to 10. Usual: 1 and 1.
        dynamics_profile: crate::model::DynamicsProfile,
        /// The names of the node stack layers of each clip grade, layer 1
        /// first: 1 to 8 names, which give the number of layers. A shorter
        /// list keeps the grades of the layers that it drops. They do not act
        /// until a longer list gives them back. Usual: `["L1"]`.
        node_stack_layers: Vec<String>,
        /// The Target Loudness Level in LUFS, from -30 to 0: the loudness that
        /// the loudness meter shows as 0 LU. Usual: -23.
        target_loudness: f64,
        /// The scale of the loudness meter: `ebu9` (the usual: 18 LU under the
        /// target to 9 LU over it) or `ebu18` (36 LU under to 18 LU over).
        loudness_scale: crate::model::LoudnessScale,
        /// Apply Grades Using: how Apply Grade of a still gives its keyframes:
        /// `none` (the usual), `source_timecode` or `start_frames`.
        apply_keys: crate::model::ApplyKeys,
        /// Preserve Number Of Nodes, from 0 to 10: an applied grade keeps the
        /// nodes 1 to this number of each clip. Usual: 0.
        preserve_nodes: u8,
        /// Use labels on still export: include each still's label in exported
        /// filenames when non-empty. Usual: false.
        use_labels_on_still_export: bool,
        /// The names that the Version Name dialog offers, ten at most. Each
        /// name loses its spaces at its ends, and an empty name drops out.
        version_names: Vec<String>,
        /// The clips that come onto a timeline from now on use remote versions
        /// of their grades, not local versions.
        remote_versions: bool,
        /// Filler words of this project, per language code (`{"en": ["um",
        /// "uh"]}`): a list replaces the preferences' or built-in one for that
        /// language, `null` goes back to them.
        fillers: std::collections::BTreeMap<String, Option<Vec<String>>>,
        /// Project Camera Raw settings for CinemaDNG and Blackmagic RAW. Each
        /// value that is left out stays.
        camera_raw: Box<crate::camera_raw::ProjectCameraRawChange>,
        ;
        /// The Color Viewer LUT follows the Video Monitor LUT again, as in a new
        /// project. Not with `color_viewer_lut`.
        #[serde(default)]
        color_viewer_follows: bool,
        /// The scopes read the picture through the Video Monitor LUT. Not with
        /// `scopes_lut`.
        #[serde(default)]
        scopes_follow: bool,
        /// Download the models of the Retime Process and the upscaler that the
        /// timeline then uses, if this computer doesn't have them yet.
        #[serde(default)]
        download: bool,
    }
}

/// What Delete Render Cache deletes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CacheDelete {
    /// Every file of the render cache.
    All,
    /// The files without a frame of this timeline.
    Unused,
    /// The files with frames where the given clips show.
    Clips,
}

/// A half-open frame range `[start, end)` on the active timeline.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct FrameRange {
    /// Inclusive start frame (`start < end`).
    pub start: i64,
    /// Exclusive end frame.
    pub end: i64,
}

impl FrameRange {
    pub fn coalesce(mut ranges: Vec<Self>) -> Vec<Self> {
        ranges.retain(|r| r.start < r.end);
        ranges.sort_unstable();
        let mut out: Vec<Self> = Vec::with_capacity(ranges.len());
        for r in ranges {
            if let Some(last) = out.last_mut()
                && r.start <= last.end
            {
                last.end = last.end.max(r.end);
                continue;
            }
            out.push(r);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::FrameRange;

    #[test]
    fn frame_range_coalesce_merges_overlapping_adjacent_and_drops_empty() {
        let input = vec![
            FrameRange { start: 30, end: 40 },
            FrameRange { start: 10, end: 10 },
            FrameRange { start: 20, end: 15 },
            FrameRange { start: 5, end: 15 },
            FrameRange { start: 12, end: 20 },
            FrameRange { start: 20, end: 25 },
        ];
        assert_eq!(
            FrameRange::coalesce(input),
            vec![
                FrameRange { start: 5, end: 25 },
                FrameRange { start: 30, end: 40 },
            ]
        );
    }
}
