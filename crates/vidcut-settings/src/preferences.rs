use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use vidcut_base::error::{Error, Result};
use vidcut_project::model::{Media, PROXY_LONGEST, PrinterColor, STILL_LIMIT_SECS};
use vidcut_project::time::TimeSpec;

pub use vidcut_project::lookup::index::IndexColumn;
pub use vidcut_project::playback::ShuttleAudio;
pub use vidcut_project::render_cache::{CacheCodec, ProxyCodec, RenderCachePrefs};
pub use vidcut_project::scopes::{
    ChromaticityGamut, ChromaticityMode, HistogramMode, ParadeMode, Scope, ScopeScale, Scopes,
    ScopesPatch, VectorscopeTone, WaveformMode,
};

/// Everything a person may set for vidcut as a whole. Missing keys in the
/// file take their defaults: it is edited by hand too.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub appearance: Appearance,
    pub gpu: Gpu,
    pub player: Player,
    pub thumbnails: Thumbnails,
    pub cache: Cache,
    pub proxies: Proxies,
    pub render_cache: RenderCachePrefs,
    pub playback_files: PlaybackFiles,
    pub transcripts: Transcripts,
    pub services: Services,
    pub viewer: ViewerPrefs,
    pub editing: Editing,
    pub color: ColorPrefs,
    pub luts: LutPrefs,
    pub audio_plugins: AudioPluginPrefs,
    pub camera_raw: CameraRawPrefs,
    /// The key set that the keys in force come from (`keys.sets`). It is
    /// left out while vidcut's own keys are the set. `keys.use` and
    /// `keys.save` change it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_set: Option<String>,
    /// The keys in force that differ from vidcut's own keys, by action.
    /// `keys.list` names the actions. An empty list leaves an action with no
    /// key. An action that is not here has its default keys, less the keys
    /// that an action here has. `keys.set`, `keys.reset` and `keys.use`
    /// change them.
    #[schemars(with = "BTreeMap<String, Vec<String>>")]
    pub keys: crate::shortcuts::Custom,
    /// The name of the active Edit Index column layout (`index.layouts.use`).
    /// Left out for the default layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_layout: Option<String>,
    /// Saved Edit Index column layouts, by name (`index.layouts.*`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub index_layouts: BTreeMap<String, IndexColumnLayout>,
    /// Favorite items in the Effects Library and Effects Search, by item key
    /// (`effects.favorites`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub favorite_effects: Vec<String>,
}

/// A saved column layout of the Edit Index: the shown columns, in order, with
/// optional pixel widths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexColumnLayout {
    /// The shown columns, in order from left to right.
    pub columns: Vec<crate::preferences::IndexColumn>,
    /// Optional column widths in pixels, matching `columns`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widths: Vec<f32>,
}

impl IndexColumnLayout {
    pub fn check(&self, name: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Err(Error::usage("a column layout needs a name"));
        }
        if self.columns.is_empty() {
            return Err(Error::usage(format!(
                "column layout {name:?} must show at least one column"
            )));
        }
        for (i, c) in self.columns.iter().enumerate() {
            if self.columns[..i].contains(c) {
                return Err(Error::usage(format!(
                    "column layout {name:?} lists {} twice",
                    c.title()
                )));
            }
        }
        if !self.widths.is_empty() && self.widths.len() != self.columns.len() {
            return Err(Error::usage(format!(
                "column layout {name:?} widths count must match columns count"
            )));
        }
        for &w in &self.widths {
            if !w.is_finite() || !(20.0..=2000.0).contains(&w) {
                return Err(Error::usage(format!(
                    "column layout {name:?} width {w} must be from 20 to 2000"
                )));
            }
        }
        Ok(())
    }
}

pub const GLIDE_MOST_MS: u32 = 10_000;
pub const FAST_NUDGE_MOST: u32 = 1_000;
pub const PLAYHEAD_SHADOW_MOST: u32 = 1_000;
pub const ROLL_MOST_SECS: f64 = 60.0;

/// How edits go on this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Editing {
    /// How long a still lasts when it comes into the pool: seconds (`5s`) or
    /// frames of the project (`120f`), from a frame to 17 h 40 min. Stills
    /// already in the pool keep their length. Default `5s`.
    pub still_duration: TimeSpec,
    /// An edit of a compound clip puts the clips inside it on the timeline,
    /// in place of the compound clip. Default off.
    pub decompose_on_edit: bool,
    /// An edit makes a new audio track at the end for a sound track of the
    /// source whose row has no track. Off, it leaves that sound track out.
    /// Default on.
    pub create_tracks_on_edit: bool,
    /// Glide Time: how long a control of an audio track takes, in
    /// milliseconds, to go back to its automation in a pass of automation
    /// recording (Snap and Return). From 0 to 10000. Default 250.
    pub automation_glide_ms: u32,
    /// Fast Nudge length: how many frames Shift+, and Shift+. and the Trim
    /// Editor fast nudge buttons trim in one step. From 1 to 1000. Default 5.
    pub fast_nudge_frames: u32,
    /// Pre-roll time in seconds for Play Around. From 0 to 60. Default 2.
    pub pre_roll_secs: f64,
    /// Post-roll time in seconds for Play Around and Playback Post-Roll.
    /// From 0 to 60. Default 2.
    pub post_roll_secs: f64,
    /// Draw a tinted shadow around the timeline playhead. Default off.
    pub show_playhead_shadow: bool,
    /// Frames before the playhead covered by the playhead shadow. From 0 to
    /// 1000. Default 5.
    pub pre_playhead_shadow_frames: u32,
    /// Frames after the playhead covered by the playhead shadow. From 0 to
    /// 1000. Default 5.
    pub post_playhead_shadow_frames: u32,
    /// Opening the Edit page Trim Editor replaces both viewers with one wide
    /// viewer. Off, the Source Viewer stays open beside it. Default on.
    pub trim_editor_single_viewer: bool,
    /// Prioritize pasting to the timeline In and Out range on the Edit page:
    /// Cut and Copy act on the In to Out range on Auto Select tracks, and
    /// Paste and Paste Insert place at In trimmed to that length. Default off.
    pub prioritize_in_out_paste: bool,
}

impl Default for Editing {
    fn default() -> Self {
        Self {
            still_duration: TimeSpec::Seconds(5.0),
            decompose_on_edit: false,
            create_tracks_on_edit: true,
            automation_glide_ms: 250,
            fast_nudge_frames: 5,
            pre_roll_secs: 2.0,
            post_roll_secs: 2.0,
            show_playhead_shadow: false,
            pre_playhead_shadow_frames: 5,
            post_playhead_shadow_frames: 5,
            trim_editor_single_viewer: true,
            prioritize_in_out_paste: false,
        }
    }
}

/// The Color page on this computer. One printer point moves the Offset of a
/// channel by its Step Size times its Density Increment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ColorPrefs {
    /// Density Increment of red, green and blue. Default 1.
    pub printer_density: [f64; 3],
    /// Step Size of red, green and blue. Default 1.
    pub printer_step: [f64; 3],
    /// The node that becomes the current node when the Color page shows
    /// another grade: the grade of another clip, or the timeline grade.
    /// Default `last_adjusted`.
    pub switching_clips: SwitchingClips,
    /// Each corrector in the Node Editor shows the picture after it.
    /// Default on.
    pub show_thumbnails: bool,
    /// The thumbnails keep their picture while the timeline plays, and
    /// show the frame again when it stops. Default off.
    pub disable_thumbnail_refresh: bool,
    /// Use the earlier Lift and Gain method on the Color page Auto
    /// Color controls (`A` button, Color > Auto Color and scripts without
    /// `tool`). Default off.
    pub use_legacy_auto_color: bool,
}

impl Default for ColorPrefs {
    fn default() -> Self {
        Self {
            printer_density: [1.0; 3],
            printer_step: [1.0; 3],
            switching_clips: SwitchingClips::LastAdjusted,
            show_thumbnails: true,
            disable_thumbnail_refresh: false,
            use_legacy_auto_color: false,
        }
    }
}

/// The node that becomes current in the grade that the Color page shows
/// next (`color.switching_clips`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchingClips {
    /// The node that was current when that grade was shown last. Node 1
    /// in a grade that this run of the GUI did not show before.
    #[default]
    LastAdjusted,
    /// The corrector with the lowest number.
    First,
    /// The corrector with the highest number.
    Last,
    /// The node with the number of the current node of the grade before.
    /// When the grade has no such node, as `last_adjusted`.
    Same,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ColorPrefsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer_density: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer_step: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switching_clips: Option<SwitchingClips>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_thumbnails: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disable_thumbnail_refresh: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_legacy_auto_color: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditingPatch {
    /// Seconds (`5s`) or frames (`120f`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still_duration: Option<TimeSpec>,
    /// On or off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decompose_on_edit: Option<bool>,
    /// On or off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_tracks_on_edit: Option<bool>,
    /// Milliseconds, from 0 to 10000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_glide_ms: Option<u32>,
    /// Frames, from 1 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_nudge_frames: Option<u32>,
    /// Seconds, from 0 to 60.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_roll_secs: Option<f64>,
    /// Seconds, from 0 to 60.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_roll_secs: Option<f64>,
    /// On or off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_playhead_shadow: Option<bool>,
    /// Frames, from 0 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_playhead_shadow_frames: Option<u32>,
    /// Frames, from 0 to 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_playhead_shadow_frames: Option<u32>,
    /// On or off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_editor_single_viewer: Option<bool>,
    /// On or off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prioritize_in_out_paste: Option<bool>,
}

/// Viewer framing and safe-area guides (decision D90). They draw only in the
/// viewer. An export never shows them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ViewerPrefs {
    pub guides: Guides,
    /// The viewer shows Upscale: where it enlarges a picture of a media
    /// item with Upscale, it uses a sharper upscaler. Off by default, as
    /// it costs playback speed.
    pub upscale: bool,
    pub scopes: Scopes,
}

/// Framing and safe-area overlay choices for the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Guides {
    /// Framing guides (aspect crops) are drawn when this is on.
    pub enabled: bool,
    /// Which aspect crop the framing guides use. `default` is the timeline's
    /// own aspect.
    pub framing: Framing,
    /// The outer boundary of the framing box. Default uses the picture.
    pub extents: bool,
    /// Action safe: 93% of the extents width and height (decision D90).
    pub action: bool,
    /// Title safe: 90% of the extents width and height (decision D90).
    pub title: bool,
    /// Horizontal and vertical center lines of the extents.
    pub center: bool,
}

impl Default for Guides {
    fn default() -> Self {
        Self {
            enabled: false,
            framing: Framing::Default,
            extents: false,
            action: false,
            title: false,
            center: false,
        }
    }
}

const ACTION_SAFE: f32 = 0.93;

const TITLE_SAFE: f32 = 0.90;

/// Aspect ratio for a framing guide. `Default` is the project's frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Framing {
    #[default]
    #[serde(rename = "default")]
    Default,
    #[serde(rename = "social_1_1")]
    Social1_1,
    #[serde(rename = "social_4_5")]
    Social4_5,
    #[serde(rename = "social_9_16")]
    Social9_16,
    #[serde(rename = "social_1_91")]
    Social1_91,
    #[serde(rename = "social_16_9")]
    Social16_9,
    #[serde(rename = "broadcast_1_33")]
    Broadcast1_33,
    #[serde(rename = "broadcast_1_66")]
    Broadcast1_66,
    #[serde(rename = "broadcast_1_77")]
    Broadcast1_77,
    #[serde(rename = "broadcast_1_85")]
    Broadcast1_85,
    #[serde(rename = "broadcast_2_35")]
    Broadcast2_35,
}

impl Framing {
    pub(crate) fn aspect(self) -> Option<f32> {
        Some(match self {
            Self::Default => return None,
            Self::Social1_1 => 1.0,
            Self::Social4_5 => 4.0 / 5.0,
            Self::Social9_16 => 9.0 / 16.0,
            Self::Social1_91 => 1.91,
            Self::Social16_9 => 16.0 / 9.0,
            Self::Broadcast1_33 => 1.33,
            Self::Broadcast1_66 => 1.66,
            Self::Broadcast1_77 => 1.77,
            Self::Broadcast1_85 => 1.85,
            Self::Broadcast2_35 => 2.35,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuideBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl GuideBox {
    pub fn from_size(w: f32, h: f32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w,
            h,
        }
    }

    fn fit_aspect(self, aspect: f32) -> Self {
        let outer = self.w / self.h.max(1e-6);
        if outer > aspect {
            let h = self.h;
            let w = h * aspect;
            Self {
                x: self.x + (self.w - w) * 0.5,
                y: self.y,
                w,
                h,
            }
        } else {
            let w = self.w;
            let h = w / aspect.max(1e-6);
            Self {
                x: self.x,
                y: self.y + (self.h - h) * 0.5,
                w,
                h,
            }
        }
    }

    fn inset_fraction(self, fraction: f32) -> Self {
        let w = self.w * fraction;
        let h = self.h * fraction;
        Self {
            x: self.x + (self.w - w) * 0.5,
            y: self.y + (self.h - h) * 0.5,
            w,
            h,
        }
    }

    pub(crate) fn center(self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuideOverlay {
    pub frame: GuideBox,
    pub crop: bool,
    pub extents: Option<GuideBox>,
    pub action: Option<GuideBox>,
    pub title: Option<GuideBox>,
    pub center: Option<(f32, f32)>,
}

/// Patch for [`Guides`]: omitted fields stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GuidesPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<Framing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extents: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<bool>,
}

impl GuidesPatch {
    pub(crate) fn is_empty(&self) -> bool {
        self.enabled.is_none()
            && self.framing.is_none()
            && self.extents.is_none()
            && self.action.is_none()
            && self.title.is_none()
            && self.center.is_none()
    }
}

impl Guides {
    pub(crate) fn patched(self, patch: &GuidesPatch) -> Self {
        Self {
            enabled: patch.enabled.unwrap_or(self.enabled),
            framing: patch.framing.unwrap_or(self.framing),
            extents: patch.extents.unwrap_or(self.extents),
            action: patch.action.unwrap_or(self.action),
            title: patch.title.unwrap_or(self.title),
            center: patch.center.unwrap_or(self.center),
        }
    }

    pub fn applied(self, patch: &GuidesPatch) -> Self {
        if patch.is_empty() {
            return Self {
                enabled: !self.enabled,
                ..self
            };
        }
        self.patched(patch)
    }

    pub fn overlay(self, picture: GuideBox) -> Option<GuideOverlay> {
        if !(picture.w > 0.0 && picture.h > 0.0) {
            return None;
        }
        let frame = match self.framing.aspect() {
            Some(aspect) => picture.fit_aspect(aspect),
            None => picture,
        };
        let crop = self.enabled
            && ((picture.w - frame.w).abs() > 0.5 || (picture.h - frame.h).abs() > 0.5);
        let extents = self.extents.then_some(frame);
        let action = self.action.then(|| frame.inset_fraction(ACTION_SAFE));
        let title = self.title.then(|| frame.inset_fraction(TITLE_SAFE));
        let center = self.center.then(|| frame.center());
        if !crop && extents.is_none() && action.is_none() && title.is_none() && center.is_none() {
            return None;
        }
        Some(GuideOverlay {
            frame,
            crop,
            extents,
            action,
            title,
            center,
        })
    }
}

/// Patch for [`ViewerPrefs`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViewerPrefsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guides: Option<GuidesPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upscale: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<ScopesPatch>,
}

/// The paid speech services, xAI and Google. A key comes from the
/// environment (`XAI_API_KEY`, `GEMINI_API_KEY`), else the system's keychain
/// (`services.set_key`); it is never kept in this file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Services {
    /// The GUI asks before audio is sent to xAI.
    pub ask_xai: bool,
    /// The GUI asks before audio is sent to Google.
    pub ask_google: bool,
}

impl Default for Services {
    fn default() -> Self {
        Self {
            ask_xai: true,
            ask_google: true,
        }
    }
}

/// Transcripts: the filler words the Transcription window marks and Delete
/// Filler Words takes out, per language code (`en`, `fi`), each list in place
/// of the built-in one for that language. A project's own list goes before
/// these.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Transcripts {
    pub fillers: BTreeMap<String, Vec<String>>,
}

/// How the GUI looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    /// The theme, by name: a built-in one (`classic`, the default, `native`,
    /// light or dark as the computer is set, `omarchy`, which follows the
    /// current Omarchy theme, `starship`, `neon`, `cybertruck`, `midnight`,
    /// `studio`, `native-dark`, `native-light`) or a theme file's in the
    /// themes folder. A path to a `.toml` file copies it into that folder
    /// and uses it.
    pub theme: String,
    /// Lock panel dividers and prevent accidental workspace rearrangements.
    pub layout_locked: bool,
    /// Name of the active saved workspace layout preset, if any.
    pub active_layout: String,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: "classic".into(),
            layout_locked: false,
            active_layout: String::new(),
        }
    }
}

fn default_shuttle_ramp() -> bool {
    true
}

fn default_shuttle_step() -> f64 {
    2.0
}

/// The viewer's player: memory for the decoded pictures it keeps around
/// the playhead (more memory, fewer waits: stepping and playing back
/// through files with keyframes far apart decode less again), and where
/// its sound plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Player {
    /// Memory for pictures, titles and subtitles in MB. `0` (the default):
    /// the larger of 1 GB and half the computer's memory.
    pub memory_mb: u64,
    /// Video memory for pictures the GPU decoded and keeps there, in MB.
    /// `0` (the default): half the memory the system reports for the GPU
    /// that decodes them (its dedicated video memory on Windows, a discrete
    /// GPU's largest device-local Vulkan heap on Linux), and at least 1 GB.
    /// On Apple silicon, where the GPU's memory is the computer's, `0`
    /// counts them in `memory_mb` instead.
    pub video_memory_mb: u64,
    /// The audio device the player plays on, by its id (`vidcut doctor`
    /// lists them as `audio_outputs`). Empty (the default): the system's
    /// default device, which it plays on also while the chosen one isn't
    /// there.
    pub audio_device: String,
    /// How audio is stretched when shuttling away from `1x` speed.
    pub shuttle_audio: ShuttleAudio,
    /// Holding `J` or `L` alone ramps shuttle speed continuously after 0.5 s
    /// and returns to the prior speed on release.
    #[serde(default = "default_shuttle_ramp")]
    pub shuttle_ramp: bool,
    /// Factor applied on each tap of `J` or `L` (`1.25` to `8.0`, default `2.0`).
    #[serde(default = "default_shuttle_step")]
    pub shuttle_step: f64,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            memory_mb: 0,
            video_memory_mb: 0,
            audio_device: String::new(),
            shuttle_audio: ShuttleAudio::default(),
            shuttle_ramp: default_shuttle_ramp(),
            shuttle_step: default_shuttle_step(),
        }
    }
}

/// The graphics card's share of the work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Gpu {
    /// Use the GPU to decode, scale and encode: in the preview, exports and
    /// proxies. It also finds people and vehicles, measures the shake and
    /// transcribes. Off, all of it runs on the CPU, even when an export
    /// names a GPU encoder.
    pub acceleration: bool,
    /// While `acceleration` is on, decode H.264, HEVC, AV1 and VP9 on the
    /// GPU in the viewer, exports and proxies, and all but H.264 in the
    /// timeline's pictures. Off, the CPU decodes and scales them and the
    /// GPU only encodes, which is faster where the GPU is small and the CPU
    /// large.
    pub decoding: bool,
    /// The GPU that decodes and encodes, by its id (`preferences.get` lists
    /// them as `gpus`): its PCI vendor and device ids and its slot, the
    /// same on every system the computer starts. Empty (the default): NVIDIA's
    /// when there is one, else the first other; also while the chosen one
    /// isn't there.
    pub device: String,
}

impl Default for Gpu {
    fn default() -> Self {
        Self {
            acceleration: true,
            decoding: true,
            device: String::new(),
        }
    }
}

/// The Media tab's thumbnails and the timeline's filmstrip pictures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Thumbnails {
    /// Keep thumbnails on disk (`~/.cache/vidcut/thumbs`), so a project
    /// opens with them shown instead of decoding every clip again. They
    /// count toward `cache`'s limit.
    pub disk_cache: bool,
}

impl Default for Thumbnails {
    fn default() -> Self {
        Self { disk_cache: true }
    }
}

/// What vidcut keeps in its cache dir and can make again: thumbnails,
/// waveforms, the measurements of media, compiled shaders, decoder test
/// clips, and proxies kept there. Past the limit, the least recently used
/// files go first. Speech models, paid replies and transcripts stay and
/// don't count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Cache {
    /// What sets the limit: `percent` (the default) or `gb`. Either way the
    /// cache shrinks to keep 10% of its disk free.
    pub limit: CacheLimit,
    /// The limit as a share of the disk the cache dir is on: 1 to 100
    /// percent.
    pub percent: u32,
    /// The limit in GB, at least 1; needed when `limit` is `gb`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gb: Option<u64>,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            limit: CacheLimit::Percent,
            percent: 10,
            gb: None,
        }
    }
}

/// The LUTs that the menus list: the `.cube`, `.vlt`, `.clf` and `.xml` files
/// in vidcut's LUT folder (`luts.list` names it) and in these folders, with
/// their subfolders.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LutPrefs {
    /// More folders of LUTs, each an absolute path. Empty (the default):
    /// vidcut's LUT folder only.
    pub folders: Vec<PathBuf>,
}

/// Audio plugin hosting preferences: enabled formats, extra scan folders,
/// disabled plugin ids and category overrides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AudioPluginPrefs {
    /// Scan and load VST3 audio plugins. Default on.
    pub vst3: bool,
    /// Scan and load macOS Audio Unit plugins. Default on.
    pub au: bool,
    /// Scan and load CLAP audio plugins. Default on.
    pub clap: bool,
    /// Extra folders to scan for audio plugins, each an absolute path.
    pub folders: Vec<PathBuf>,
    /// Plugin ids disabled by the user in Preferences.
    pub disabled: Vec<String>,
    /// Category overrides keyed by plugin id.
    pub categories: BTreeMap<String, String>,
}

impl Default for AudioPluginPrefs {
    fn default() -> Self {
        Self {
            vst3: true,
            au: true,
            clap: true,
            folders: Vec::new(),
            disabled: Vec::new(),
            categories: BTreeMap::new(),
        }
    }
}

/// Camera Raw decoding paths on this computer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CameraRawPrefs {
    /// Path to the Blackmagic RAW SDK library or its folder. Empty (the
    /// default) searches the environment and standard SDK locations.
    pub braw_sdk: PathBuf,
}

/// What sets the cache's limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CacheLimit {
    /// `percent` of the disk.
    #[default]
    Percent,
    /// `gb`.
    Gb,
}

/// Playback proxies (decision D41): which media the running app makes them
/// for by itself, and their size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Proxies {
    /// While a project plays proxies, the running app makes them for the
    /// media these rules pick: those imported, the pool's when proxies are
    /// turned on, and again for any whose proxy file is gone.
    pub auto: bool,
    /// Image sequences get one.
    pub image_sequences: bool,
    /// Videos with more pixels than this get one: `[width, height]`.
    pub larger_than: [u32; 2],
    /// Videos whose file averages more than this many Mb/s get one.
    pub above_mbps: u32,
    /// The longest side of a proxy in pixels, even, from 16 to 7680.
    pub size: u32,
    /// The codec proxies are made with.
    pub codec: ProxyCodec,
}

/// Where this computer keeps the files that it makes for a project: the
/// proxies and the render cache that it plays, and the pictures of the
/// Gallery's stills.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PlaybackFiles {
    /// A folder in the project's folder, or an absolute path. Empty, the
    /// default, is the project's folder. Proxies go to `proxies` in it, the
    /// render cache to `render-cache`, and the pictures of stills to
    /// `stills`. Every project shares an absolute one, so a file or a part
    /// used in several projects is made once; with a project on a network
    /// drive, they can stay on a local disk. A project names its proxies
    /// and the pictures of its stills by file, and each computer looks for
    /// them in its own folder: after a change, move the files there. Proxies
    /// can also be made again. Outside the cache dir, these files do not
    /// count in `cache`.
    pub folder: PathBuf,
    /// The folder of the render cache: a folder in the project's folder, or
    /// an absolute path. Empty, the default, is `render-cache` in `folder`.
    pub render_cache: PathBuf,
}

const PROXIES_FOLDER: &str = "proxies";
const RENDER_CACHE_FOLDER: &str = "render-cache";

impl PlaybackFiles {
    pub fn proxies_in(&self, project_dir: &Path) -> PathBuf {
        project_dir.join(&self.folder).join(PROXIES_FOLDER)
    }

    pub fn stills_in(&self, project_dir: &Path) -> PathBuf {
        project_dir
            .join(&self.folder)
            .join(vidcut_project::sources::STILLS_FOLDER)
    }

    pub fn render_cache_in(&self, project_dir: &Path) -> PathBuf {
        match self.render_cache.as_os_str().is_empty() {
            true => project_dir.join(&self.folder).join(RENDER_CACHE_FOLDER),
            false => project_dir.join(&self.render_cache),
        }
    }
}

impl Default for Proxies {
    fn default() -> Self {
        Self {
            auto: true,
            image_sequences: true,
            larger_than: [3840, 2160],
            above_mbps: 150,
            size: PROXY_LONGEST,
            codec: ProxyCodec::Auto,
        }
    }
}

impl Proxies {
    pub fn wants(&self, m: &Media) -> bool {
        let Some(v) = m.info.video.as_ref().filter(|v| !v.still) else {
            return false;
        };
        if m.sequence.is_some() && self.image_sequences {
            return true;
        }
        let [w, h] = self.larger_than;
        if u64::from(v.width) * u64::from(v.height) > u64::from(w) * u64::from(h) {
            return true;
        }
        let secs = m.info.duration;
        m.sequence.is_none()
            && secs > 0.0
            && m.size as f64 * 8.0 / secs / 1e6 > f64::from(self.above_mbps)
    }
}

/// Changes to the preferences: what is left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreferencesPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<AppearancePatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<GpuPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<PlayerPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnails: Option<ThumbnailsPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CachePatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxies: Option<ProxiesPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_cache: Option<RenderCachePatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback_files: Option<PlaybackFilesPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcripts: Option<TranscriptsPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub services: Option<ServicesPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer: Option<ViewerPrefsPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editing: Option<EditingPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorPrefsPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub luts: Option<LutPrefsPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_plugins: Option<AudioPluginPrefsPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_raw: Option<CameraRawPrefsPatch>,
    /// Favorite items in the Effects Library and Effects Search. Replaces the
    /// previous list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite_effects: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioPluginPrefsPatch {
    /// Enable or disable VST3 audio plugins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vst3: Option<bool>,
    /// Enable or disable macOS Audio Unit plugins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub au: Option<bool>,
    /// Enable or disable CLAP audio plugins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clap: Option<bool>,
    /// Extra scan folders, each an absolute path. Replaces the previous list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<PathBuf>>,
    /// Disabled plugin ids. Replaces the previous list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<Vec<String>>,
    /// Category overrides keyed by plugin id. Replaces the previous map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub categories: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraRawPrefsPatch {
    /// Path to the Blackmagic RAW SDK library or folder. An empty path
    /// restores automatic search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub braw_sdk: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LutPrefsPatch {
    /// The whole list of more folders of LUTs, each an absolute path, in
    /// place of the one before. An empty list removes them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<PathBuf>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServicesPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_xai: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_google: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptsPatch {
    /// Filler words per language code: a list replaces that language's,
    /// `null` goes back to the built-in one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fillers: Option<BTreeMap<String, Option<Vec<String>>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppearancePatch {
    /// A theme's name, or a path to a theme file to import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_locked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_layout: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GpuPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceleration: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoding: Option<bool>,
    /// A GPU's id, or empty for the automatic one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlayerPatch {
    /// `0` (automatic) or at least 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    /// `0` (automatic) or at least 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_memory_mb: Option<u64>,
    /// A device's id, or empty for the system's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shuttle_audio: Option<ShuttleAudio>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shuttle_ramp: Option<bool>,
    /// `1.25` to `8.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shuttle_step: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProxiesPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_sequences: Option<bool>,
    /// `[width, height]`, each at least 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub larger_than: Option<[u32; 2]>,
    /// At least 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above_mbps: Option<u32>,
    /// Even, from 16 to 7680.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<ProxyCodec>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaybackFilesPatch {
    /// A folder in the project's folder, or an absolute path. Empty is the
    /// project's folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    /// A folder in the project's folder, or an absolute path. Empty is
    /// `render-cache` in `folder`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_cache: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderCachePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<bool>,
    /// From 1 to 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transitions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composites: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<CacheCodec>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThumbnailsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_cache: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CachePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<CacheLimit>,
    /// 1 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u32>,
    /// At least 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gb: Option<u64>,
}

pub fn path() -> PathBuf {
    vidcut_system::dirs::config().join("preferences.toml")
}

pub fn set_fillers(
    lists: &mut BTreeMap<String, Vec<String>>,
    changes: &BTreeMap<String, Option<Vec<String>>>,
) -> Result<()> {
    for (language, words) in changes {
        let language = language.trim().to_lowercase();
        if language.is_empty() {
            return Err(Error::usage(
                "filler words need a language code, such as `en`",
            ));
        }
        match words {
            Some(words) => {
                let words = vidcut_project::transcript::filler_list(words).map_err(Error::usage)?;
                lists.insert(language, words);
            }
            None => {
                lists.remove(&language);
            }
        }
    }
    Ok(())
}

impl PreferencesPatch {
    pub fn from_pairs(pairs: &[String]) -> Result<Self> {
        let mut root = Value::Object(Default::default());
        for pair in pairs {
            let (path, raw) = pair
                .split_once('=')
                .ok_or_else(|| Error::usage(format!("{pair:?}: expected key=value")))?;
            let value = serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.into()));
            let keys: Vec<&str> = path.split('.').collect();
            let (last, groups) = keys.split_last().expect("split gives one key at least");
            let mut node = &mut root;
            for key in groups {
                node = node
                    .as_object_mut()
                    .ok_or_else(|| Error::usage(format!("{path}: {key} is not a group")))?
                    .entry(*key)
                    .or_insert_with(|| Value::Object(Default::default()));
            }
            node.as_object_mut()
                .ok_or_else(|| Error::usage(format!("{path}: not a group")))?
                .insert((*last).to_string(), value);
        }
        serde_json::from_value(root).map_err(|e| Error::usage(format!("preferences: {e}")))
    }
}

impl Preferences {
    pub fn patched(&self, patch: &PreferencesPatch) -> Result<Self> {
        let mut p = self.clone();
        if let Some(a) = &patch.appearance {
            if let Some(t) = &a.theme {
                p.appearance.theme = t.clone();
            }
            p.appearance.layout_locked = a.layout_locked.unwrap_or(p.appearance.layout_locked);
            if let Some(l) = &a.active_layout {
                p.appearance.active_layout = l.clone();
            }
        }
        if let Some(g) = &patch.gpu {
            p.gpu.acceleration = g.acceleration.unwrap_or(p.gpu.acceleration);
            p.gpu.decoding = g.decoding.unwrap_or(p.gpu.decoding);
            if let Some(d) = &g.device {
                p.gpu.device = d.clone();
            }
        }
        if let Some(x) = &patch.player {
            p.player.memory_mb = x.memory_mb.unwrap_or(p.player.memory_mb);
            p.player.video_memory_mb = x.video_memory_mb.unwrap_or(p.player.video_memory_mb);
            if let Some(d) = &x.audio_device {
                p.player.audio_device = d.clone();
            }
            p.player.shuttle_audio = x.shuttle_audio.unwrap_or(p.player.shuttle_audio);
            p.player.shuttle_ramp = x.shuttle_ramp.unwrap_or(p.player.shuttle_ramp);
            p.player.shuttle_step = x.shuttle_step.unwrap_or(p.player.shuttle_step);
        }
        if let Some(v) = patch.thumbnails.as_ref().and_then(|t| t.disk_cache) {
            p.thumbnails.disk_cache = v;
        }
        if let Some(x) = &patch.cache {
            let c = &mut p.cache;
            c.limit = x.limit.unwrap_or(c.limit);
            c.percent = x.percent.unwrap_or(c.percent);
            c.gb = x.gb.or(c.gb);
        }
        if let Some(x) = &patch.proxies {
            let p = &mut p.proxies;
            p.auto = x.auto.unwrap_or(p.auto);
            p.image_sequences = x.image_sequences.unwrap_or(p.image_sequences);
            p.larger_than = x.larger_than.unwrap_or(p.larger_than);
            p.above_mbps = x.above_mbps.unwrap_or(p.above_mbps);
            p.size = x.size.unwrap_or(p.size);
            p.codec = x.codec.unwrap_or(p.codec);
        }
        if let Some(x) = &patch.playback_files {
            let f = &mut p.playback_files;
            if let Some(folder) = &x.folder {
                f.folder = folder.clone();
            }
            if let Some(folder) = &x.render_cache {
                f.render_cache = folder.clone();
            }
        }
        if let Some(x) = &patch.render_cache {
            let r = &mut p.render_cache;
            r.background = x.background.unwrap_or(r.background);
            r.after_secs = x.after_secs.unwrap_or(r.after_secs);
            r.transitions = x.transitions.unwrap_or(r.transitions);
            r.composites = x.composites.unwrap_or(r.composites);
            r.ai = x.ai.unwrap_or(r.ai);
            r.codec = x.codec.unwrap_or(r.codec);
        }
        if let Some(fillers) = patch.transcripts.as_ref().and_then(|t| t.fillers.as_ref()) {
            set_fillers(&mut p.transcripts.fillers, fillers)?;
        }
        if let Some(x) = &patch.services {
            let s = &mut p.services;
            s.ask_xai = x.ask_xai.unwrap_or(s.ask_xai);
            s.ask_google = x.ask_google.unwrap_or(s.ask_google);
        }
        if let Some(g) = patch.viewer.as_ref().and_then(|v| v.guides.as_ref()) {
            p.viewer.guides = p.viewer.guides.patched(g);
        }
        if let Some(on) = patch.viewer.as_ref().and_then(|v| v.upscale) {
            p.viewer.upscale = on;
        }
        if let Some(s) = patch.viewer.as_ref().and_then(|v| v.scopes.as_ref()) {
            p.viewer.scopes = p.viewer.scopes.patched(s);
        }
        if let Some(x) = &patch.editing {
            let e = &mut p.editing;
            if let Some(d) = &x.still_duration {
                e.still_duration = d.clone();
            }
            e.decompose_on_edit = x.decompose_on_edit.unwrap_or(e.decompose_on_edit);
            e.create_tracks_on_edit = x.create_tracks_on_edit.unwrap_or(e.create_tracks_on_edit);
            e.automation_glide_ms = x.automation_glide_ms.unwrap_or(e.automation_glide_ms);
            e.fast_nudge_frames = x.fast_nudge_frames.unwrap_or(e.fast_nudge_frames);
            e.pre_roll_secs = x.pre_roll_secs.unwrap_or(e.pre_roll_secs);
            e.post_roll_secs = x.post_roll_secs.unwrap_or(e.post_roll_secs);
            e.show_playhead_shadow = x.show_playhead_shadow.unwrap_or(e.show_playhead_shadow);
            e.pre_playhead_shadow_frames = x
                .pre_playhead_shadow_frames
                .unwrap_or(e.pre_playhead_shadow_frames);
            e.post_playhead_shadow_frames = x
                .post_playhead_shadow_frames
                .unwrap_or(e.post_playhead_shadow_frames);
            e.trim_editor_single_viewer = x
                .trim_editor_single_viewer
                .unwrap_or(e.trim_editor_single_viewer);
            e.prioritize_in_out_paste = x
                .prioritize_in_out_paste
                .unwrap_or(e.prioritize_in_out_paste);
        }
        if let Some(x) = &patch.color {
            let c = &mut p.color;
            c.printer_density = x.printer_density.unwrap_or(c.printer_density);
            c.printer_step = x.printer_step.unwrap_or(c.printer_step);
            c.switching_clips = x.switching_clips.unwrap_or(c.switching_clips);
            c.show_thumbnails = x.show_thumbnails.unwrap_or(c.show_thumbnails);
            c.disable_thumbnail_refresh =
                (x.disable_thumbnail_refresh).unwrap_or(c.disable_thumbnail_refresh);
            c.use_legacy_auto_color = (x.use_legacy_auto_color).unwrap_or(c.use_legacy_auto_color);
        }
        if let Some(folders) = patch.luts.as_ref().and_then(|l| l.folders.as_ref()) {
            p.luts.folders = folders.clone();
        }
        if let Some(ap) = &patch.audio_plugins {
            p.audio_plugins.vst3 = ap.vst3.unwrap_or(p.audio_plugins.vst3);
            p.audio_plugins.au = ap.au.unwrap_or(p.audio_plugins.au);
            p.audio_plugins.clap = ap.clap.unwrap_or(p.audio_plugins.clap);
            if let Some(folders) = &ap.folders {
                p.audio_plugins.folders = folders.clone();
            }
            if let Some(disabled) = &ap.disabled {
                p.audio_plugins.disabled = disabled.clone();
            }
            if let Some(categories) = &ap.categories {
                p.audio_plugins.categories = categories.clone();
            }
        }
        if let Some(sdk) = patch.camera_raw.as_ref().and_then(|c| c.braw_sdk.as_ref()) {
            p.camera_raw.braw_sdk = sdk.clone();
        }
        if let Some(favs) = &patch.favorite_effects {
            let mut clean = Vec::new();
            for key in favs {
                let key = key.trim().to_string();
                if !clean.contains(&key) {
                    clean.push(key);
                }
            }
            p.favorite_effects = clean;
        }
        p.check()?;
        Ok(p)
    }

    pub fn check(&self) -> Result<()> {
        crate::shortcuts::Bindings::of(&self.keys)?;
        for (key, values) in [
            ("color.printer_density", self.color.printer_density),
            ("color.printer_step", self.color.printer_step),
        ] {
            if !values.iter().all(|v| v.is_finite()) {
                return Err(Error::usage(format!("{key} must be three numbers")));
            }
        }
        match self.editing.still_duration {
            TimeSpec::Frames(n) if n > 0 => {}
            TimeSpec::Seconds(s) if s > 0.0 && s <= STILL_LIMIT_SECS => {}
            _ => {
                return Err(Error::usage(
                    "editing.still_duration: seconds or frames, from a frame to 17 h 40 min",
                ));
            }
        }
        if self.editing.automation_glide_ms > GLIDE_MOST_MS {
            return Err(Error::usage(format!(
                "editing.automation_glide_ms must be from 0 to {GLIDE_MOST_MS}"
            )));
        }
        if !(1..=FAST_NUDGE_MOST).contains(&self.editing.fast_nudge_frames) {
            return Err(Error::usage(format!(
                "editing.fast_nudge_frames must be from 1 to {FAST_NUDGE_MOST}"
            )));
        }
        for (key, secs) in [
            ("editing.pre_roll_secs", self.editing.pre_roll_secs),
            ("editing.post_roll_secs", self.editing.post_roll_secs),
        ] {
            if !secs.is_finite() || !(0.0..=ROLL_MOST_SECS).contains(&secs) {
                return Err(Error::usage(format!(
                    "{key} must be from 0 to {ROLL_MOST_SECS}"
                )));
            }
        }
        for (key, frames) in [
            (
                "editing.pre_playhead_shadow_frames",
                self.editing.pre_playhead_shadow_frames,
            ),
            (
                "editing.post_playhead_shadow_frames",
                self.editing.post_playhead_shadow_frames,
            ),
        ] {
            if frames > PLAYHEAD_SHADOW_MOST {
                return Err(Error::usage(format!(
                    "{key} must be from 0 to {PLAYHEAD_SHADOW_MOST}"
                )));
            }
        }
        for (key, mb) in [
            ("player.memory_mb", self.player.memory_mb),
            ("player.video_memory_mb", self.player.video_memory_mb),
        ] {
            if (1..64).contains(&mb) {
                return Err(Error::usage(format!(
                    "{key} must be 0 (automatic) or at least 64"
                )));
            }
        }
        let c = &self.cache;
        if !(1..=100).contains(&c.percent) {
            return Err(Error::usage("cache.percent must be from 1 to 100"));
        }
        if c.gb == Some(0) {
            return Err(Error::usage("cache.gb must be at least 1"));
        }
        if c.limit == CacheLimit::Gb && c.gb.is_none() {
            return Err(Error::usage("cache.limit is gb: set cache.gb too"));
        }
        if !(1..=30).contains(&self.render_cache.after_secs) {
            return Err(Error::usage("render_cache.after_secs must be from 1 to 30"));
        }
        let sc = &self.viewer.scopes;
        for (key, v) in [
            ("viewer.scopes.waveform_brightness", sc.waveform_brightness),
            ("viewer.scopes.waveform_graticule", sc.waveform_graticule),
            ("viewer.scopes.parade_brightness", sc.parade_brightness),
            ("viewer.scopes.parade_graticule", sc.parade_graticule),
            (
                "viewer.scopes.vectorscope_brightness",
                sc.vectorscope_brightness,
            ),
            (
                "viewer.scopes.vectorscope_graticule",
                sc.vectorscope_graticule,
            ),
            ("viewer.scopes.vectorscope_low", sc.vectorscope_low),
            ("viewer.scopes.vectorscope_high", sc.vectorscope_high),
            ("viewer.scopes.histogram_gain", sc.histogram_gain),
            ("viewer.scopes.histogram_graticule", sc.histogram_graticule),
            (
                "viewer.scopes.chromaticity_brightness",
                sc.chromaticity_brightness,
            ),
            (
                "viewer.scopes.chromaticity_graticule",
                sc.chromaticity_graticule,
            ),
        ] {
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return Err(Error::usage(format!("{key} must be from 0 to 1")));
            }
        }
        if sc.vectorscope_low > sc.vectorscope_high {
            return Err(Error::usage(
                "viewer.scopes.vectorscope_low must be at most vectorscope_high",
            ));
        }
        let x = &self.proxies;
        if x.larger_than.contains(&0) {
            return Err(Error::usage(
                "proxies.larger_than needs a width and height of at least 1",
            ));
        }
        if x.above_mbps == 0 {
            return Err(Error::usage("proxies.above_mbps must be at least 1"));
        }
        if !(16..=7680).contains(&x.size) || !x.size.is_multiple_of(2) {
            return Err(Error::usage("proxies.size must be even, from 16 to 7680"));
        }
        let f = &self.playback_files;
        if !self.player.shuttle_step.is_finite()
            || !(1.25..=8.0).contains(&self.player.shuttle_step)
        {
            return Err(Error::usage("player.shuttle_step must be from 1.25 to 8"));
        }
        for (key, folder) in [
            ("playback_files.folder", &f.folder),
            ("playback_files.render_cache", &f.render_cache),
        ] {
            if folder.starts_with("~") {
                return Err(Error::usage(format!(
                    "{key}: write the home folder out; `~` is not expanded"
                )));
            }
        }
        for (i, folder) in self.luts.folders.iter().enumerate() {
            if !folder.is_absolute() {
                return Err(Error::usage(format!(
                    "luts.folders: {} is not an absolute path; `~` is not expanded",
                    folder.display()
                )));
            }
            if self.luts.folders[..i].contains(folder) {
                return Err(Error::usage(format!(
                    "luts.folders: {} is in the list twice",
                    folder.display()
                )));
            }
        }
        for (i, folder) in self.audio_plugins.folders.iter().enumerate() {
            if !folder.is_absolute() {
                return Err(Error::usage(format!(
                    "audio_plugins.folders: {} must be an absolute path",
                    folder.display()
                )));
            }
            if self.audio_plugins.folders[..i].contains(folder) {
                return Err(Error::usage(format!(
                    "audio_plugins.folders: {} is in the list twice",
                    folder.display()
                )));
            }
        }
        for (name, layout) in &self.index_layouts {
            layout.check(name)?;
        }
        if let Some(active) = &self.index_layout
            && !self.index_layouts.contains_key(active)
        {
            return Err(Error::usage(format!("unknown index_layout {active:?}")));
        }
        for (i, key) in self.favorite_effects.iter().enumerate() {
            if key.trim().is_empty() {
                return Err(Error::usage("favorite_effects entries must not be empty"));
            }
            if self.favorite_effects[..i].contains(key) {
                return Err(Error::usage(format!(
                    "favorite_effects: {key:?} is in the list twice"
                )));
            }
        }
        Ok(())
    }
}

pub fn printed(
    offset: [f64; 3],
    (color, points): (PrinterColor, f64),
    lights: &ColorPrefs,
) -> [f64; 3] {
    let on = color.channels();
    std::array::from_fn(|i| {
        offset[i] + points * on[i] * lights.printer_step[i] * lights.printer_density[i]
    })
}

pub fn parse_toml(text: &str) -> std::result::Result<(Preferences, Vec<String>), String> {
    match toml::from_str::<Preferences>(text) {
        Ok(p) => Ok((p, Vec::new())),
        Err(strict) => {
            let mut table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
            let ignored = prune(&mut table, &known(), "");
            if ignored.is_empty() {
                return Err(strict.to_string());
            }
            let p = toml::Value::Table(table)
                .try_into()
                .map_err(|e: toml::de::Error| e.to_string())?;
            Ok((p, ignored))
        }
    }
}

fn known() -> toml::Table {
    let mut every = Preferences::default();
    every.cache.gb = Some(1);
    every.key_set = Some(crate::key_sets::OWN.to_string());
    every.keys = crate::shortcuts::Action::ALL
        .iter()
        .map(|a| (*a, Vec::new()))
        .collect();
    every.index_layout = Some(String::new());
    every.favorite_effects = vec![String::new()];
    match toml::Value::try_from(every) {
        Ok(toml::Value::Table(mut t)) => {
            t.insert(
                "index_layouts".into(),
                toml::Value::Table(toml::Table::new()),
            );
            t
        }
        _ => toml::Table::new(),
    }
}

fn prune(table: &mut toml::Table, known: &toml::Table, at: &str) -> Vec<String> {
    let mut ignored = Vec::new();
    table.retain(|key, value| {
        let name = match at {
            "" => key.to_string(),
            _ => format!("{at}.{key}"),
        };
        match (known.get(key), value) {
            (None, _) => {
                ignored.push(name);
                false
            }
            (Some(toml::Value::Table(k)), toml::Value::Table(t)) if !k.is_empty() => {
                ignored.extend(prune(t, k, &name));
                true
            }
            _ => true,
        }
    });
    ignored
}

pub fn format_toml(p: &Preferences) -> Result<String> {
    Ok(format!(
        "# vidcut preferences: `vidcut preferences set --help`, or File > Preferences.\n\n{}",
        toml::to_string(p).map_err(|e| Error::internal(e.to_string()))?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_make_patches() {
        let pairs = |p: &[&str]| {
            PreferencesPatch::from_pairs(&p.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        };
        let p = pairs(&["cache.percent=5", "thumbnails.disk_cache=false"]).unwrap();
        assert_eq!(
            p.thumbnails,
            Some(ThumbnailsPatch {
                disk_cache: Some(false),
            })
        );
        assert_eq!(p.cache.and_then(|c| c.percent), Some(5));
        assert_eq!(pairs(&[]).unwrap(), PreferencesPatch::default());
        for bad in [
            &["thumbnails.disk_cache"][..],
            &["thumbnails.size=3"],
            &["thumbnails=3"],
            &["cache.percent=-1"],
            &["thumbnails.disk_cache=1", "thumbnails.disk_cache.x=2"],
        ] {
            let e = pairs(bad).unwrap_err();
            assert_eq!(e.code, vidcut_base::ErrorCode::Usage, "{bad:?}: {e:?}");
        }
    }

    #[test]
    fn a_relative_proxy_folder_is_in_the_project_folder() {
        let files = PlaybackFiles::default();
        assert_eq!(
            files.proxies_in(Path::new("/films/talk")),
            PathBuf::from("/films/talk/proxies")
        );
    }

    #[test]
    fn an_absolute_proxy_folder_is_shared() {
        let files = PlaybackFiles {
            folder: PathBuf::from("/local/vidcut"),
            ..PlaybackFiles::default()
        };
        assert_eq!(
            files.proxies_in(Path::new("/nas/talk")),
            PathBuf::from("/local/vidcut/proxies")
        );
    }

    #[test]
    fn a_proxy_folder_with_a_tilde_is_refused() {
        let patch = PreferencesPatch {
            playback_files: Some(PlaybackFilesPatch {
                folder: Some(PathBuf::from("~/vidcut")),
                ..PlaybackFilesPatch::default()
            }),
            ..PreferencesPatch::default()
        };
        let e = Preferences::default().patched(&patch).unwrap_err();
        assert_eq!(
            e.message,
            "playback_files.folder: write the home folder out; `~` is not expanded"
        );
    }

    fn wide() -> GuideBox {
        GuideBox::from_size(1920.0, 1080.0)
    }

    #[test]
    fn framing_aspects_are_the_labeled_ratios() {
        assert_eq!(Framing::Default.aspect(), None);
        assert_eq!(Framing::Social1_1.aspect(), Some(1.0));
        assert_eq!(Framing::Social4_5.aspect(), Some(0.8));
        assert_eq!(Framing::Social9_16.aspect(), Some(0.5625));
        assert_eq!(Framing::Social1_91.aspect(), Some(1.91));
        assert_eq!(Framing::Social16_9.aspect(), Some(16.0 / 9.0));
        assert_eq!(Framing::Broadcast1_33.aspect(), Some(1.33));
        assert_eq!(Framing::Broadcast1_66.aspect(), Some(1.66));
        assert_eq!(Framing::Broadcast1_77.aspect(), Some(1.77));
        assert_eq!(Framing::Broadcast1_85.aspect(), Some(1.85));
        assert_eq!(Framing::Broadcast2_35.aspect(), Some(2.35));
    }

    #[test]
    fn framing_wire_names_round_trip() {
        for (framing, name) in [
            (Framing::Default, "default"),
            (Framing::Social1_1, "social_1_1"),
            (Framing::Social4_5, "social_4_5"),
            (Framing::Social9_16, "social_9_16"),
            (Framing::Social1_91, "social_1_91"),
            (Framing::Social16_9, "social_16_9"),
            (Framing::Broadcast1_33, "broadcast_1_33"),
            (Framing::Broadcast1_66, "broadcast_1_66"),
            (Framing::Broadcast1_77, "broadcast_1_77"),
            (Framing::Broadcast1_85, "broadcast_1_85"),
            (Framing::Broadcast2_35, "broadcast_2_35"),
        ] {
            let text = serde_json::to_string(&framing).unwrap();
            assert_eq!(text, format!("\"{name}\""));
            assert_eq!(serde_json::from_str::<Framing>(&text).unwrap(), framing);
        }
    }

    #[test]
    fn action_safe_is_ninety_three_percent_of_extents() {
        let g = Guides {
            enabled: false,
            framing: Framing::Default,
            extents: false,
            action: true,
            title: false,
            center: false,
        };
        let o = g.overlay(wide()).unwrap();
        let a = o.action.unwrap();
        assert!((a.w - 1785.6).abs() < 0.05);
        assert!((a.h - 1004.4).abs() < 0.05);
        assert!((a.x - 67.2).abs() < 0.05);
        assert!((a.y - 37.8).abs() < 0.05);
        assert!(!o.crop);
    }

    #[test]
    fn title_safe_is_ninety_percent_of_extents() {
        let g = Guides {
            enabled: false,
            framing: Framing::Default,
            extents: false,
            action: false,
            title: true,
            center: false,
        };
        let o = g.overlay(GuideBox::from_size(1000.0, 1000.0)).unwrap();
        let t = o.title.unwrap();
        assert!((t.w - 900.0).abs() < 0.05);
        assert!((t.h - 900.0).abs() < 0.05);
        assert!((t.x - 50.0).abs() < 0.05);
        assert!((t.y - 50.0).abs() < 0.05);
    }

    #[test]
    fn social_nine_sixteen_crops_a_wide_picture() {
        let g = Guides {
            enabled: true,
            framing: Framing::Social9_16,
            extents: true,
            action: false,
            title: false,
            center: true,
        };
        let o = g.overlay(wide()).unwrap();
        assert!(o.crop);
        let e = o.extents.unwrap();
        assert!((e.w - 607.5).abs() < 0.05);
        assert!((e.h - 1080.0).abs() < 0.05);
        assert!((e.x - 656.25).abs() < 0.05);
        assert!((e.y - 0.0).abs() < 0.05);
        assert_eq!(o.center, Some((960.0, 540.0)));
    }

    #[test]
    fn safe_lines_follow_the_framing_box_while_guides_are_off() {
        let g = Guides {
            enabled: false,
            framing: Framing::Social1_1,
            extents: true,
            action: false,
            title: false,
            center: false,
        };
        let o = g.overlay(wide()).unwrap();
        assert!(!o.crop);
        let e = o.extents.unwrap();
        assert!((e.w - 1080.0).abs() < 0.05);
        assert!((e.h - 1080.0).abs() < 0.05);
        assert!((e.x - 420.0).abs() < 0.05);
        assert!((e.y - 0.0).abs() < 0.05);
    }

    #[test]
    fn an_empty_guides_patch_toggles_framing_guides() {
        let off = Guides::default().applied(&GuidesPatch::default());
        assert!(off.enabled);
        assert_eq!(off.framing, Framing::Default);
        let on = off.applied(&GuidesPatch {
            center: Some(true),
            ..GuidesPatch::default()
        });
        assert!(on.enabled);
        assert!(on.center);
    }

    #[test]
    fn preferences_set_does_not_toggle_framing_guides() {
        let patch =
            PreferencesPatch::from_pairs(&["viewer.guides.action=true".to_string()]).unwrap();
        let p = Preferences::default().patched(&patch).unwrap();
        assert!(!p.viewer.guides.enabled);
        assert!(p.viewer.guides.action);
        assert!(!p.viewer.guides.title);
        assert!(!p.viewer.guides.extents);
    }

    #[test]
    fn default_guides_draw_nothing() {
        assert_eq!(Guides::default().overlay(wide()), None);
    }

    #[test]
    fn nothing_to_draw_yields_no_overlay() {
        let g = Guides {
            enabled: true,
            framing: Framing::Default,
            extents: false,
            action: false,
            title: false,
            center: false,
        };
        assert_eq!(g.overlay(GuideBox::from_size(100.0, 100.0)), None);
    }

    #[test]
    fn a_framing_crop_draws_with_no_lines() {
        let g = Guides {
            enabled: true,
            framing: Framing::Social9_16,
            extents: false,
            action: false,
            title: false,
            center: false,
        };
        let o = g.overlay(wide()).unwrap();
        assert!(o.crop);
        assert!(o.extents.is_none());
    }

    #[test]
    fn audio_plugin_prefs_patch_and_validate() {
        let folder = if cfg!(windows) {
            PathBuf::from(r"C:\vst3")
        } else {
            PathBuf::from("/opt/vst3")
        };
        let patch = PreferencesPatch {
            audio_plugins: Some(AudioPluginPrefsPatch {
                vst3: Some(true),
                au: Some(false),
                clap: Some(true),
                folders: Some(vec![folder.clone()]),
                disabled: Some(vec!["ID1".into()]),
                categories: Some(BTreeMap::from([("ID1".into(), "Dynamics".into())])),
            }),
            ..PreferencesPatch::default()
        };
        let p = Preferences::default().patched(&patch).unwrap();
        assert!(p.audio_plugins.vst3);
        assert!(!p.audio_plugins.au);
        assert_eq!(p.audio_plugins.folders, vec![folder]);
        assert_eq!(p.audio_plugins.disabled, vec!["ID1"]);
        assert_eq!(
            p.audio_plugins.categories.get("ID1").map(String::as_str),
            Some("Dynamics")
        );
        let bad = PreferencesPatch {
            audio_plugins: Some(AudioPluginPrefsPatch {
                folders: Some(vec![PathBuf::from("~/vst3")]),
                ..AudioPluginPrefsPatch::default()
            }),
            ..PreferencesPatch::default()
        };
        assert!(Preferences::default().patched(&bad).is_err());
    }

    #[test]
    fn editing_defaults_match_expected_values() {
        let e = Editing::default();
        assert_eq!(e.fast_nudge_frames, 5);
        assert_eq!(e.pre_roll_secs, 2.0);
        assert_eq!(e.post_roll_secs, 2.0);
        assert!(!e.show_playhead_shadow);
        assert_eq!(e.pre_playhead_shadow_frames, 5);
        assert_eq!(e.post_playhead_shadow_frames, 5);
        assert!(e.trim_editor_single_viewer);
        assert!(!e.prioritize_in_out_paste);
    }

    #[test]
    fn editing_prefs_patch_and_validate_bounds() {
        let patch = PreferencesPatch {
            editing: Some(EditingPatch {
                fast_nudge_frames: Some(12),
                pre_roll_secs: Some(1.5),
                post_roll_secs: Some(3.0),
                show_playhead_shadow: Some(true),
                pre_playhead_shadow_frames: Some(0),
                post_playhead_shadow_frames: Some(1),
                trim_editor_single_viewer: Some(false),
                prioritize_in_out_paste: Some(true),
                ..EditingPatch::default()
            }),
            ..PreferencesPatch::default()
        };
        let p = Preferences::default().patched(&patch).unwrap();
        assert_eq!(p.editing.fast_nudge_frames, 12);
        assert_eq!(p.editing.pre_roll_secs, 1.5);
        assert_eq!(p.editing.post_roll_secs, 3.0);
        assert!(p.editing.show_playhead_shadow);
        assert_eq!(p.editing.pre_playhead_shadow_frames, 0);
        assert_eq!(p.editing.post_playhead_shadow_frames, 1);
        assert!(!p.editing.trim_editor_single_viewer);
        assert!(p.editing.prioritize_in_out_paste);
        for bad in [
            EditingPatch {
                fast_nudge_frames: Some(0),
                ..EditingPatch::default()
            },
            EditingPatch {
                fast_nudge_frames: Some(FAST_NUDGE_MOST + 1),
                ..EditingPatch::default()
            },
            EditingPatch {
                pre_roll_secs: Some(-0.5),
                ..EditingPatch::default()
            },
            EditingPatch {
                post_roll_secs: Some(ROLL_MOST_SECS + 1.0),
                ..EditingPatch::default()
            },
            EditingPatch {
                pre_playhead_shadow_frames: Some(PLAYHEAD_SHADOW_MOST + 1),
                ..EditingPatch::default()
            },
            EditingPatch {
                post_playhead_shadow_frames: Some(PLAYHEAD_SHADOW_MOST + 1),
                ..EditingPatch::default()
            },
        ] {
            let err = Preferences::default()
                .patched(&PreferencesPatch {
                    editing: Some(bad),
                    ..PreferencesPatch::default()
                })
                .unwrap_err();
            assert_eq!(err.code, vidcut_base::ErrorCode::Usage);
        }
    }

    #[test]
    fn scopes_defaults_patch_reset_and_serde() {
        let usual = Scopes::default();
        assert!(!usual.low_pass);
        assert!(usual.waveform_colorize);
        assert!(usual.parade_colorize);
        assert!(usual.vectorscope_colorize);
        assert!(!usual.waveform_extents);
        assert_eq!(usual.waveform_brightness, 0.5);
        assert_eq!(usual.vectorscope_low, 0.3);
        assert_eq!(usual.vectorscope_high, 0.7);
        assert_eq!(usual.chromaticity_gamut, ChromaticityGamut::None);
        assert_eq!(usual.vectorscope_tone, VectorscopeTone::All);

        let edited = usual.patched(&ScopesPatch {
            low_pass: Some(true),
            waveform_mode: Some(WaveformMode::Y),
            waveform_colorize: Some(false),
            waveform_extents: Some(true),
            waveform_brightness: Some(0.8),
            vectorscope_tone: Some(VectorscopeTone::High),
            vectorscope_zoom: Some(true),
            chromaticity_gamut: Some(ChromaticityGamut::P3Dci),
            chromaticity_zoom: Some(true),
            ..ScopesPatch::default()
        });
        assert!(edited.low_pass);
        assert!(!edited.waveform_colorize);
        assert!(edited.waveform_extents);
        assert_eq!(edited.chromaticity_gamut, ChromaticityGamut::P3Dci);

        let reset_wf = edited.patched(&Scopes::reset_patch(Scope::Waveform));
        assert_eq!(reset_wf.waveform_mode, WaveformMode::Y);
        assert!(reset_wf.waveform_colorize);
        assert!(!reset_wf.waveform_extents);
        assert_eq!(reset_wf.waveform_brightness, 0.5);
        assert_eq!(reset_wf.chromaticity_gamut, ChromaticityGamut::P3Dci);

        let reset_cie = edited.patched(&Scopes::reset_patch(Scope::Chromaticity));
        assert_eq!(reset_cie.chromaticity_gamut, ChromaticityGamut::None);
        assert!(!reset_cie.chromaticity_zoom);

        assert_eq!(
            serde_json::to_string(&ChromaticityGamut::P3Dci).unwrap(),
            "\"p3_dci\""
        );
        assert_eq!(
            serde_json::from_str::<ChromaticityGamut>("\"aces_ap1\"").unwrap(),
            ChromaticityGamut::AcesAp1
        );
        assert_eq!(
            serde_json::from_str::<VectorscopeTone>("\"mid\"").unwrap(),
            VectorscopeTone::Mid
        );
    }

    #[test]
    fn scopes_check_rejects_out_of_range_and_inverted_tonal_limits() {
        let mut ok = Preferences::default();
        ok.viewer.scopes.waveform_brightness = 0.0;
        ok.viewer.scopes.histogram_gain = 1.0;
        ok.viewer.scopes.vectorscope_low = 0.5;
        ok.viewer.scopes.vectorscope_high = 0.5;
        assert!(ok.check().is_ok());

        for bad in [
            ScopesPatch {
                waveform_brightness: Some(-0.01),
                ..ScopesPatch::default()
            },
            ScopesPatch {
                parade_graticule: Some(1.01),
                ..ScopesPatch::default()
            },
            ScopesPatch {
                histogram_gain: Some(f64::NAN),
                ..ScopesPatch::default()
            },
            ScopesPatch {
                chromaticity_brightness: Some(f64::INFINITY),
                ..ScopesPatch::default()
            },
            ScopesPatch {
                vectorscope_low: Some(0.8),
                vectorscope_high: Some(0.4),
                ..ScopesPatch::default()
            },
        ] {
            let mut p = Preferences::default();
            p.viewer.scopes = p.viewer.scopes.patched(&bad);
            assert_eq!(p.check().unwrap_err().code, vidcut_base::ErrorCode::Usage);
        }
    }

    #[test]
    fn favorite_effects_patch_dedups_and_rejects_empty_or_duplicate() {
        let patched = Preferences::default()
            .patched(&PreferencesPatch {
                favorite_effects: Some(vec![
                    " effect:glow ".into(),
                    "effect:glow".into(),
                    "generator:bars".into(),
                ]),
                ..PreferencesPatch::default()
            })
            .unwrap();
        assert_eq!(patched.favorite_effects, ["effect:glow", "generator:bars"]);
        assert!(patched.check().is_ok());

        assert_eq!(
            Preferences::default()
                .patched(&PreferencesPatch {
                    favorite_effects: Some(vec!["".into()]),
                    ..PreferencesPatch::default()
                })
                .unwrap_err()
                .code,
            vidcut_base::ErrorCode::Usage
        );

        for bad in [
            vec!["".into()],
            vec!["   ".into()],
            vec!["effect:glow".into(), "effect:glow".into()],
        ] {
            let p = Preferences {
                favorite_effects: bad,
                ..Preferences::default()
            };
            assert_eq!(p.check().unwrap_err().code, vidcut_base::ErrorCode::Usage);
        }
    }

    #[test]
    fn player_shuttle_preferences_validate_and_patch() {
        let p = Preferences::default();
        assert_eq!(p.player.shuttle_audio, ShuttleAudio::Speech);
        assert!(p.player.shuttle_ramp);
        assert_eq!(p.player.shuttle_step, 2.0);
        let patched = p
            .patched(&PreferencesPatch {
                player: Some(PlayerPatch {
                    shuttle_audio: Some(ShuttleAudio::Spectral),
                    shuttle_ramp: Some(false),
                    shuttle_step: Some(1.5),
                    ..PlayerPatch::default()
                }),
                ..PreferencesPatch::default()
            })
            .unwrap();
        assert_eq!(patched.player.shuttle_audio, ShuttleAudio::Spectral);
        assert!(!patched.player.shuttle_ramp);
        assert_eq!(patched.player.shuttle_step, 1.5);
        for bad in [1.0, 8.5, f64::NAN] {
            let err = p
                .patched(&PreferencesPatch {
                    player: Some(PlayerPatch {
                        shuttle_step: Some(bad),
                        ..PlayerPatch::default()
                    }),
                    ..PreferencesPatch::default()
                })
                .unwrap_err();
            assert_eq!(err.code, vidcut_base::ErrorCode::Usage);
        }
    }

    #[test]
    fn prune_keeps_user_named_index_layouts_when_dropping_unknown_keys() {
        let raw = r#"
bogus_key = 1
index_layout = "compact"

[index_layouts.compact]
columns = ["number", "track", "name"]
widths = [38.0, 34.0, 160.0]
"#;
        let (parsed, ignored) = parse_toml(raw).unwrap();
        assert_eq!(ignored, vec!["bogus_key".to_string()]);
        assert_eq!(parsed.index_layout.as_deref(), Some("compact"));
        assert_eq!(
            parsed.index_layouts["compact"].columns,
            vec![IndexColumn::Number, IndexColumn::Track, IndexColumn::Name]
        );
    }
}
