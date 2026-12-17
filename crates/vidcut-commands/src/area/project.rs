use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::export::{ExportOverride, ExportSettings};
use vidcut_project::model::ClipId;
use vidcut_project::speech::SpeechService;

use crate::area::{Area, push_clip_ref, push_clip_refs};
use crate::defaults::one;
use crate::types::{
    CacheDelete, ClipAttribute, ClipRef, PasteKeyTiming, ProjectSet, RegisterScope,
};
use crate::{OneOrMany, Request};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
#[allow(clippy::large_enum_variant)]
pub enum ProjectCommand {
    /// The whole project as JSON.
    #[serde(rename = "project.get")]
    ProjectGet {},
    /// Settings, counts, duration and marks.
    #[serde(rename = "project.summary")]
    ProjectSummary {},
    /// Change settings. A new `fps` converts every timeline that uses the
    /// project's settings: each part keeps its time, to the nearest frame.
    /// Then it returns `dropped_clips` and `dropped_transitions`, the counts
    /// that went. When the open timeline changes its rate, it also returns
    /// `playhead`, the playhead at the new rate.
    #[serde(rename = "project.set")]
    ProjectSet(ProjectSet),
    /// Create a project file. Without `fps` and a size, the first video
    /// added sets the project's format.
    #[serde(rename = "project.create")]
    ProjectCreate {
        /// The new `.vidcut` file.
        path: PathBuf,
        /// An OpenTimelineIO file to make the project from: `.otio`, an
        /// `.otioz` bundle (its media are unpacked next to it) or an `.otiod`
        /// bundle folder. A file vidcut wrote gives the project it holds,
        /// and takes no format. Another editor's timeline is imported. Without a format, the project then takes the file's
        /// frame rate and its first video's size. The new timeline takes
        /// the file's start timecode.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<PathBuf>,
        /// Frame rate, like `25`, `29.97` or `30000/1001`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<String>,
        /// Frame width, from 256 to 32768; give the height too. A side under
        /// 256 sets both sides to 256. Else a side over 32768 sets both to
        /// 32768.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        /// Frame height, from 256 to 32768; give the width too. A side under
        /// 256 sets both sides to 256. Else a side over 32768 sets both to
        /// 32768.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample_rate: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channels: Option<u16>,
        /// Count record timecode drop-frame (29.97, 59.94 and 119.88; decision D47).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drop_frame: Option<bool>,
    },
    /// The render cache of the timeline in the running GUI (`project.set`
    /// `render_cache`): the `mode`, each `part` that the mode renders with
    /// its `reasons` and the frames of it in the cache, whether the
    /// background render runs, and the `files` and `bytes` of the cache.
    #[serde(rename = "cache.status")]
    CacheStatus {},
    /// Renders the render cache of the timeline now, as `cache.status`
    /// answers. A running GUI starts its background render at once, also
    /// with `render_cache.background` off, and answers while it renders.
    /// Without a GUI, this process renders all that the mode renders, and
    /// then answers. A dry run renders nothing, and answers as `cache.status`.
    #[serde(rename = "cache.render")]
    CacheRender {},
    /// Delete Render Cache in the running GUI: `all` empties the render
    /// cache, `unused` keeps only the files with frames of this timeline,
    /// and `clips` deletes the files with frames where `clips` show. A dry
    /// run deletes nothing, and `deleted` tells how many files would go.
    #[serde(rename = "cache.delete")]
    CacheDelete {
        what: CacheDelete,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
    },
    /// Manage Render Cache: each project that vidcut opened on this
    /// computer, in `rows` by the folder of its render cache, with the
    /// `files` and `bytes` in that folder. Projects whose render cache is in
    /// one folder share a row. Each project has its `name`, its `library`
    /// (the folder of the file) and its `location`: `local`, or `network`
    /// when a network drive holds the file.
    #[serde(rename = "cache.list")]
    CacheList {},
    /// Clear Selected Cache: delete each cache file in the render cache
    /// folder of each given project file, also the cache files of other
    /// projects in that folder. Other files stay. There is no undo.
    #[serde(rename = "cache.clear")]
    CacheClear { projects: OneOrMany<PathBuf> },
    /// Probe a file without adding it.
    #[serde(rename = "probe")]
    Probe { path: PathBuf },
    /// List saved attribute registers (`project` stored in the project file and
    /// `global` stored in `registers.json`). Both scopes return when `scope` is
    /// omitted and a project is open.
    #[serde(rename = "registers.list")]
    RegistersList {
        #[serde(default)]
        scope: Option<RegisterScope>,
    },
    /// Save attributes from a clip into persistent register `slot` (`1` to `5`).
    /// In the running GUI, `clip` defaults to the first selected clip.
    #[serde(rename = "registers.save")]
    RegistersSave {
        slot: u8,
        #[serde(default)]
        scope: RegisterScope,
        #[serde(default)]
        clip: Option<ClipRef>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        attributes: Option<Vec<ClipAttribute>>,
        #[serde(default)]
        keyframes: Option<PasteKeyTiming>,
        #[serde(default)]
        ripple: Option<bool>,
    },
    /// Paste attributes from persistent register `slot` (`1` to `5`) onto
    /// `clips`, optionally overriding `attributes`, `keyframes`, or `ripple`.
    #[serde(rename = "registers.paste")]
    RegistersPaste {
        slot: u8,
        #[serde(default)]
        scope: RegisterScope,
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        attributes: Option<Vec<ClipAttribute>>,
        #[serde(default)]
        keyframes: Option<PasteKeyTiming>,
        #[serde(default)]
        ripple: Option<bool>,
    },
    /// Clear persistent register `slot` (`1` to `5`).
    #[serde(rename = "registers.clear")]
    RegistersClear {
        slot: u8,
        #[serde(default)]
        scope: RegisterScope,
    },
    /// Built-in and user export presets.
    #[serde(rename = "presets.list")]
    PresetsList {},
    #[serde(rename = "presets.get")]
    PresetsGet { name: String },
    /// Save a user preset (a TOML file in `~/.config/vidcut/presets`, on
    /// Windows in `%APPDATA%\vidcut`, on macOS in `~/Library/Application
    /// Support/vidcut`): `settings`, or preset `from` with `set` overrides.
    /// `quick_export` puts it in Quick Export.
    #[serde(rename = "presets.save")]
    PresetsSave {
        /// Any text but an empty one.
        name: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        quick_export: bool,
        #[serde(default)]
        settings: Option<ExportSettings>,
        /// Start from this preset's settings.
        #[serde(default)]
        from: Option<String>,
        /// Overrides like `video.quality=20`.
        #[serde(default)]
        set: Vec<ExportOverride>,
        /// Replace a user preset of that name (or shadow a built-in one).
        #[serde(default)]
        overwrite: bool,
    },
    /// Delete a user preset.
    #[serde(rename = "presets.delete")]
    PresetsDelete { name: String },
    /// Export a render preset (built-in or user) to a TOML file. Refuses an
    /// existing file unless `overwrite` is set.
    #[serde(rename = "presets.export")]
    PresetsExport {
        /// Preset name, as `presets.list` gives it.
        name: String,
        /// Destination `.toml` file path.
        path: PathBuf,
        /// Replace an existing file at `path`.
        #[serde(default)]
        overwrite: bool,
    },
    /// Import a render preset from a TOML file (as `presets.export` writes it)
    /// into the user presets folder.
    #[serde(rename = "presets.import")]
    PresetsImport {
        /// Source `.toml` file path.
        path: PathBuf,
        /// Override the preset name. Left out, uses the file's `name` field or
        /// its file stem.
        #[serde(default)]
        name: Option<String>,
        /// Replace a user preset of that name (or shadow a built-in one).
        #[serde(default)]
        overwrite: bool,
    },
    /// The LUTs that the menus list, read again now: the `.cube`, `.vlt`,
    /// `.clf` and `.xml` files in vidcut's LUT folder (`folder`, `LUT` in the
    /// folder of the preferences) and in the folders of `luts.folders` in the
    /// preferences (`folders`), with their subfolders. Each of `luts` has its
    /// `name` (the file name with no extension), `menu` (the subfolders it is
    /// in, the outer one first) and `path`. They come in the order of the
    /// menus: by their path in their folder, letter by letter. `media.set` and
    /// `project.set` take a path from here, or any other `.cube`, `.vlt`,
    /// `.clf` or `.xml` file. In an open GUI it is Update Lists: the menus get
    /// this list, and the viewers, the scopes and the thumbnails read their
    /// LUT files again.
    #[serde(rename = "luts.list")]
    LutsList {},
    /// Which GPU encoders work here (cached; `refresh` re-tests).
    #[serde(rename = "encoders.list")]
    EncodersList {
        #[serde(default)]
        refresh: bool,
    },
    /// Which codecs each GPU decoder here decodes: a short clip of each,
    /// made once and kept, decoded through on each.
    #[serde(rename = "decoders.list")]
    DecodersList {},
    /// The AI models and speech services that vidcut uses, and
    /// transcribe.cpp's library: each one's files (where they come from,
    /// size, SHA-256, and whether this computer has them), languages, kind
    /// of times, limits with their sources, and price.
    #[serde(rename = "models.list")]
    ModelsList {},
    /// Check one model (an `id` from `models.list`): the size and SHA-256 of
    /// each file, then load it and compare what it reports (languages, kind
    /// of times, longest audio, most speakers) with the catalog. A
    /// difference is an error that names the field. `download` fetches the
    /// files this computer doesn't have first. For `flashvsr`, the check
    /// puts its weights on the GPU, then frees them.
    #[serde(rename = "models.check")]
    ModelsCheck {
        model: String,
        #[serde(default)]
        download: bool,
    },
    /// Application preferences (`~/.config/vidcut/preferences.toml`, on
    /// Windows in `%APPDATA%\vidcut`, on macOS in `~/Library/Application
    /// Support/vidcut`) and what the disk cache holds, with its limit.
    #[serde(rename = "preferences.get")]
    PreferencesGet {},
    /// Change application preferences; what is left out stays. Turning the
    /// thumbnails' disk cache off empties it, and a lower `cache` limit
    /// evicts at once.
    #[serde(rename = "preferences.set")]
    PreferencesSet(vidcut_settings::preferences::PreferencesPatch),
    /// Put the preferences back to the defaults. The file is written anew,
    /// and the old one is kept next to it as `preferences.toml.bak`, or
    /// `preferences.toml.bak.2` and on when that is taken: a backup is never
    /// replaced.
    #[serde(rename = "preferences.reset")]
    PreferencesReset {},
    /// The keyboard shortcuts in force, one action each, with a few plain
    /// words where the action's name doesn't say what it does (spec §11).
    /// Ctrl and Alt are Cmd and Option on macOS. `level` names where the
    /// key of an action works: `app`, `transcription`, `effects` or
    /// `color`. `conflicts` gives the keys of an action that another action
    /// of its level also has, from an imported key file.
    #[serde(rename = "keys.list")]
    KeysList {
        /// Only the actions of this key, like `Ctrl+B`, at each level.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<String>")]
        key: Option<vidcut_settings::shortcuts::Combo>,
    },
    /// Give an action other keys in place of the ones it has (spec §11). A
    /// key belongs to one action: a key that another action has is refused,
    /// and the refusal names that action. A running GUI follows at once.
    #[serde(rename = "keys.set")]
    KeysSet {
        /// The action, as `keys.list` names it.
        action: vidcut_settings::shortcuts::Action,
        /// Its keys, like `Ctrl+Shift+Z`, `F5` or `+`. Cmd and Option are
        /// other names for Ctrl and Alt. On macOS, Control and Meta are the
        /// Control key. With no keys, the action has no key.
        #[serde(default)]
        #[schemars(with = "Vec<String>")]
        keys: Vec<vidcut_settings::shortcuts::Combo>,
    },
    /// Put the keys of the key set in force back (`keys.sets`). A key that
    /// another action has now is refused, and the refusal names that action.
    #[serde(rename = "keys.reset")]
    KeysReset {
        /// The action, as `keys.list` names it. Without it, every action.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<vidcut_settings::shortcuts::Action>,
    },
    /// The key sets (spec §11): vidcut's own keys, and the sets you saved
    /// or imported (`~/.config/vidcut/keys/NAME.toml`, on Windows in
    /// `%APPDATA%\vidcut`, on macOS in `~/Library/Application
    /// Support/vidcut`). `set` names the set that the keys in force come
    /// from, and `changed` tells if they differ from it. Each set of yours
    /// has a `base`: the built-in set that it changes. A set file that
    /// can't be read is left out and listed in `refused` with why.
    #[serde(rename = "keys.sets")]
    KeysSets {},
    /// Put a key set in force. Its keys replace the keys in force, with
    /// their changes. A running GUI follows at once.
    #[serde(rename = "keys.use")]
    KeysUse {
        /// The set's name, as `keys.sets` gives it; names match whatever
        /// their case.
        set: String,
    },
    /// Save the keys in force as a key set of yours. That set is then in
    /// force. Built-in sets can't be replaced.
    #[serde(rename = "keys.save")]
    KeysSave {
        /// Without `/ \ : * ? " < > |`; names match whatever their case.
        name: String,
        /// Replace your set of that name.
        #[serde(default)]
        overwrite: bool,
        /// The keys to save in place of the keys in force: each action whose
        /// keys differ from vidcut's own set, with its keys, like
        /// `{"play_forward": ["Ctrl+F12"]}`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<std::collections::BTreeMap<String, Vec<String>>>")]
        keys: Option<vidcut_settings::shortcuts::Custom>,
        /// The set that the keys come from, as `keys.sets` names it. Without
        /// it, the set in force. The new set keeps that set's `base`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
    },
    /// Delete one of your key sets. Built-in sets can't be deleted. When the
    /// set is in force, vidcut's own set is put in force.
    #[serde(rename = "keys.delete")]
    KeysDelete { name: String },
    /// Write a key set to a key file, for another computer or another
    /// editor (`keys.import`). The first line names the set's `base`. Then
    /// each command whose keys differ from the base has a line like
    /// `editUndo := Ctrl+Z`. An action without such a command has a line
    /// like `#vidcut ducking := Alt+D`. A built-in set gives only the first
    /// line. A file at the path is replaced.
    #[serde(rename = "keys.export")]
    KeysExport {
        /// The set's name, as `keys.sets` gives it.
        set: String,
        path: PathBuf,
    },
    /// Add a key set from a key file, as `keys.export` writes it, and put
    /// it in force. The commands that vidcut does not have are listed in
    /// `unknown_commands`. The keys that vidcut can't use, such as keypad
    /// keys, are listed in `unusable_keys`. A file can give one key to two
    /// actions of one level: both keep it, and `conflicts` lists it.
    #[serde(rename = "keys.import")]
    KeysImport {
        path: PathBuf,
        /// The set's name. Without it, the file's name without its
        /// extension.
        #[serde(default)]
        name: Option<String>,
        /// Replace your set of that name.
        #[serde(default)]
        overwrite: bool,
    },
    /// Keep a paid speech service's key in the system's keychain (macOS
    /// Keychain, Windows Credential Manager, the Secret Service on Linux).
    /// Without `key`, the CLI reads it from standard input. The key never
    /// goes into a file, a log or an answer.
    #[serde(rename = "services.set_key")]
    ServicesSetKey {
        service: SpeechService,
        #[serde(default)]
        key: Option<String>,
    },
    /// Take a paid speech service's key out of the system's keychain.
    #[serde(rename = "services.remove_key")]
    ServicesRemoveKey { service: SpeechService },
    /// Undo the last `steps` steps. When some of them moved the playhead,
    /// `playhead` is where it was before the oldest of those. The GUI puts
    /// the playhead there.
    #[serde(rename = "history.undo")]
    HistoryUndo {
        #[serde(default = "one")]
        steps: u32,
    },
    /// Redo the next `steps` steps. When some of them moved the playhead,
    /// `playhead` is where the newest of those put it. The GUI puts the
    /// playhead there.
    #[serde(rename = "history.redo")]
    HistoryRedo {
        #[serde(default = "one")]
        steps: u32,
    },
    /// Go to a step of the undo history as one action: undo or redo until
    /// `step` steps are done. 0 is the project before them all;
    /// `history.get` numbers the steps. The result gives `playhead` as
    /// `history.undo` and `history.redo` do.
    #[serde(rename = "history.go")]
    HistoryGo { step: usize },
    /// Name a step of the undo history as a version to come back to:
    /// `step` (default: the step the project is at; 0 is the project before
    /// them all). Naming a step again renames it. The names stay with the
    /// history, listed by `history.get` as `marks`.
    #[serde(rename = "history.mark")]
    HistoryMark {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<usize>,
        name: String,
    },
    /// Take the name off a step (default: the step the project is at).
    #[serde(rename = "history.unmark")]
    HistoryUnmark {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<usize>,
    },
    /// Bring back steps that a new change replaced after an undo: a
    /// version `history.get` lists in `branches`, by its `id`. The steps
    /// after where it branched off become a version of their own, so
    /// nothing is lost, and the project goes to the restored version's
    /// last step. A version inside another comes back with the versions
    /// holding it.
    #[serde(rename = "history.restore")]
    HistoryRestore { branch: u64 },
    /// The undo history. `steps` lists them oldest first, numbered from 1:
    /// each with its `label`, who made it (`by`: `gui`, `cli`, `mcp`, `ipc`
    /// or `file`, another program writing the project file, and a `name`
    /// the client gave), when (`time`, milliseconds since 1970 UTC), the
    /// clips and frames it changed (`clips`, `spans`), the frames of the
    /// playhead before and after it where it moved the playhead
    /// (`playhead`), the commands of an `apply` (`parts`), when the GUI
    /// that made it opened the project
    /// (`opened`), its `id`, the `request` that made it (its `method` and
    /// `params`; none for a `file` step) and its `kind` (that method), and
    /// whether it is `done` (redo steps are not). `at` is the step the
    /// project is at. `groups` are runs of steps one client made in a row
    /// (an agent's edits). `branches` are steps a new change replaced after
    /// an undo, kept as versions to restore (`history.restore`), each
    /// `after` the step it branched from; `marks` are named steps
    /// (`history.mark`). `undo_steps` and `redo_steps` count the steps;
    /// `undo` and `redo` are the newest 100 labels of each, newest first.
    #[serde(rename = "history.get")]
    HistoryGet {
        /// The first step `steps` lists (default: the newest `limit`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<usize>,
        /// How many steps `steps` lists (default 100).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        /// Also say what changed from this step to the project as it is
        /// (`since`): clips added, deleted, moved and trimmed, dissolves,
        /// cross fades, markers, media, tracks, bins, In and Out marks and
        /// settings. For a step still to redo it says what redoing to it
        /// brings, with `redo` true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<usize>,
        /// With `since`, a version from `branches`, by its `id`: `since`
        /// counts its steps from 1, and the answer says what going from the
        /// project as it is to that step of the version brings.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<u64>,
    },
    /// Apply requests atomically as one undo step.
    #[serde(rename = "apply")]
    Apply {
        commands: Vec<Request>,
        #[serde(default)]
        label: Option<String>,
    },
    /// Open (or with `create`, create) a project in the running GUI. An
    /// OpenTimelineIO file opens as a new project file made from it, as
    /// `project.create` with `from` makes it.
    #[serde(rename = "project.open")]
    ProjectOpen {
        path: PathBuf,
        #[serde(default)]
        create: bool,
        /// With `create`, replace a file already there with the new project
        /// (and fresh history) instead of opening it.
        #[serde(default)]
        force: bool,
        /// For an OpenTimelineIO file: the project file to make (default:
        /// next to it, named alike, like `cut.vidcut` for `cut.otio`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save_as: Option<PathBuf>,
        /// With `create` or an OpenTimelineIO file, the new project's frame
        /// rate, like `25`, `29.97` or `30000/1001`. Without a rate and a
        /// size, the first video added sets the format.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<String>,
        /// With `create` or an OpenTimelineIO file, the new project's frame
        /// width; give the height too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        /// With `create` or an OpenTimelineIO file, the new project's frame
        /// height; give the width too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        /// With `create` or an OpenTimelineIO file, count record timecode
        /// drop-frame (29.97, 59.94 and 119.88; decision D47).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drop_frame: Option<bool>,
    },
    /// JSON Schema of the protocol, or of one method's params.
    #[serde(rename = "schema")]
    Schema {
        #[serde(default)]
        method: Option<String>,
    },
    /// Report dependencies (FFmpeg and the parts of it this build lacks,
    /// the audio device, GPUs).
    #[serde(rename = "doctor")]
    Doctor {},
    /// Reset vidcut to a fresh install's state: the preferences, the caches
    /// (thumbnails, waveforms, measurements, encoder detection, shaders),
    /// the undo histories (but those of projects a running GUI has open),
    /// the recent projects, view settings, the window's size and place, and
    /// remembered folders. Projects,
    /// media and proxies stay, but those in vidcut's cache: made without a
    /// project, into no proxy folder of your own. It refuses while another vidcut GUI runs, which
    /// would write its settings back: reset from that GUI's Preferences.
    /// `--dry-run` lists what would go.
    #[serde(rename = "reset")]
    Reset {
        /// Also delete what you saved: presets, themes, looks and the LUTs in
        /// vidcut's LUT folder.
        #[serde(default)]
        saved: bool,
        /// Keep what was downloaded or paid for: the speech models, and the
        /// paid services' replies kept to use again.
        #[serde(default)]
        keep_downloads: bool,
    },
}

impl Area for ProjectCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::ProjectGet {} => "project.get",
            Self::ProjectSummary {} => "project.summary",
            Self::ProjectSet(_) => "project.set",
            Self::ProjectCreate { .. } => "project.create",
            Self::CacheStatus {} => "cache.status",
            Self::CacheRender {} => "cache.render",
            Self::CacheDelete { .. } => "cache.delete",
            Self::CacheList {} => "cache.list",
            Self::CacheClear { .. } => "cache.clear",
            Self::Probe { .. } => "probe",
            Self::RegistersList { .. } => "registers.list",
            Self::RegistersSave { .. } => "registers.save",
            Self::RegistersPaste { .. } => "registers.paste",
            Self::RegistersClear { .. } => "registers.clear",
            Self::PresetsList {} => "presets.list",
            Self::PresetsGet { .. } => "presets.get",
            Self::PresetsSave { .. } => "presets.save",
            Self::PresetsDelete { .. } => "presets.delete",
            Self::PresetsExport { .. } => "presets.export",
            Self::PresetsImport { .. } => "presets.import",
            Self::LutsList {} => "luts.list",
            Self::EncodersList { .. } => "encoders.list",
            Self::DecodersList {} => "decoders.list",
            Self::ModelsList {} => "models.list",
            Self::ModelsCheck { .. } => "models.check",
            Self::PreferencesGet {} => "preferences.get",
            Self::PreferencesSet(_) => "preferences.set",
            Self::PreferencesReset {} => "preferences.reset",
            Self::KeysList { .. } => "keys.list",
            Self::KeysSet { .. } => "keys.set",
            Self::KeysReset { .. } => "keys.reset",
            Self::KeysSets {} => "keys.sets",
            Self::KeysUse { .. } => "keys.use",
            Self::KeysSave { .. } => "keys.save",
            Self::KeysDelete { .. } => "keys.delete",
            Self::KeysExport { .. } => "keys.export",
            Self::KeysImport { .. } => "keys.import",
            Self::ServicesSetKey { .. } => "services.set_key",
            Self::ServicesRemoveKey { .. } => "services.remove_key",
            Self::HistoryUndo { .. } => "history.undo",
            Self::HistoryRedo { .. } => "history.redo",
            Self::HistoryGo { .. } => "history.go",
            Self::HistoryMark { .. } => "history.mark",
            Self::HistoryUnmark { .. } => "history.unmark",
            Self::HistoryRestore { .. } => "history.restore",
            Self::HistoryGet { .. } => "history.get",
            Self::Apply { .. } => "apply",
            Self::ProjectOpen { .. } => "project.open",
            Self::Schema { .. } => "schema",
            Self::Doctor {} => "doctor",
            Self::Reset { .. } => "reset",
        }
    }

    fn is_live(&self) -> bool {
        matches!(
            self,
            Self::ProjectOpen { .. } | Self::CacheStatus {} | Self::CacheDelete { .. }
        )
    }

    fn is_projectless(&self) -> bool {
        matches!(
            self,
            Self::Schema { .. }
                | Self::Doctor {}
                | Self::Reset { .. }
                | Self::Probe { .. }
                | Self::ProjectCreate { .. }
                | Self::PresetsList {}
                | Self::PresetsGet { .. }
                | Self::PresetsSave { .. }
                | Self::PresetsDelete { .. }
                | Self::PresetsExport { .. }
                | Self::PresetsImport { .. }
                | Self::LutsList {}
                | Self::EncodersList { .. }
                | Self::DecodersList {}
                | Self::ModelsList {}
                | Self::ModelsCheck { .. }
                | Self::PreferencesGet {}
                | Self::PreferencesSet(_)
                | Self::PreferencesReset {}
                | Self::KeysList { .. }
                | Self::KeysSet { .. }
                | Self::KeysReset { .. }
                | Self::KeysSets {}
                | Self::KeysUse { .. }
                | Self::KeysSave { .. }
                | Self::KeysDelete { .. }
                | Self::KeysExport { .. }
                | Self::KeysImport { .. }
                | Self::ServicesSetKey { .. }
                | Self::ServicesRemoveKey { .. }
                | Self::CacheList {}
                | Self::CacheClear { .. }
                | Self::RegistersList {
                    scope: Some(RegisterScope::Global)
                }
                | Self::RegistersClear {
                    scope: RegisterScope::Global,
                    ..
                }
        )
    }

    fn reads(&self) -> bool {
        matches!(
            self,
            Self::ProjectGet {}
                | Self::ProjectSummary {}
                | Self::ProjectCreate { .. }
                | Self::Probe { .. }
                | Self::HistoryGet { .. }
                | Self::Schema { .. }
                | Self::Doctor {}
                | Self::Reset { .. }
                | Self::ModelsList {}
                | Self::ModelsCheck { .. }
                | Self::PresetsList {}
                | Self::PresetsGet { .. }
                | Self::PresetsSave { .. }
                | Self::PresetsDelete { .. }
                | Self::PresetsExport { .. }
                | Self::PresetsImport { .. }
                | Self::LutsList {}
                | Self::EncodersList { .. }
                | Self::DecodersList {}
                | Self::PreferencesGet {}
                | Self::PreferencesSet(_)
                | Self::PreferencesReset {}
                | Self::KeysList { .. }
                | Self::KeysSet { .. }
                | Self::KeysReset { .. }
                | Self::KeysSets {}
                | Self::KeysUse { .. }
                | Self::KeysSave { .. }
                | Self::KeysDelete { .. }
                | Self::KeysExport { .. }
                | Self::KeysImport { .. }
                | Self::ServicesSetKey { .. }
                | Self::ServicesRemoveKey { .. }
                | Self::CacheList {}
                | Self::CacheClear { .. }
                | Self::RegistersList { .. }
                | Self::RegistersSave { .. }
                | Self::RegistersClear { .. }
        )
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::Probe { path }
            | Self::KeysExport { path, .. }
            | Self::KeysImport { path, .. }
            | Self::PresetsExport { path, .. }
            | Self::PresetsImport { path, .. } => vec![path],
            Self::CacheClear { projects } => projects.iter_mut().collect(),
            Self::ProjectOpen { path, save_as, .. } => {
                std::iter::once(path).chain(save_as.iter_mut()).collect()
            }
            Self::ProjectCreate { path, from, .. } => {
                std::iter::once(path).chain(from.iter_mut()).collect()
            }
            Self::Apply { commands, .. } => {
                commands.iter_mut().flat_map(Request::paths_mut).collect()
            }
            Self::ProjectSet(set) => set
                .input_lut
                .iter_mut()
                .chain(set.output_lut.iter_mut())
                .chain(set.video_monitor_lut.iter_mut())
                .chain(set.color_viewer_lut.iter_mut())
                .chain(set.scopes_lut.iter_mut())
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn clip_ids(&self, out: &mut Vec<ClipId>) {
        match self {
            Self::CacheDelete {
                clips: Some(clips), ..
            } => push_clip_refs(clips.iter(), out),
            Self::RegistersSave {
                clip: Some(clip), ..
            } => push_clip_ref(clip, out),
            Self::RegistersPaste { clips, .. } => push_clip_refs(clips.iter(), out),
            Self::Apply { commands, .. } => {
                for command in commands {
                    command.area().clip_ids(out);
                }
            }
            _ => {}
        }
    }
}
