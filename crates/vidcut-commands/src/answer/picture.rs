use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_project::model::{
    AnyTrackId, ClipId, ClipResizeFilter, ClipScaling, CompositeMode, CopiedKey, Ease, EffectMask,
    EffectType, Handle, KeyHolder, KeyParam, KeyRepeat, KeyStep, KeyValue, PathBend, PathFollow,
    PathSample, PluginFormat, StabilizeMode, Subject, Title, TrackId, ZoomBox,
};
use vidcut_project::plugins::{PluginParamInfo, PluginStatus};
use vidcut_project::time::Rational;
use vidcut_settings::looks::{LookKind, SubtitleLook, TitleLook};

use super::{TrackNames, json_err};

pub fn is_picture_method(method: &str) -> bool {
    matches!(
        method.split('.').next(),
        Some(
            "keyframes"
                | "titles"
                | "generators"
                | "picture"
                | "effects"
                | "comp"
                | "motion"
                | "looks"
                | "plugins"
        )
    )
}

fn deserialize_double_option<'de, D, T>(de: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(de).map(Some)
}

#[derive(Debug, Clone, PartialEq)]
pub enum PictureAnswer {
    KeyframesList(Box<KeyframesListAnswer>),
    KeyframesAdd(KeyframesAddedAnswer),
    KeyframesAddAudio(KeyframesAddedAnswer),
    KeyframesSet,
    KeyframesMove,
    KeyframesRemove,
    KeyframesCopy(Box<KeyframesCopiedAnswer>),
    KeyframesCut(Box<KeyframesCopiedAnswer>),
    KeyframesReverse(Box<KeyframesPlacedAnswer>),
    KeyframesScale(Box<KeyframesPlacedAnswer>),
    KeyframesStep(Box<KeyframesListAnswer>),
    KeyframesLoop(Box<KeyframesListAnswer>),
    KeyframesPaste(Box<KeyframesPastedAnswer>),
    TitlesList(Vec<TitleListRow>),
    TitlesAdd(ClipOnTrackAnswer),
    TitlesSet,
    GeneratorsList(Vec<GeneratorListRow>),
    GeneratorsAdd(ClipOnTrackAnswer),
    GeneratorsSet,
    PictureGet(Box<PictureGetAnswer>),
    PictureSet,
    PictureStabilize(PictureStabilizeAnswer),
    PictureReframe(PictureReframeAnswer),
    PictureAnalyzeLens(PictureAnalyzeLensAnswer),
    PictureClear,
    EffectsAdd(Vec<ClipEffectAnswer>),
    EffectsSet,
    EffectsKey(EffectKeyAnswer),
    EffectsReset,
    EffectsRemove,
    EffectsMove,
    EffectsFavorites(EffectsFavoritesAnswer),
    CompAdd(CompAddAnswer),
    CompSet,
    CompConnect,
    CompRename(CompNodeAnswer),
    CompRemove,
    CompPaste(CompPasteAnswer),
    CompKey(CompKeyAnswer),
    CompReset,
    CompLoop,
    MotionList(Box<MotionListAnswer>),
    MotionAdd(MotionAddAnswer),
    MotionSet,
    MotionRemove,
    MotionFind(Box<MotionFindAnswer>),
    MotionTrack(Box<MotionTrackAnswer>),
    LooksList(Box<LooksListAnswer>),
    LooksSave(Box<LooksSaveAnswer>),
    LooksDelete(LooksDeleteAnswer),
    PluginsList(Box<PluginsListAnswer>),
    PluginsParams(Box<PluginsParamsAnswer>),
    PluginsRescan(Box<PluginsListAnswer>),
    PluginsAdd(Vec<ClipPluginAnswer>),
    PluginsSet,
    PluginsReset,
    PluginsRemove,
    PluginsMove,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyframesListAnswer {
    pub clips: Vec<KeyframesClipRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyframesClipRow {
    pub clip: KeyHolder,
    pub track: AnyTrackId,
    pub param: KeyParam,
    pub keyframes: Vec<ListedKeyframe>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedKeyframe {
    pub frame: i64,
    pub at: i64,
    pub at_tc: String,
    pub value: KeyValue,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub ease: Option<Option<Ease>>,
    #[serde(
        rename = "in",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub in_handle: Option<Option<KeyHandleJson>>,
    #[serde(
        rename = "out",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub out_handle: Option<Option<KeyHandleJson>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<KeyStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<KeyRepeat>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum KeyHandleJson {
    Point([f64; 2]),
    Curve(Handle),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyframesAddedAnswer {
    pub at: i64,
    pub clips: Vec<AddedKeyframe>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedKeyframe {
    pub clip: KeyHolder,
    pub frame: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyframesCopiedAnswer {
    pub clip: KeyHolder,
    pub keyframes: Vec<CopiedKey>,
    pub fps: Rational,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyframesPlacedAnswer {
    pub clip: KeyHolder,
    pub keyframes: Vec<PlacedKeyframe>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyframesPastedAnswer {
    pub at: i64,
    pub keyframes: Vec<PlacedKeyframe>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedKeyframe {
    pub clip: KeyHolder,
    pub param: KeyParam,
    pub value: KeyValue,
    pub frame: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleListRow {
    pub clip: ClipId,
    pub track: TrackId,
    pub start: i64,
    pub end: i64,
    pub start_tc: String,
    pub end_tc: String,
    pub enabled: bool,
    pub title: Title,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeneratorListRow {
    pub clip: ClipId,
    pub track: TrackId,
    pub start: i64,
    pub end: i64,
    pub start_tc: String,
    pub end_tc: String,
    pub enabled: bool,
    pub generator: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipOnTrackAnswer {
    pub clip: ClipId,
    pub track: TrackId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PictureGetAnswer {
    pub clip: ClipId,
    pub position: [f64; 2],
    pub zoom: [f64; 2],
    pub zoom_link: bool,
    pub rotation: f64,
    pub anchor: [f64; 2],
    pub pitch: f64,
    pub yaw: f64,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub transform_off: bool,
    pub crop: PictureCropAnswer,
    pub crop_off: bool,
    pub distortion: f64,
    pub lens_correction_off: bool,
    pub dynamic_zoom: Option<DynamicZoomShown>,
    pub composite_mode: CompositeMode,
    pub opacity: f64,
    pub scaling: Option<ClipScaling>,
    pub resize_filter: Option<ClipResizeFilter>,
    pub stabilization: StabilizationShown,
    pub input_sizing: InputSizingShown,
    pub follow: Option<PathFollow>,
    pub effects: Vec<EffectShown>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputSizingShown {
    pub pan: f64,
    pub tilt: f64,
    pub zoom: f64,
    pub rotate: f64,
    pub width: f64,
    pub height: f64,
    pub pitch: f64,
    pub yaw: f64,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub keys: Vec<vidcut_project::model::SizingKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PictureCropAnswer {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub softness: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DynamicZoomShown {
    pub start: ZoomBox,
    pub end: ZoomBox,
    pub ease: Ease,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StabilizationShown {
    pub on: bool,
    pub mode: StabilizeMode,
    pub camera_lock: bool,
    pub zoom: bool,
    pub cropping_ratio: f64,
    pub smooth: f64,
    pub strength: f64,
    pub stabilized: bool,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectShown {
    pub kind: EffectType,
    pub on: bool,
    pub blend: f64,
    pub use_alpha: bool,
    pub render_cache: bool,
    pub mask: Option<EffectMask>,
    #[serde(flatten)]
    pub values: EffectShownValues,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EffectShownValues {
    GaussianBlur(GaussianBlurShown),
    MosaicBlur(MosaicBlurShown),
    Glow(Box<GlowShown>),
    FilmGrain(Box<FilmGrainShown>),
    Vignette(VignetteShown),
    Sharpen(SharpenShown),
    ColorSpaceTransform(Box<ColorSpaceTransformShown>),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GaussianBlurShown {
    pub strength: f64,
    pub split: bool,
    pub vertical_strength: f64,
    pub horizontal_channels: [f64; 4],
    pub vertical_channels: [f64; 4],
    pub border: vidcut_project::model::Border,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MosaicBlurShown {
    pub pixel_frequency: f64,
    pub smooth_strength: f64,
    pub cell_shape: vidcut_project::model::CellShape,
    pub aliasing: f64,
    pub x_offset: f64,
    pub y_offset: f64,
    pub aspect: f64,
    pub position: [f64; 2],
    pub border: vidcut_project::model::Border,
    pub antialias: bool,
    pub blur_alpha: bool,
    pub whole_cells: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GlowShown {
    pub output: vidcut_project::model::GlowOutput,
    pub input_alpha: vidcut_project::model::GlowAlpha,
    pub threshold: f64,
    pub alpha_threshold: f64,
    pub spread: f64,
    pub hv_ratio: f64,
    pub relative_spread: [f64; 3],
    pub gain: f64,
    pub gamma: f64,
    pub saturation: f64,
    pub color_filter: [f64; 3],
    pub secondary: bool,
    pub secondary_gain: f64,
    pub secondary_spread: f64,
    pub secondary_color: [f64; 3],
    pub atmosphere: bool,
    pub atmosphere_strength: f64,
    pub atmosphere_detail: f64,
    pub atmosphere_scale: f64,
    pub atmosphere_ratio: f64,
    pub atmosphere_evolution: f64,
    pub atmosphere_seethe: f64,
    pub atmosphere_tracked: bool,
    pub framing: vidcut_project::model::GlowFraming,
    pub composite_type: vidcut_project::model::BlendMode,
    pub opacity: f64,
    pub invert: bool,
    pub recovery: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FilmGrainShown {
    pub preset: vidcut_project::model::GrainPreset,
    pub grain_composite: vidcut_project::model::GrainComposite,
    pub opacity: f64,
    pub grain_only: bool,
    pub freeze: bool,
    pub texture: f64,
    pub grain_size: f64,
    pub grain_aspect: f64,
    pub grain_strength: f64,
    pub offset: f64,
    pub symmetry: f64,
    pub softness: f64,
    pub saturation: f64,
    pub detail_loss: f64,
    pub channel_gains: [f64; 3],
    pub shadows: f64,
    pub midtones: f64,
    pub highlights: f64,
    pub animate: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VignetteShown {
    pub operating_mode: vidcut_project::model::VignetteMode,
    pub border_shape: vidcut_project::model::VignetteShape,
    pub size: f64,
    pub rotation: f64,
    pub anamorphism: f64,
    pub center: [f64; 2],
    pub softness: f64,
    pub transparency: f64,
    pub color: [f64; 3],
    pub composite_type: vidcut_project::model::BlendMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SharpenShown {
    pub sharpen_amount: f64,
    pub fine_detail_size: f64,
    pub fine_details: f64,
    pub medium_details: f64,
    pub large_details: f64,
    pub sharpen_chroma: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorSpaceTransformShown {
    pub input_color_space: vidcut_project::model::TransformSpace,
    pub input_gamma: vidcut_project::model::TransformGamma,
    pub output_color_space: vidcut_project::model::TransformSpace,
    pub output_gamma: vidcut_project::model::TransformGamma,
    pub tone_mapping: vidcut_project::model::TransformToneMapping,
    pub custom_max_input: bool,
    pub max_input: f64,
    pub custom_max_output: bool,
    pub max_output: f64,
    pub adaptation: f64,
    pub sat_rolloff_start: f64,
    pub sat_rolloff_limit: f64,
    pub gamut_mapping: vidcut_project::model::TransformGamutMapping,
    pub saturation_knee: f64,
    pub saturation_max: f64,
    pub forward_ootf: bool,
    pub inverse_ootf: bool,
    pub white_point_adaptation: bool,
    pub diffuse_white_203: bool,
    pub hdr_standard_conversion: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StabilizationMotion {
    pub motion: f64,
    pub shake: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PictureStabilizeAnswer {
    pub clip: ClipId,
    pub frames: usize,
    pub zoom: f64,
    pub before: StabilizationMotion,
    pub after: StabilizationMotion,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PictureReframeAnswer {
    pub clips: Vec<ReframedClip>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReframedClip {
    pub clip: ClipId,
    pub keys: usize,
    pub axes: Vec<String>,
    pub seen: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PictureAnalyzeLensAnswer {
    pub clips: Vec<LensAnalyzedClip>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LensAnalyzedClip {
    pub clip: ClipId,
    pub distortion: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipEffectAnswer {
    pub clip: ClipId,
    pub effect: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectKeyAnswer {
    pub clip: ClipId,
    pub effect: usize,
    pub frame: i64,
    pub keyed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectsFavoritesAnswer {
    pub favorites: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompAddAnswer {
    pub clip: ClipId,
    pub node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompNodeAnswer {
    pub clip: ClipId,
    pub node: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompPasteAnswer {
    pub clip: ClipId,
    pub node: String,
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompKeyAnswer {
    pub clip: ClipId,
    pub node: String,
    pub frame: i64,
    pub keyed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modifier: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionListAnswer {
    pub clips: Vec<MotionClipRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionClipRow {
    pub clip: ClipId,
    pub track: TrackId,
    pub trackers: Vec<MotionTrackerRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionTrackerRow {
    pub node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<TrackerOutputs>,
    pub patterns: Vec<MotionPatternRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrackerOutputs {
    pub steady_position: Option<[f64; 2]>,
    pub unsteady_position: Option<[f64; 2]>,
    pub steady_axis: Option<[f64; 2]>,
    pub steady_angle: Option<f64>,
    pub steady_size: Option<f64>,
    pub unsteady_angle: Option<f64>,
    pub unsteady_size: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MotionAreaAnswer {
    pub frame: i64,
    pub center: [f64; 2],
    pub size: [f64; 2],
    pub rotation: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionPatternRow {
    pub pattern: usize,
    pub name: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<MotionAreaAnswer>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub offset_position: Option<Option<[f64; 2]>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub perspective_offset_position: Option<Option<[f64; 2]>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub steady_position: Option<Option<[f64; 2]>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub unsteady_position: Option<Option<[f64; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples: Option<Vec<PathSample>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<Vec<[i64; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bends: Option<Vec<PathBend>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MotionAddAnswer {
    pub clip: ClipId,
    pub node: String,
    pub pattern: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionFindAnswer {
    pub clip: ClipId,
    pub node: String,
    pub subject: Subject,
    pub patterns: Vec<MotionFoundPattern>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionFoundPattern {
    pub pattern: usize,
    pub name: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
    pub seen: usize,
    pub score: f64,
    pub gaps: Vec<[i64; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionTrackAnswer {
    pub clip: ClipId,
    pub node: String,
    pub pattern: usize,
    pub name: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
    pub score: f64,
    pub backward: String,
    pub forward: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LooksListAnswer {
    pub looks: Vec<ListedLook>,
    pub refused: Vec<RefusedLook>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedLook {
    pub name: String,
    pub kind: LookKind,
    pub built_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<SubtitleLook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub titles: Option<Box<TitleLook>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedLook {
    pub kind: LookKind,
    pub name: String,
    pub path: PathBuf,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LooksSaveAnswer {
    pub look: ListedLook,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LooksDeleteAnswer {
    pub deleted: String,
    pub kind: LookKind,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginsListAnswer {
    pub plugins: Vec<ListedPlugin>,
    pub failed: Vec<FailedPluginEntry>,
    pub folders: Vec<PathBuf>,
    pub default_paths: PluginDefaultPaths,
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedPlugin {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub format: PluginFormat,
    pub category: String,
    pub status: PluginStatus,
    pub path: PathBuf,
    pub has_editor: bool,
    pub param_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedPluginEntry {
    pub name: String,
    pub format: PluginFormat,
    pub path: PathBuf,
    pub error: String,
    pub status: PluginStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDefaultPaths {
    pub vst3: Vec<PathBuf>,
    pub clap: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginsParamsAnswer {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub format: PluginFormat,
    pub category: String,
    pub status: PluginStatus,
    pub path: PathBuf,
    pub has_editor: bool,
    pub params: Vec<PluginParamInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipPluginAnswer {
    pub clip: ClipId,
    pub plugin: usize,
}

fn keyframes_list_public(a: &KeyframesListAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(clips) = v.get_mut("clips").and_then(Value::as_array_mut) {
        for (row, src) in clips.iter_mut().zip(&a.clips) {
            row["track"] = json!(names.any_track_name(src.track));
        }
    }
    v
}

fn motion_list_public(a: &MotionListAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(clips) = v.get_mut("clips").and_then(Value::as_array_mut) {
        for (row, src) in clips.iter_mut().zip(&a.clips) {
            row["track"] = json!(names.track_name(src.track));
        }
    }
    v
}

fn clip_on_track_public(a: &ClipOnTrackAnswer, names: &TrackNames) -> Value {
    json!({
        "clip": a.clip,
        "track": names.track_name(a.track),
    })
}

impl PictureAnswer {
    pub fn is_null(&self) -> bool {
        matches!(
            self,
            Self::KeyframesSet
                | Self::KeyframesMove
                | Self::KeyframesRemove
                | Self::TitlesSet
                | Self::GeneratorsSet
                | Self::PictureSet
                | Self::PictureClear
                | Self::EffectsSet
                | Self::EffectsReset
                | Self::EffectsRemove
                | Self::EffectsMove
                | Self::CompSet
                | Self::CompConnect
                | Self::CompRemove
                | Self::CompReset
                | Self::CompLoop
                | Self::MotionSet
                | Self::MotionRemove
                | Self::PluginsSet
                | Self::PluginsReset
                | Self::PluginsRemove
                | Self::PluginsMove
        )
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::KeyframesList(a) | Self::KeyframesStep(a) | Self::KeyframesLoop(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::KeyframesAdd(a) | Self::KeyframesAddAudio(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::KeyframesCopy(a) | Self::KeyframesCut(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::KeyframesReverse(a) | Self::KeyframesScale(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::KeyframesPaste(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::TitlesList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::TitlesAdd(a) | Self::GeneratorsAdd(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::GeneratorsList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PictureGet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PictureStabilize(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PictureReframe(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PictureAnalyzeLens(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::EffectsAdd(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::EffectsKey(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::EffectsFavorites(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::CompAdd(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::CompRename(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::CompPaste(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::CompKey(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MotionList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MotionAdd(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MotionFind(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MotionTrack(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::LooksList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::LooksSave(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::LooksDelete(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PluginsList(a) | Self::PluginsRescan(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::PluginsParams(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PluginsAdd(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::KeyframesSet
            | Self::KeyframesMove
            | Self::KeyframesRemove
            | Self::TitlesSet
            | Self::GeneratorsSet
            | Self::PictureSet
            | Self::PictureClear
            | Self::EffectsSet
            | Self::EffectsReset
            | Self::EffectsRemove
            | Self::EffectsMove
            | Self::CompSet
            | Self::CompConnect
            | Self::CompRemove
            | Self::CompReset
            | Self::CompLoop
            | Self::MotionSet
            | Self::MotionRemove
            | Self::PluginsSet
            | Self::PluginsReset
            | Self::PluginsRemove
            | Self::PluginsMove => Value::Null,
        }
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::KeyframesList(a) | Self::KeyframesStep(a) | Self::KeyframesLoop(a) => {
                keyframes_list_public(a, names)
            }
            Self::TitlesList(rows) => Value::Array(
                rows.iter()
                    .map(|row| {
                        let mut v = serde_json::to_value(row).unwrap_or_default();
                        v["track"] = json!(names.track_name(row.track));
                        v
                    })
                    .collect(),
            ),
            Self::GeneratorsList(rows) => Value::Array(
                rows.iter()
                    .map(|row| {
                        let mut v = serde_json::to_value(row).unwrap_or_default();
                        v["track"] = json!(names.track_name(row.track));
                        v
                    })
                    .collect(),
            ),
            Self::TitlesAdd(a) | Self::GeneratorsAdd(a) => clip_on_track_public(a, names),
            Self::MotionList(a) => motion_list_public(a, names),
            other => other.to_ipc_json(),
        }
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        Ok(match method {
            "keyframes.list" => {
                Self::KeyframesList(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "keyframes.add" => Self::KeyframesAdd(serde_json::from_value(value).map_err(json_err)?),
            "keyframes.add_audio" => {
                Self::KeyframesAddAudio(serde_json::from_value(value).map_err(json_err)?)
            }
            "keyframes.set" => Self::KeyframesSet,
            "keyframes.move" => Self::KeyframesMove,
            "keyframes.remove" => Self::KeyframesRemove,
            "keyframes.copy" => {
                Self::KeyframesCopy(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "keyframes.cut" => {
                Self::KeyframesCut(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "keyframes.reverse" => {
                Self::KeyframesReverse(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "keyframes.scale" => {
                Self::KeyframesScale(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "keyframes.step" => {
                Self::KeyframesStep(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "keyframes.loop" => {
                Self::KeyframesLoop(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "keyframes.paste" => {
                Self::KeyframesPaste(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "titles.list" => Self::TitlesList(serde_json::from_value(value).map_err(json_err)?),
            "titles.add" => Self::TitlesAdd(serde_json::from_value(value).map_err(json_err)?),
            "titles.set" => Self::TitlesSet,
            "generators.list" => {
                Self::GeneratorsList(serde_json::from_value(value).map_err(json_err)?)
            }
            "generators.add" => {
                Self::GeneratorsAdd(serde_json::from_value(value).map_err(json_err)?)
            }
            "generators.set" => Self::GeneratorsSet,
            "picture.get" => {
                Self::PictureGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "picture.set" => Self::PictureSet,
            "picture.stabilize" => {
                Self::PictureStabilize(serde_json::from_value(value).map_err(json_err)?)
            }
            "picture.reframe" => {
                Self::PictureReframe(serde_json::from_value(value).map_err(json_err)?)
            }
            "picture.analyze_lens" => {
                Self::PictureAnalyzeLens(serde_json::from_value(value).map_err(json_err)?)
            }
            "picture.clear" => Self::PictureClear,
            "effects.add" => Self::EffectsAdd(serde_json::from_value(value).map_err(json_err)?),
            "effects.set" => Self::EffectsSet,
            "effects.key" => Self::EffectsKey(serde_json::from_value(value).map_err(json_err)?),
            "effects.reset" => Self::EffectsReset,
            "effects.remove" => Self::EffectsRemove,
            "effects.move" => Self::EffectsMove,
            "effects.favorites" => {
                Self::EffectsFavorites(serde_json::from_value(value).map_err(json_err)?)
            }
            "comp.add" => Self::CompAdd(serde_json::from_value(value).map_err(json_err)?),
            "comp.set" => Self::CompSet,
            "comp.connect" => Self::CompConnect,
            "comp.rename" => Self::CompRename(serde_json::from_value(value).map_err(json_err)?),
            "comp.remove" => Self::CompRemove,
            "comp.paste" => Self::CompPaste(serde_json::from_value(value).map_err(json_err)?),
            "comp.key" => Self::CompKey(serde_json::from_value(value).map_err(json_err)?),
            "comp.reset" => Self::CompReset,
            "comp.loop" => Self::CompLoop,
            "motion.list" => {
                Self::MotionList(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "motion.add" => Self::MotionAdd(serde_json::from_value(value).map_err(json_err)?),
            "motion.set" => Self::MotionSet,
            "motion.remove" => Self::MotionRemove,
            "motion.find" => {
                Self::MotionFind(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "motion.track" => {
                Self::MotionTrack(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "looks.list" => {
                Self::LooksList(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "looks.save" => {
                Self::LooksSave(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "looks.delete" => Self::LooksDelete(serde_json::from_value(value).map_err(json_err)?),
            "plugins.list" => {
                Self::PluginsList(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "plugins.params" => {
                Self::PluginsParams(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "plugins.rescan" => {
                Self::PluginsRescan(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "plugins.add" => Self::PluginsAdd(serde_json::from_value(value).map_err(json_err)?),
            "plugins.set" => Self::PluginsSet,
            "plugins.reset" => Self::PluginsReset,
            "plugins.remove" => Self::PluginsRemove,
            "plugins.move" => Self::PluginsMove,
            other => {
                return Err(vidcut_base::Error::internal(format!(
                    "unknown picture answer for {other}"
                )));
            }
        })
    }
}
