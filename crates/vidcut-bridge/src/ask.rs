use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use vidcut_project::model::SheetId;

use vidcut_base::Result;
use vidcut_commands::window_state::{TimelineOptions, WindowState};
use vidcut_commands::{
    FrameRange, GeneratorSettings, GradeAdd, IndexFilter, LayoutPreset, Request, ViewerBackground,
};
use vidcut_project::catalog::{File, Need};
use vidcut_project::export::{ExportParams, ExportSettings, MoreRefused};
use vidcut_project::folder::Folder;
use vidcut_project::generators::Pattern;
use vidcut_project::image::Image;
use vidcut_project::letters::{Letters, Sprite};
use vidcut_project::lookup::index::IndexRow;
use vidcut_project::lookup::multicam::{SyncOpen, SyncRow};
use vidcut_project::lookup::transition::Shape;
use vidcut_project::masks::Size;
use vidcut_project::model::{
    AudioPlugin, Clip, ClipId, Ease, Effect, FindModel, GeneratorKind, Grade, GradeWindow,
    ImageSequence, Media, Picture, Played, Project, ProjectFont, Retime, Subject, SubtitleStyle,
    TextPlus, Timed, TimelineId, TimelineSpace, Title, TrackClip, TrackId, Upscaler,
};
use vidcut_project::model::{BusOrTrack, TrackDynamics};
use vidcut_project::place::{Level, OnFrame};
use vidcut_project::playback::OutputDevice;
use vidcut_project::plugins::{PluginCatalog, PluginInfo, PluginParamInfo};
use vidcut_project::scopes::Mark;
use vidcut_project::speech::SpeechService;
use vidcut_project::subtitles::Shown;
use vidcut_project::time::Rational;
use vidcut_project::transcript::{Asked, Speech};
use vidcut_settings::dynamics::DynamicsUserPreset;
use vidcut_settings::key_sets::KeySet;
use vidcut_settings::looks::{Look, LookKind};
use vidcut_settings::preferences::{AudioPluginPrefs, Preferences, Scope, Scopes, Thumbnails};
use vidcut_settings::themes::Listed;
use vidcut_settings::window::{MixerOptions, PoolOptions, SavedFolders, WindowPlacement};

use crate::{Strips, Wake};

pub type Models = (Vec<Retime>, Vec<Upscaler>);

pub struct OtioFile {
    pub fps: Rational,
    pub ours: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Model {
    Finder(Subject, FindModel),
    Tracker,
    Salience,
    Mask(Size),
    Isolation,
    Voices,
    Retime(Retime),
    Upscale(Upscaler),
}

pub struct Place {
    pub level: Level,
    pub unzoomed: Level,
    pub plain: Level,
    pub ends: [Level; 2],
    pub middle: [f64; 2],
    pub anchor: [f64; 2],
    pub within: [f64; 4],
    pub size: (f64, f64),
    pub fit: [f64; 4],
}

pub const NATIVE_POLL: Duration = Duration::from_millis(50);

pub enum PluginAsk {
    Sync(AudioPlugin),
    Reset {
        spec: AudioPlugin,
        native: Option<NativeAsk>,
    },
    SetParams(Vec<(u32, f64)>),
    CaptureState(BTreeMap<u32, f64>),
    OpenNative(NativeAsk),
    CloseNative,
    Shutdown,
}

#[derive(Clone)]
pub struct NativeAsk {
    pub title: String,
    pub wanted: Arc<AtomicBool>,
}

pub enum PluginNews {
    Ready {
        faulted: bool,
        has_editor: bool,
        params: Vec<PluginParamInfo>,
        values: Vec<(u32, f64, String)>,
    },
    Values(Vec<(u32, f64, String)>),
    StateCaptured {
        params: BTreeMap<u32, f64>,
        state: Option<String>,
    },
    NativeOpened(NativeAsk, bool),
    NativeClosed(NativeAsk),
    Edited {
        edits: Vec<(u32, f64, String)>,
        state: Option<String>,
    },
}

pub type Fonts = Arc<[ProjectFont]>;

#[derive(Debug)]
pub struct FontNames {
    pub all: Vec<String>,
    pub project: Vec<String>,
    pub known: HashSet<String>,
}

pub trait Edits {
    fn preview(&self, p: &mut Project, commands: &[Request]) -> Result<()>;
    fn outcome(&self, p: &Project, command: &Request) -> Result<Project>;
    fn label(&self, request: &Request, p: &Project, sheet_id: &SheetId) -> String;
    fn models_used(&self, p: &Project, sheet_id: &SheetId) -> Models;
    fn models_after(&self, p: &Project, sheet_id: &SheetId, command: &Request) -> Result<Models>;
    fn mask_size(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        command: &Request,
        at: i64,
    ) -> Option<Size>;
    fn close_up_finds_face(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        command: &Request,
        at: i64,
    ) -> bool;
    fn transcript(&self, m: &Media, stream: u32) -> Option<Arc<Speech>>;
    fn transcribed(&self, m: &Media, stream: u32, asked: &Asked) -> bool;
    fn otio_file(&self, path: &Path) -> Result<OtioFile>;
    fn subtitle_file(&self, path: &Path) -> Result<vidcut_project::subtitles::Read>;
    fn read_folder(&self, dir: &Path) -> Result<Folder>;
    fn find_sequence(&self, path: &Path) -> Result<ImageSequence>;
    fn lut_stamp(&self, path: &Path) -> String;
    fn compound_kind(&self, k: Played<'_>) -> String;
    fn saved_layouts(&self) -> Vec<String>;
    fn layout(&self, name: &str) -> Result<LayoutPreset>;
    fn looks(&self, kind: LookKind) -> Vec<Look>;
    fn sync_rows(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        bin: &str,
        at: i64,
    ) -> Result<Vec<SyncRow>>;
    fn sync_clips_files<'a>(
        &self,
        p: &'a Project,
        bin: &str,
        selected: &[vidcut_project::model::MediaId],
    ) -> Result<SyncOpen<'a>>;
    fn copied_range(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        range: (i64, i64),
    ) -> Result<Vec<TrackClip>>;
    fn copied_ranges(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        ranges: &[FrameRange],
        auto_select: bool,
    ) -> Result<Vec<TrackClip>>;
    fn index_rows(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        filter: &IndexFilter,
        tracks: &[TrackId],
        present: &dyn Fn(&Media) -> bool,
    ) -> Vec<IndexRow>;
    fn slide_room(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clips: &[ClipId],
        alone: bool,
    ) -> Option<(i64, i64)>;
    fn roll_reach(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        outgoing: ClipId,
        alone: bool,
    ) -> (i64, i64);
    fn dissolve_room(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        track: TrackId,
        at: i64,
    ) -> Option<(i64, i64)>;
    fn dissolve_sides(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        track: TrackId,
        at: i64,
        shape: Shape,
    ) -> Option<(i64, i64)>;
    fn sound_paired(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        from: Option<ClipId>,
        to: Option<ClipId>,
    ) -> bool;
    fn timecode_target(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        selected: &[ClipId],
        at: i64,
    ) -> Option<ClipId>;
    fn section_eases(&self, c: Timed<&Clip>, at: i64) -> Option<(Ease, Vec<Ease>)>;
    fn generator_pattern(&self, kind: GeneratorKind, set: &GeneratorSettings) -> Option<Pattern>;
    fn title_checked(&self, title: &Title) -> Result<Title>;
    fn effect_checked(&self, effect: &Effect) -> Result<Effect>;
    fn grade_checked(&self, grade: &Grade) -> Result<()>;
    fn node_added(
        &self,
        grade: &Grade,
        add: GradeAdd,
        node: Option<u32>,
        frame: [f64; 2],
    ) -> Option<u32>;
    fn node_removed(&self, grade: &mut Grade, node: u32) -> Result<Vec<u32>>;
}

pub trait AiModels {
    fn missing(&self, model: Model) -> Vec<Need>;
    fn missing_for_speech(&self, files: &[&File]) -> Vec<Need>;
    fn has(&self, file: &File) -> bool;
    fn speech_gpu(&self) -> Option<String>;
    fn short_of_memory(&self, file: &File) -> Option<String>;
    fn masks_on_gpu(&self) -> bool;
    fn find_side(&self, subject: Subject, model: FindModel) -> u32;
    fn not_upscaled(
        &self,
        m: &Media,
        upscaler: Upscaler,
        timeline: TimelineSpace,
    ) -> Option<&'static str>;
}

pub trait Places {
    fn effect_frame(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        c: Timed<&Clip>,
        shown: Picture,
        at: i64,
    ) -> OnFrame;
    fn place(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        c: Timed<&Clip>,
        shown: &Picture,
        at: i64,
    ) -> Place;
    fn grade_windows(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clip: Option<Timed<&Clip>>,
        at: i64,
    ) -> [f64; 8];
    fn window_follow(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clip: Option<Timed<&Clip>>,
        w: &GradeWindow,
        at: i64,
    ) -> Option<[f64; 9]>;
    fn settle_picture(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clip: Timed<&Clip>,
        pic: &mut Picture,
        at: i64,
    );
    fn settle_grade(&self, p: &Project, sheet_id: &SheetId, g: &mut Grade, at: i64);
}

pub trait Exports {
    fn job_target(
        &self,
        params: &ExportParams,
        timeline: (TimelineId, Option<&str>),
        project: Option<&Project>,
        recorded: Option<&[PathBuf]>,
    ) -> (PathBuf, bool);
    fn command_line(&self, project: &Path, request: &Request) -> Option<String>;
    fn more_refused(&self, per_clip: bool, settings: &ExportSettings) -> Option<MoreRefused>;
}

pub trait System {
    fn build(&self) -> &'static str;
    fn preferences(&self) -> Result<Preferences>;
    fn speech_key(&self, service: SpeechService) -> Option<&'static str>;
    fn features(&self, adapter: &wgpu::Adapter) -> wgpu::Features;
    fn strips(&self, prefs: &Thumbnails) -> Box<dyn Strips>;
    fn scope_marks(
        &self,
        scope: Scope,
        shown: (TimelineSpace, Scopes),
        size: (u32, u32),
    ) -> Vec<Mark>;
    fn auto_colors(&self, p: &Project, sheet_id: &SheetId) -> TimelineSpace;
    fn ffmpeg_version(&self) -> String;
    fn ffmpeg_release(&self) -> String;
    fn pixel_depth(&self, format: &str) -> u8;
    fn pixel_chroma(&self, format: &str) -> Option<String>;
    fn decoder_label(&self, name: &str) -> Option<&'static str>;
    fn audio_outputs(&self, wake: Wake)
    -> Receiver<std::result::Result<Vec<OutputDevice>, String>>;
    fn themes(&self) -> Vec<Listed>;
    fn preferences_path(&self) -> PathBuf;
    fn lut_folder(&self) -> PathBuf;
    fn key_set(&self, name: &str) -> Result<KeySet>;
    fn dynamics_user_presets(&self) -> Vec<DynamicsUserPreset>;
    fn dynamics_preset_exists(&self, name: &str) -> bool;
    fn save_dynamics_preset(
        &self,
        name: &str,
        dynamics: &TrackDynamics<BusOrTrack>,
        overwrite: bool,
    ) -> Result<()>;
    fn delete_dynamics_preset(&self, name: &str) -> Result<()>;
    fn recent_projects(&self) -> Vec<PathBuf>;
}

pub trait Plugins {
    fn plugin_catalog(&self) -> PluginCatalog;
    fn scan_plugins(
        &self,
        prefs: &AudioPluginPrefs,
        clear_failed: bool,
        wake: Wake,
    ) -> Receiver<PluginCatalog>;
    fn open_plugin(
        &self,
        info: PluginInfo,
        initial: AudioPlugin,
        format: (u32, u16),
        native: Option<NativeAsk>,
        wake: Wake,
    ) -> Option<(Sender<PluginAsk>, Receiver<PluginNews>)>;
}

pub trait Titles {
    fn font_names(&self, fonts: &Fonts) -> FontNames;
    fn usual_font(&self, fonts: &Fonts) -> Option<String>;
    fn font_styles(&self, fonts: &Fonts, family: Option<&str>) -> Vec<String>;
    fn title_picture(
        &self,
        fonts: &Fonts,
        t: &Title,
        size: (u32, u32),
        timeline: u32,
    ) -> Option<Sprite>;
    fn title_letters(&self, fonts: &Fonts, t: &Title, size: (u32, u32)) -> Vec<Letters>;
    fn text_plus_letters(&self, fonts: &Fonts, t: &TextPlus, size: (u32, u32)) -> Option<Letters>;
    fn subtitle_picture(
        &self,
        fonts: &Fonts,
        shown: &Shown,
        style: &SubtitleStyle,
        size: (u32, u32),
    ) -> Vec<Sprite>;
    fn still_picture(&self, path: &Path, height: u32) -> Option<Image>;
}

pub trait SavedState {
    fn window_placement(&self, name: &str) -> Option<WindowPlacement>;
    fn save_window_placement(&self, name: &str, placement: &WindowPlacement);
    fn folders(&self) -> SavedFolders;
    fn save_folders(&self, folders: &SavedFolders);
    fn pool_options(&self) -> PoolOptions;
    fn save_pool_options(&self, options: &PoolOptions);
    fn mixer_options(&self) -> MixerOptions;
    fn save_mixer_options(&self, options: &MixerOptions);
    fn window_state(&self) -> WindowState;
    fn save_viewer_background(&self, background: ViewerBackground);
    fn save_timeline_options(&self, options: &TimelineOptions);
}

pub trait Ask:
    Edits + AiModels + Places + Exports + System + Plugins + Titles + SavedState + Sync
{
}

static ANSWERS: OnceLock<&'static dyn Ask> = OnceLock::new();

pub fn answer_with(answers: &'static dyn Ask) {
    let _ = ANSWERS.set(answers);
}

pub fn ask() -> &'static dyn Ask {
    *ANSWERS
        .get()
        .expect("the engine answers before the window asks")
}
