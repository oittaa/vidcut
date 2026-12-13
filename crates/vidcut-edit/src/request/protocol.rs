use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::*;

/// One value or a list (`"c1"` or `["c1", "c2"]`).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for OneOrMany<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::Array(items) => items
                .into_iter()
                .map(|v| T::deserialize(v).map_err(D::Error::custom))
                .collect::<Result<_, _>>()
                .map(Self::Many),
            v => T::deserialize(v).map(Self::One).map_err(D::Error::custom),
        }
    }
}

impl<T: Clone> OneOrMany<T> {
    pub fn to_vec(&self) -> Vec<T> {
        match self {
            Self::One(v) => vec![v.clone()],
            Self::Many(v) => v.clone(),
        }
    }
}

impl<T> OneOrMany<T> {
    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, T> {
        match self {
            Self::One(v) => std::slice::from_mut(v).iter_mut(),
            Self::Many(v) => v.iter_mut(),
        }
    }
}

pub fn protocol_schema() -> &'static serde_json::Value {
    static SCHEMA: OnceLock<serde_json::Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        std::thread::Builder::new()
            .name("vidcut-schema".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                serde_json::to_value(schemars::schema_for!(Request)).expect("protocol schema")
            })
            .expect("schema thread")
            .join()
            .expect("schema thread join")
    })
}

pub fn method_names(variant: &serde_json::Value) -> Vec<&str> {
    let method = &variant["properties"]["method"];
    match method.get("const").and_then(serde_json::Value::as_str) {
        Some(name) => vec![name],
        None => method
            .get("enum")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect(),
    }
}

pub fn resolve_ref<'a>(
    schema: &'a serde_json::Value,
    defs: &'a serde_json::Map<String, serde_json::Value>,
) -> &'a serde_json::Value {
    static NULL: serde_json::Value = serde_json::Value::Null;
    let mut schema = schema;
    for _ in 0..8 {
        match schema
            .get("$ref")
            .and_then(serde_json::Value::as_str)
            .and_then(|r| r.strip_prefix("#/$defs/"))
        {
            Some(name) => schema = defs.get(name).unwrap_or(&NULL),
            None => break,
        }
    }
    schema
}

pub(super) fn method_params() -> &'static HashMap<String, HashSet<String>> {
    static PARAMS: OnceLock<HashMap<String, HashSet<String>>> = OnceLock::new();
    PARAMS.get_or_init(|| {
        let root = protocol_schema();
        let empty = serde_json::Map::new();
        let defs = root["$defs"].as_object().unwrap_or(&empty);
        let mut out = HashMap::new();
        for variant in root["oneOf"].as_array().into_iter().flatten() {
            let mut names = HashSet::new();
            if let Some(params) = variant.pointer("/properties/params") {
                parameter_names(params, defs, &mut names, 0);
            }
            for method in method_names(variant) {
                out.insert(method.to_string(), names.clone());
            }
        }
        out
    })
}

fn parameter_names(
    schema: &serde_json::Value,
    defs: &serde_json::Map<String, serde_json::Value>,
    out: &mut HashSet<String>,
    depth: u8,
) {
    if depth == 8 {
        return;
    }
    let schema = resolve_ref(schema, defs);
    if let Some(props) = schema
        .get("properties")
        .and_then(serde_json::Value::as_object)
    {
        out.extend(props.keys().cloned());
    }
    for key in ["allOf", "anyOf", "oneOf"] {
        let Some(items) = schema.get(key).and_then(serde_json::Value::as_array) else {
            continue;
        };
        for item in items {
            parameter_names(item, defs, out, depth + 1);
        }
    }
}

#[derive(Deserialize)]
struct Batch {
    commands: Vec<serde_json::Value>,
    label: Option<String>,
}

const MOST_EXACT: f64 = 9_007_199_254_740_992.0;

fn past_exact(v: &serde_json::Value) -> Option<&serde_json::Number> {
    match v {
        serde_json::Value::Number(n) => {
            n.as_f64().is_none_or(|x| x.abs() > MOST_EXACT).then_some(n)
        }
        serde_json::Value::Array(list) => list.iter().find_map(past_exact),
        serde_json::Value::Object(map) => {
            let own = map.iter().filter(|(key, _)| *key != "otio");
            own.map(|(_, v)| v).find_map(past_exact)
        }
        _ => None,
    }
}

fn batch(params: serde_json::Value) -> Result<Request, String> {
    let Batch { commands, label } =
        serde_json::from_value(params).map_err(|e| format!("invalid params for apply: {e}"))?;
    let commands = commands
        .into_iter()
        .enumerate()
        .map(|(i, command)| batched(command).map_err(|e| format!("entry {}: {e}", i + 1)))
        .collect::<Result<_, _>>()?;
    Ok(Request::Apply { commands, label })
}

fn batched(command: serde_json::Value) -> Result<Request, String> {
    let envelope = Envelope::from_json(command)?;
    if envelope.if_rev.is_some() || envelope.dry_run {
        return Err("put dry_run and if_rev on apply, not on its commands".into());
    }
    Ok(envelope.request)
}

impl Request {
    pub fn method(&self) -> String {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::Object(m)) => m
                .get("method")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            _ => String::new(),
        }
    }

    pub fn from_parts(method: &str, params: Option<serde_json::Value>) -> Result<Self, String> {
        let Some(known) = method_params().get(method) else {
            return Err(format!("unknown method {method:?}; see `vidcut schema`"));
        };
        let params = match params {
            None | Some(serde_json::Value::Null) => serde_json::json!({}),
            Some(params) => params,
        };
        if let Some(given) = params.as_object() {
            let unknown: Vec<&str> = given
                .iter()
                .filter(|(key, value)| !value.is_null() && !known.contains(key.as_str()))
                .map(|(key, _)| key.as_str())
                .collect();
            if !unknown.is_empty() {
                return Err(format!(
                    "unknown parameter(s) {} for {method}; see `vidcut schema {method}`",
                    unknown.join(", ")
                ));
            }
        }
        if let Some(n) = past_exact(&params) {
            return Err(format!(
                "invalid params for {method}: the number {n} is too large"
            ));
        }
        if method == "apply" {
            return batch(params);
        }
        serde_json::from_value(serde_json::json!({ "method": method, "params": params }))
            .map_err(|e| format!("invalid params for {method}: {e}"))
    }

    pub fn is_live(&self) -> bool {
        matches!(
            self,
            Self::ProjectOpen { .. }
                | Self::ViewerSet { .. }
                | Self::ViewerMarksSet { .. }
                | Self::ViewerMarksClear {}
                | Self::ViewerFrame { .. }
                | Self::ViewerLoad { .. }
                | Self::ViewerMatchFrame { .. }
                | Self::ViewerSwap {}
                | Self::PlayerPlay { .. }
                | Self::PlayerPause { .. }
                | Self::PlayerToggle { .. }
                | Self::PlayerSeek { .. }
                | Self::PlayerStep { .. }
                | Self::PlayerState {}
                | Self::PlayerMute { .. }
                | Self::PlayerStats { .. }
                | Self::PlayerAudioScrubbing { .. }
                | Self::PlayerPostRoll { .. }
                | Self::PlayerLoop { .. }
                | Self::PlayerBounds { .. }
                | Self::PlayerFastReview { .. }
                | Self::MixerPreview { .. }
                | Self::LoudnessGet {}
                | Self::LoudnessSet { .. }
                | Self::LoudnessReset {}
                | Self::PoolSet { .. }
                | Self::SelectionGet {}
                | Self::SelectionSet { .. }
                | Self::GuiScreenshot { .. }
                | Self::GuiLog { .. }
                | Self::GuiWindow { .. }
                | Self::GuiQuit {}
                | Self::GuiShow { .. }
                | Self::GuiClose { .. }
                | Self::GuiViewerOverlay { .. }
                | Self::GuiPage { .. }
                | Self::GuiNodes { .. }
                | Self::GuiGradeNodes { .. }
                | Self::GuiNodeView { .. }
                | Self::GuiGallery { .. }
                | Self::GuiWipe { .. }
                | Self::GuiSplitScreen { .. }
                | Self::GuiViewers { .. }
                | Self::GuiPageTime { .. }
                | Self::GuiKeyframes { .. }
                | Self::GuiState {}
                | Self::GuiOnly { .. }
                | Self::GuiAutomation { .. }
                | Self::GuiMixer { .. }
                | Self::GuiElasticView { .. }
                | Self::GuiSourceTracks { .. }
                | Self::GuiTarget { .. }
                | Self::GuiTimeline(_)
                | Self::GuiStackedTimelines { .. }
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
                | Self::GuiTrimEditor { .. }
                | Self::GuiDynamicTrim { .. }
                | Self::GuiEditTool { .. }
                | Self::JobsList {}
                | Self::JobsGet { .. }
                | Self::JobsCancel { .. }
                | Self::JobsPause { .. }
                | Self::JobsResume { .. }
                | Self::JobsRewind { .. }
                | Self::JobsWait { .. }
                | Self::CacheStatus {}
                | Self::CacheDelete { .. }
        )
    }

    pub fn is_projectless(&self) -> bool {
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
                | Self::LooksList { .. }
                | Self::LooksSave { .. }
                | Self::LooksDelete { .. }
                | Self::DynamicsPresetsList {}
                | Self::DynamicsPresetsSave { track: None, .. }
                | Self::DynamicsPresetsDelete { .. }
                | Self::LutsList {}
                | Self::PluginsList { .. }
                | Self::PluginsParams { .. }
                | Self::PluginsRescan { .. }
                | Self::EncodersList { .. }
                | Self::DecodersList {}
                | Self::ModelsList {}
                | Self::ModelsCheck { .. }
                | Self::PreferencesGet {}
                | Self::PreferencesSet(_)
                | Self::PreferencesReset {}
                | Self::ViewerGuides { .. }
                | Self::ViewerScopes { .. }
                | Self::EffectsFavorites { .. }
                | Self::KeysList { .. }
                | Self::KeysSet { .. }
                | Self::KeysReset { .. }
                | Self::KeysSets {}
                | Self::KeysUse { .. }
                | Self::KeysSave { .. }
                | Self::KeysDelete { .. }
                | Self::KeysExport { .. }
                | Self::KeysImport { .. }
                | Self::IndexLayoutsList {}
                | Self::IndexLayoutsSave { .. }
                | Self::IndexLayoutsUse { .. }
                | Self::IndexLayoutsDelete { .. }
                | Self::ServicesSetKey { .. }
                | Self::ServicesRemoveKey { .. }
                | Self::CacheList {}
                | Self::CacheClear { .. }
                | Self::VoicesList {}
                | Self::VoicesRename { .. }
                | Self::VoicesRemove { .. }
                | Self::RegistersList {
                    scope: Some(crate::registers::RegisterScope::Global),
                }
                | Self::RegistersClear {
                    scope: crate::registers::RegisterScope::Global,
                    ..
                }
        )
    }

    pub fn in_queue(&self) -> bool {
        matches!(
            self,
            Self::RenderAdd(_)
                | Self::RenderUpdate { .. }
                | Self::RenderRemove { .. }
                | Self::RenderMove { .. }
                | Self::RenderRename { .. }
                | Self::RenderClear { .. }
                | Self::RenderClearStatus { .. }
                | Self::RenderEnded { .. }
        )
    }

    pub fn is_mutation(&self) -> bool {
        if let Self::MediaTranscribe { speech, .. } = self {
            return speech.speakers;
        }
        !self.is_live()
            && !matches!(
                self,
                Self::ProjectGet {}
                    | Self::SpeakersList {}
                    | Self::ProjectSummary {}
                    | Self::ProjectCreate { .. }
                    | Self::TrackList {}
                    | Self::BusList {}
                    | Self::VcaList {}
                    | Self::AutomationList { .. }
                    | Self::AutomationCopy { .. }
                    | Self::BinsList {}
                    | Self::MarksGet { .. }
                    | Self::KeyframesList { .. }
                    | Self::KeyframesCopy { .. }
                    | Self::GradeCopy { .. }
                    | Self::GradeWindowCopy { .. }
                    | Self::GalleryGet {}
                    | Self::GalleryExport { .. }
                    | Self::GalleryAlbumList {}
                    | Self::ColorGroupGet {}
                    | Self::GalleryMemoryList {}
                    | Self::MarkersList { .. }
                    | Self::MarkersExport { .. }
                    | Self::TimelineIndex { .. }
                    | Self::IndexLayoutsList {}
                    | Self::IndexLayoutsSave { .. }
                    | Self::IndexLayoutsUse { .. }
                    | Self::IndexLayoutsDelete { .. }
                    | Self::SubtitlesList { .. }
                    | Self::TitlesList { .. }
                    | Self::GeneratorsList { .. }
                    | Self::PictureGet { .. }
                    | Self::RawGet { .. }
                    | Self::GradeGet { .. }
                    | Self::MotionList { .. }
                    | Self::SubtitlesExport { .. }
                    | Self::AnalyzeWords { .. }
                    | Self::MediaTranscriptsList { .. }
                    | Self::MediaTranscriptsRemove { .. }
                    | Self::MediaList {}
                    | Self::MediaGet { .. }
                    | Self::MediaDetails { .. }
                    | Self::MulticamLayout { .. }
                    | Self::MulticamList {}
                    | Self::MulticamRows { .. }
                    | Self::Probe { .. }
                    | Self::TimelineGet { .. }
                    | Self::TimelineList {}
                    | Self::TimelineAt { .. }
                    | Self::TimelineEditPoints {}
                    | Self::TimelineBoring { .. }
                    | Self::AnalyzeSilence { .. }
                    | Self::AnalyzeScenes { .. }
                    | Self::AnalyzeBlack { .. }
                    | Self::AnalyzeLoudness { .. }
                    | Self::AnalyzeDucking { .. }
                    | Self::StoryboardRender { .. }
                    | Self::HistoryGet { .. }
                    | Self::Schema { .. }
                    | Self::Doctor {}
                    | Self::Reset { .. }
                    | Self::ModelsList {}
                    | Self::ModelsCheck { .. }
                    | Self::ExportPlan(_)
                    | Self::ExportStart(_)
                    | Self::RenderList { .. }
                    | Self::RenderStart { .. }
                    | Self::FrameRender { .. }
                    | Self::FrameScope { .. }
                    | Self::PresetsList {}
                    | Self::PresetsGet { .. }
                    | Self::PresetsSave { .. }
                    | Self::PresetsDelete { .. }
                    | Self::PresetsExport { .. }
                    | Self::PresetsImport { .. }
                    | Self::LooksList { .. }
                    | Self::LooksSave { .. }
                    | Self::LooksDelete { .. }
                    | Self::DynamicsPresetsList {}
                    | Self::DynamicsPresetsSave { .. }
                    | Self::DynamicsPresetsDelete { .. }
                    | Self::LutsList {}
                    | Self::PluginsList { .. }
                    | Self::PluginsParams { .. }
                    | Self::PluginsRescan { .. }
                    | Self::EncodersList { .. }
                    | Self::DecodersList {}
                    | Self::PreferencesGet {}
                    | Self::PreferencesSet(_)
                    | Self::PreferencesReset {}
                    | Self::ViewerGuides { .. }
                    | Self::ViewerScopes { .. }
                    | Self::EffectsFavorites { .. }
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
                    | Self::EditCopy { .. }
                    | Self::EditCopyRanges { .. }
                    | Self::CacheList {}
                    | Self::CacheClear { .. }
                    | Self::VoicesList {}
                    | Self::VoicesSave { .. }
                    | Self::VoicesRename { .. }
                    | Self::VoicesRemove { .. }
                    | Self::RegistersList { .. }
                    | Self::RegistersSave { .. }
                    | Self::RegistersClear { .. }
            )
    }

    pub fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::MediaAdd { paths, .. } => paths.iter_mut().collect(),
            Self::MediaRelink { path, search, .. } => {
                path.iter_mut().chain(search.iter_mut()).collect()
            }
            Self::MediaAddFolder { path, .. }
            | Self::Probe { path }
            | Self::KeysExport { path, .. }
            | Self::KeysImport { path, .. }
            | Self::PresetsExport { path, .. }
            | Self::PresetsImport { path, .. }
            | Self::GalleryExport { path, .. }
            | Self::SubtitlesExport { out: path, .. } => vec![path],
            Self::GalleryImport {
                paths, output_lut, ..
            } => paths
                .iter_mut()
                .chain(output_lut.iter_mut().filter(|p| !p.as_os_str().is_empty()))
                .collect(),
            Self::SubtitlesImport { path, .. } => path.iter_mut().collect(),
            Self::TimelineIndex { out, .. } => out.iter_mut().collect(),
            Self::MarkersExport { out, .. } => vec![out],
            Self::CacheClear { projects } => projects.iter_mut().collect(),
            Self::SubtitlesTranscribe { speech, .. }
            | Self::AnalyzeWords { speech, .. }
            | Self::MediaTranscribe { speech, .. } => speech
                .model_file
                .iter_mut()
                .chain(speech.vad_file.iter_mut())
                .collect(),
            Self::ProjectOpen { path, save_as, .. } => {
                std::iter::once(path).chain(save_as.iter_mut()).collect()
            }
            Self::ProjectCreate { path, from, .. } => {
                std::iter::once(path).chain(from.iter_mut()).collect()
            }
            Self::TimelineImport {
                path,
                search,
                unpack,
                ..
            } => path
                .iter_mut()
                .chain(search.iter_mut())
                .chain(unpack.iter_mut())
                .collect(),
            Self::ExportPlan(p)
            | Self::ExportStart(p)
            | Self::RenderAdd(p)
            | Self::RenderUpdate { export: p, .. } => vec![&mut p.output],
            Self::FrameRender { out, .. }
            | Self::FrameScope { out, .. }
            | Self::StoryboardRender { out, .. }
            | Self::GuiScreenshot { out, .. } => vec![out],
            Self::Apply { commands, .. } => commands.iter_mut().flat_map(Self::paths_mut).collect(),
            Self::MediaSet { input_lut, .. } => input_lut
                .iter_mut()
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
            Self::ProjectSet(set) => set
                .input_lut
                .iter_mut()
                .chain(set.output_lut.iter_mut())
                .chain(set.video_monitor_lut.iter_mut())
                .chain(set.color_viewer_lut.iter_mut())
                .chain(set.scopes_lut.iter_mut())
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
            Self::CompSet { change, .. } => change
                .image_file
                .iter_mut()
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientKind {
    Gui,
    Cli,
    Mcp,
    Ipc,
    File,
    #[serde(other)]
    Other,
}

impl ClientKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gui => "GUI",
            Self::Cli => "CLI",
            Self::Mcp => "MCP",
            Self::Ipc => "IPC",
            Self::File => "File",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Client {
    pub kind: ClientKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Client {
    pub fn new(kind: ClientKind, name: Option<String>) -> Self {
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        Self { kind, name }
    }

    pub fn shown(&self) -> String {
        match &self.name {
            Some(n) => n.clone(),
            None => self.kind.name().to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub request: Request,
    pub if_rev: Option<u64>,
    pub dry_run: bool,
    pub client: Option<Client>,
}

impl Envelope {
    pub fn new(request: Request) -> Self {
        Self {
            request,
            if_rev: None,
            dry_run: false,
            client: None,
        }
    }

    pub fn by(mut self, client: Client) -> Self {
        self.client = Some(client);
        self
    }

    pub fn normalized(mut self) -> Self {
        if self.dry_run
            && let Request::ExportStart(params) = self.request
        {
            self.request = Request::ExportPlan(params);
        }
        self
    }

    pub fn check_rev(&self, rev: u64) -> vidcut_project::Result<()> {
        match self.if_rev {
            Some(want) if want != rev && !self.request.is_projectless() => {
                Err(vidcut_project::Error::conflict(format!(
                    "project is at revision {rev}, not {want}; re-read it and retry"
                )))
            }
            _ => Ok(()),
        }
    }

    pub fn from_json(value: serde_json::Value) -> Result<Self, String> {
        let serde_json::Value::Object(mut obj) = value else {
            return Err("a request must be a JSON object with \"method\"".into());
        };
        let method = obj
            .remove("method")
            .and_then(|m| m.as_str().map(str::to_string))
            .ok_or("missing \"method\"")?;
        let client = match obj.remove("client") {
            Some(v) => Some(
                serde_json::from_value::<Client>(v)
                    .map_err(|e| format!("client: {e}"))
                    .map(|c| Client::new(c.kind, c.name))?,
            ),
            None => None,
        };
        let mut params = obj.remove("params");
        let mut take = |key: &str| -> Option<serde_json::Value> {
            obj.remove(key).or_else(|| {
                params
                    .as_mut()
                    .and_then(|p| p.as_object_mut())
                    .and_then(|p| p.remove(key))
            })
        };
        let if_rev = match take("if_rev") {
            Some(v) => Some(v.as_u64().ok_or("if_rev must be a non-negative integer")?),
            None => None,
        };
        let dry_run = match take("dry_run") {
            Some(v) => v.as_bool().ok_or("dry_run must be a boolean")?,
            None => false,
        };
        Ok(Self {
            request: Request::from_parts(&method, params)?,
            if_rev,
            dry_run,
            client,
        })
    }
}

/// Ids touched by a mutation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modified: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<String>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty() && self.modified.is_empty() && self.deleted.is_empty()
    }
}

/// The reply to a request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Response {
    /// Project revision after the request (unchanged for queries and dry runs).
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Changes::is_empty")]
    pub changes: Changes,
    /// Method-specific result.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub result: serde_json::Value,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// Where the request ran: `headless` or `gui:<pid>`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub via: String,
    /// Problems that did not fail the request. An undo history that could
    /// not be written is one: the edit is saved, and the text says so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}
