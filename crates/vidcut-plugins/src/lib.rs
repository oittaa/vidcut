use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

pub trait CatalogStore: Send + Sync {
    fn load(&self) -> PluginCatalog;
    fn save(&self, catalog: &PluginCatalog);
}

static STORE: OnceLock<&'static dyn CatalogStore> = OnceLock::new();

pub fn set_store(store: &'static dyn CatalogStore) {
    let _ = STORE.set(store);
}

fn load_stored() -> PluginCatalog {
    match STORE.get() {
        Some(s) => s.load(),
        None => {
            #[cfg(not(test))]
            vidcut_log::warn!("plugin catalog store is not configured");
            PluginCatalog::default()
        }
    }
}

fn save_stored(catalog: &PluginCatalog) {
    let Some(s) = STORE.get() else {
        #[cfg(not(test))]
        vidcut_log::warn!("plugin catalog store is not configured");
        return;
    };
    s.save(catalog);
}

use serde::{Deserialize, Serialize};
use vidcut_base::lru::Lru;
use vidcut_project::model::{AudioPlugin, PluginFormat};
use vidcut_project::plugins::{
    FailedPlugin, PluginCatalog, PluginInfo, PluginParamInfo, ScannedFile, encode_base64,
};

mod au;
mod clap;
mod instance;
mod native_ui;
mod vst3;
pub(crate) mod worker;

use instance::{Facts, Instance, Settings, Setup};
pub use worker::{HOST_FLAG, SCAN_FLAG, run_host_worker, run_scan_command};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanConfig {
    pub vst3: bool,
    pub au: bool,
    pub clap: bool,
    pub paths: Vec<PathBuf>,
    pub disabled: Vec<String>,
}

impl ScanConfig {
    fn format_enabled(&self, format: PluginFormat) -> bool {
        match format {
            PluginFormat::Vst3 => self.vst3,
            PluginFormat::Au => self.au,
            PluginFormat::Clap => self.clap,
        }
    }

    fn disabled_reason(&self, spec: &AudioPlugin) -> Option<String> {
        if !self.format_enabled(spec.format) {
            return Some(format!(
                "Audio plugin '{}' ({}) is disabled in Preferences.",
                spec.display_name(),
                spec.format.label()
            ));
        }
        if self
            .disabled
            .iter()
            .any(|d| d.eq_ignore_ascii_case(&spec.id))
        {
            return Some(format!(
                "Audio plugin '{}' is disabled in Preferences.",
                spec.display_name()
            ));
        }
        None
    }
}

impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            vst3: true,
            au: true,
            clap: true,
            paths: Vec::new(),
            disabled: Vec::new(),
        }
    }
}

const CATALOGS_KEPT: usize = 1;

#[derive(Clone, Default)]
pub struct CatalogCache(Arc<Mutex<Lru<(), PluginCatalog, CATALOGS_KEPT>>>);

impl CatalogCache {
    pub fn catalog(&self, config: &ScanConfig) -> PluginCatalog {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(cat) = TEST_CATALOG.with(|cell| cell.borrow().clone()) {
            return cat;
        }
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cat) = guard.get(&()) {
            return cat.clone();
        }
        let loaded = load_stored();
        if !loaded.plugins.is_empty() || !loaded.failed.is_empty() {
            guard.insert((), loaded.clone());
            return loaded;
        }
        drop(guard);
        scan_catalog(self, config, false)
    }

    pub fn refresh_catalog(&self, config: &ScanConfig, force_rescan: bool) -> PluginCatalog {
        scan_catalog(self, config, force_rescan)
    }
}

pub fn default_paths(format: PluginFormat) -> Vec<PathBuf> {
    match format {
        PluginFormat::Vst3 => default_vst3_paths(),
        PluginFormat::Clap => default_clap_paths(),
        PluginFormat::Au => Vec::new(),
    }
}

fn default_vst3_paths() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        let common = std::env::var_os("COMMONPROGRAMFILES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Common Files"));
        out.push(common.join("VST3"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            out.push(
                PathBuf::from(local)
                    .join("Programs")
                    .join("Common")
                    .join("VST3"),
            );
        }
        out
    }
    #[cfg(target_os = "macos")]
    {
        vec![
            PathBuf::from("/Library/Audio/Plug-Ins/VST3"),
            vidcut_system::dirs::home()
                .join("Library")
                .join("Audio")
                .join("Plug-Ins")
                .join("VST3"),
        ]
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        vec![
            PathBuf::from("/usr/lib/vst3"),
            PathBuf::from("/usr/local/lib/vst3"),
            vidcut_system::dirs::home().join(".vst3"),
        ]
    }
}

fn default_clap_paths() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        let common = std::env::var_os("COMMONPROGRAMFILES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Common Files"));
        out.push(common.join("CLAP"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            out.push(
                PathBuf::from(local)
                    .join("Programs")
                    .join("Common")
                    .join("CLAP"),
            );
        }
        out
    }
    #[cfg(target_os = "macos")]
    {
        vec![
            PathBuf::from("/Library/Audio/Plug-Ins/CLAP"),
            vidcut_system::dirs::home()
                .join("Library")
                .join("Audio")
                .join("Plug-Ins")
                .join("CLAP"),
        ]
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        vec![
            PathBuf::from("/usr/lib/clap"),
            PathBuf::from("/usr/local/lib/clap"),
            vidcut_system::dirs::home().join(".clap"),
        ]
    }
}

fn file_stamp(path: &Path) -> (u64, u64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    (mtime, meta.len())
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_CATALOG: std::cell::RefCell<Option<PluginCatalog>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(any(test, feature = "test-support"))]
pub fn with_test_catalog<R>(cat: PluginCatalog, f: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_CATALOG.with(|cell| *cell.borrow_mut() = None);
        }
    }
    TEST_CATALOG.with(|cell| *cell.borrow_mut() = Some(cat));
    let _reset = Reset;
    f()
}

fn discover_modules(config: &ScanConfig) -> Vec<(PluginFormat, PathBuf)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if config.vst3 {
        for root in default_paths(PluginFormat::Vst3)
            .into_iter()
            .chain(config.paths.iter().cloned())
        {
            walk_plugins(&root, "vst3", PluginFormat::Vst3, &mut seen, &mut out);
        }
    }
    if config.clap {
        for root in default_paths(PluginFormat::Clap)
            .into_iter()
            .chain(config.paths.iter().cloned())
        {
            walk_plugins(&root, "clap", PluginFormat::Clap, &mut seen, &mut out);
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

fn walk_plugins(
    dir: &Path,
    ext: &str,
    format: PluginFormat,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<(PluginFormat, PathBuf)>,
) {
    let Ok(real) = vidcut_system::dirs::canonical(dir) else {
        return;
    };
    if !seen.insert(real) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            let has_bin = match format {
                PluginFormat::Vst3 => vst3::resolve_binary(&path).is_some(),
                PluginFormat::Clap => clap::resolve_binary(&path).is_some(),
                PluginFormat::Au => false,
            };
            if has_bin {
                out.push((format, path));
            }
            continue;
        }
        if path.is_dir() {
            walk_plugins(&path, ext, format, seen, out);
        }
    }
}

fn scan_catalog(cache: &CatalogCache, config: &ScanConfig, force_rescan: bool) -> PluginCatalog {
    let previous = if force_rescan {
        PluginCatalog::default()
    } else {
        load_stored()
    };
    let prev_scanned: BTreeMap<(PluginFormat, PathBuf), &ScannedFile> = previous
        .scanned
        .iter()
        .map(|s| ((s.format, s.path.clone()), s))
        .collect();
    let prev_failed: BTreeMap<(PluginFormat, PathBuf), &FailedPlugin> = previous
        .failed
        .iter()
        .map(|f| ((f.format, f.path.clone()), f))
        .collect();

    let mut scanned = Vec::new();
    let mut plugins = Vec::new();
    let mut failed = Vec::new();

    for (format, path) in discover_modules(config) {
        let stamp_target = match format {
            PluginFormat::Vst3 => vst3::resolve_binary(&path).unwrap_or_else(|| path.clone()),
            PluginFormat::Clap => clap::resolve_binary(&path).unwrap_or_else(|| path.clone()),
            PluginFormat::Au => path.clone(),
        };
        let (mtime_secs, size) = file_stamp(&stamp_target);
        let key = (format, path.clone());
        if let Some(old) = prev_scanned.get(&key)
            && old.mtime_secs == mtime_secs
            && old.size == size
        {
            plugins.extend(old.plugins.iter().cloned());
            scanned.push((*old).clone());
            continue;
        }
        if let Some(old) = prev_failed.get(&key)
            && old.mtime_secs == mtime_secs
            && old.size == size
        {
            failed.push((*old).clone());
            continue;
        }
        let target = path.to_string_lossy();
        match worker::scan_isolated(format, &target) {
            Ok(found) => {
                plugins.extend(found.iter().cloned());
                scanned.push(ScannedFile {
                    format,
                    path,
                    mtime_secs,
                    size,
                    plugins: found,
                });
            }
            Err(error) => {
                let name = path
                    .file_stem()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                failed.push(FailedPlugin {
                    format,
                    path,
                    name,
                    error,
                    mtime_secs,
                    size,
                });
            }
        }
    }

    if config.au {
        for (id, name, _vendor) in au::list_ids() {
            if let Some(old) = previous
                .plugins
                .iter()
                .find(|p| p.format == PluginFormat::Au && p.id == id)
            {
                plugins.push(old.clone());
                continue;
            }
            match worker::scan_isolated(PluginFormat::Au, &id) {
                Ok(found) => plugins.extend(found),
                Err(error) => failed.push(FailedPlugin {
                    format: PluginFormat::Au,
                    path: PathBuf::from(&id),
                    name,
                    error,
                    mtime_secs: 0,
                    size: 0,
                }),
            }
        }
    }

    plugins.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.format.cmp(&b.format))
            .then_with(|| a.id.cmp(&b.id))
    });
    plugins.dedup_by(|a, b| a.format == b.format && a.id.eq_ignore_ascii_case(&b.id));

    let cat = PluginCatalog {
        scanned,
        plugins,
        failed,
    };
    save_stored(&cat);
    if let Ok(mut guard) = cache.0.lock() {
        guard.insert((), cat.clone());
    }
    cat
}

const RESTARTS_MOST: u32 = 8;

enum Backend {
    Remote(Box<worker::RemotePlugin>),
    Local(Box<Instance>),
    #[cfg(any(test, feature = "test-support"))]
    Delay(std::collections::VecDeque<f32>, Facts),
    #[cfg(any(test, feature = "test-support"))]
    Echo {
        queue: std::collections::VecDeque<f32>,
        gain: f32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorPoll {
    pub open: bool,
    pub edits: Vec<(u32, f64, String)>,
    pub state: Option<String>,
}

pub struct HostedPlugin {
    name: String,
    spec: AudioPlugin,
    channels: u16,
    max_block: usize,
    backend: Option<Backend>,
    adc: bool,
    ahead: Vec<f32>,
    fed: usize,
    runs: u32,
    faulted: Option<String>,
    warned: Option<String>,
}

fn settings_of(spec: &AudioPlugin) -> Settings {
    Settings {
        state: spec.state.clone(),
        params: spec
            .params
            .iter()
            .map(|(&id, &value)| (id, value))
            .collect(),
    }
}

impl HostedPlugin {
    pub fn open(
        spec: &AudioPlugin,
        config: &ScanConfig,
        cache: &CatalogCache,
        sample_rate: u32,
        channels: u16,
        max_block: usize,
    ) -> Self {
        if let Some(reason) = config.disabled_reason(spec) {
            return Self::bypassed(
                spec.display_name().to_string(),
                spec.clone(),
                channels,
                max_block,
                reason,
            );
        }
        let cat = cache.catalog(config);
        Self::open_with_catalog(spec, &cat, config, sample_rate, channels, max_block)
    }

    fn open_with_catalog(
        spec: &AudioPlugin,
        catalog: &PluginCatalog,
        config: &ScanConfig,
        sample_rate: u32,
        channels: u16,
        max_block: usize,
    ) -> Self {
        let name = spec.display_name().to_string();
        if let Some(reason) = config.disabled_reason(spec) {
            return Self::bypassed(name, spec.clone(), channels, max_block, reason);
        }
        let Some(info) = catalog.find(spec.format, &spec.id) else {
            return Self::bypassed(
                name,
                spec.clone(),
                channels,
                max_block,
                format!(
                    "Audio plugin '{}' ({}) is not installed on this computer.",
                    spec.display_name(),
                    spec.format.label()
                ),
            );
        };
        Self::open_info(info, spec, sample_rate, channels, max_block)
    }

    pub fn open_info(
        info: &PluginInfo,
        spec: &AudioPlugin,
        sample_rate: u32,
        channels: u16,
        max_block: usize,
    ) -> Self {
        let name = if spec.name.is_empty() {
            info.name.clone()
        } else {
            spec.name.clone()
        };
        let max_block = max_block.max(64);
        let channels = channels.max(1);
        let settings = settings_of(spec);
        let opened = if worker::worker_exe().is_some() {
            worker::RemotePlugin::open(
                info.format,
                &info.path,
                &info.id,
                f64::from(sample_rate),
                channels,
                max_block,
                settings,
            )
            .map(|r| Backend::Remote(Box::new(r)))
        } else {
            let setup = Setup {
                rate: f64::from(sample_rate),
                channels: usize::from(channels),
                max_block,
            };
            Instance::open(info.format, &info.path, &info.id, setup, &settings)
                .map(|l| Backend::Local(Box::new(l)))
                .map_err(|e| e.to_string())
        };
        match opened {
            Ok(backend) => Self::running(name, spec.clone(), channels, max_block, backend),
            Err(why) => {
                let reason = format!("Audio plugin '{name}' failed to load: {why}");
                Self::bypassed(name, spec.clone(), channels, max_block, reason)
            }
        }
    }

    fn running(
        name: String,
        spec: AudioPlugin,
        channels: u16,
        max_block: usize,
        backend: Backend,
    ) -> Self {
        Self {
            name,
            spec,
            channels,
            max_block,
            backend: Some(backend),
            adc: true,
            ahead: Vec::new(),
            fed: 0,
            runs: 0,
            faulted: None,
            warned: None,
        }
    }

    fn bypassed(
        name: String,
        spec: AudioPlugin,
        channels: u16,
        max_block: usize,
        reason: String,
    ) -> Self {
        Self {
            name,
            spec,
            channels: channels.max(1),
            max_block: max_block.max(64),
            backend: None,
            adc: true,
            ahead: Vec::new(),
            fed: 0,
            runs: 0,
            faulted: Some(reason),
            warned: None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_delay(latency_samples: u32, channels: u16) -> Self {
        let ch = channels.max(1);
        let queue =
            std::iter::repeat_n(0.0f32, latency_samples as usize * usize::from(ch)).collect();
        let facts = Facts {
            latency_samples,
            ..Facts::default()
        };
        Self::running(
            "Delay".into(),
            AudioPlugin::new(PluginFormat::Clap, "test.delay", "Delay"),
            ch,
            512,
            Backend::Delay(queue, facts),
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_echo(delay_samples: usize, gain: f32, channels: u16) -> Self {
        let ch = channels.max(1);
        let queue = std::iter::repeat_n(0.0f32, delay_samples * usize::from(ch)).collect();
        Self::running(
            "Echo".into(),
            AudioPlugin::new(PluginFormat::Clap, "test.echo", "Echo"),
            ch,
            512,
            Backend::Echo { queue, gain },
        )
    }

    pub fn can_update(&self, next: &AudioPlugin) -> bool {
        if self.backend.is_none() {
            return self.spec.format == next.format && self.spec.id.eq_ignore_ascii_case(&next.id);
        }
        if self.spec.format != next.format || !self.spec.id.eq_ignore_ascii_case(&next.id) {
            return false;
        }
        if self.spec.state.is_some() && next.state.is_none() {
            return false;
        }
        self.spec.params.keys().all(|k| next.params.contains_key(k))
    }

    pub fn update(&mut self, next: &AudioPlugin) -> bool {
        if !self.can_update(next) {
            return false;
        }
        let mut settings = settings_of(next);
        if next.state == self.spec.state {
            settings.state = None;
        }
        self.apply(&settings);
        self.spec = next.clone();
        true
    }

    fn apply(&mut self, settings: &Settings) -> Vec<(u32, f64, String)> {
        let values = match self.backend.as_mut() {
            Some(Backend::Remote(r)) => r.apply(settings),
            Some(Backend::Local(l)) => l.apply(settings).map_err(|e| e.to_string()),
            _ => Ok(Vec::new()),
        };
        self.answered(values).unwrap_or_default()
    }

    fn answered<T>(&mut self, answer: std::result::Result<T, String>) -> Option<T> {
        answer.map_err(|why| self.fail(why)).ok()
    }

    fn facts(&self) -> Option<&Facts> {
        match self.backend.as_ref()? {
            Backend::Remote(r) => Some(r.facts()),
            Backend::Local(l) => Some(l.facts()),
            #[cfg(any(test, feature = "test-support"))]
            Backend::Delay(_, facts) => Some(facts),
            #[cfg(any(test, feature = "test-support"))]
            Backend::Echo { .. } => None,
        }
    }

    pub fn parameters(&self) -> &[PluginParamInfo] {
        self.facts().map_or(&[], |f| &f.params)
    }

    fn lead(&self) -> usize {
        self.facts()
            .filter(|_| self.adc)
            .map_or(0, |f| f.latency_samples as usize)
    }

    pub fn reads_ahead(&self) -> bool {
        self.lead() > 0 || !self.ahead.is_empty()
    }

    pub fn set_adc(&mut self, on: bool) {
        self.adc = on;
        self.ahead.clear();
        self.fed = 0;
    }

    pub fn has_editor(&self) -> bool {
        matches!(&self.backend, Some(Backend::Remote(r)) if r.facts().has_editor)
    }

    pub fn take_warning(&mut self) -> Option<String> {
        let refused = self.facts().is_some_and(|f| f.refused);
        let refused =
            refused.then(|| format!("Audio plugin '{}' refused a part of the sound", self.name));
        let now = self.faulted.clone().or(refused)?;
        (self.warned.as_ref() != Some(&now)).then(|| self.warned.insert(now).clone())
    }

    pub fn is_faulted(&self) -> bool {
        self.faulted.is_some()
    }

    pub fn set_params(&mut self, pairs: &[(u32, f64)]) -> Vec<(u32, f64, String)> {
        self.spec.params.extend(pairs.iter().copied());
        self.apply(&Settings {
            state: None,
            params: pairs.to_vec(),
        })
    }

    pub fn get_params(&mut self) -> Vec<(u32, f64, String)> {
        let values = match self.backend.as_mut() {
            Some(Backend::Remote(r)) => r.values(),
            Some(Backend::Local(l)) => Ok(l.values()),
            _ => Ok(Vec::new()),
        };
        self.answered(values).unwrap_or_default()
    }

    pub fn get_state(&mut self) -> Option<String> {
        let state = match self.backend.as_mut() {
            Some(Backend::Remote(r)) => r.state(),
            Some(Backend::Local(l)) => Ok(l.state()),
            _ => Ok(Vec::new()),
        };
        let state = self.answered(state).filter(|raw| !raw.is_empty())?;
        self.spec.state = Some(encode_base64(&state));
        self.spec.state.clone()
    }

    pub fn reset(&mut self) {
        self.ahead.clear();
        self.fed = 0;
        let Some(backend) = self.backend.as_mut() else {
            return;
        };
        let cleared = match backend {
            Backend::Remote(r) => r.reset(),
            Backend::Local(l) => l.clear().map_err(|e| e.to_string()),
            #[cfg(any(test, feature = "test-support"))]
            Backend::Delay(q, _) => {
                q.iter_mut().for_each(|s| *s = 0.0);
                Ok(())
            }
            #[cfg(any(test, feature = "test-support"))]
            Backend::Echo { queue, .. } => {
                queue.iter_mut().for_each(|s| *s = 0.0);
                Ok(())
            }
        };
        self.answered(cleared);
    }

    pub fn read<E>(
        &mut self,
        n: usize,
        out: &mut Vec<f32>,
        mut pull: impl FnMut(usize, &mut Vec<f32>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        if n == 0 {
            return Ok(());
        }
        let ch = usize::from(self.channels);
        let mut left = n;
        let mut restarts = 0;
        while left > 0 {
            let runs = self.facts().map_or(0, |f| f.restarts);
            if runs != self.runs {
                self.runs = runs;
                self.fed = 0;
                restarts += 1;
                if restarts > RESTARTS_MOST {
                    self.fail("it restarts again and again".into());
                }
            }
            let lead = self.lead();
            let need = left + lead;
            let have = self.ahead.len() / ch;
            if need > have {
                let mut more = Vec::with_capacity((need - have) * ch);
                pull(need - have, &mut more)?;
                self.ahead.append(&mut more);
                self.ahead.resize(need * ch, 0.0);
            }
            if self.backend.is_none() {
                out.extend(self.ahead.drain(..left * ch));
                break;
            }
            let step = (need - self.fed).min(self.max_block);
            let mut block = self.ahead[self.fed * ch..(self.fed + step) * ch].to_vec();
            self.process(&mut block);
            if self.backend.is_none() {
                continue;
            }
            let made = step - lead.saturating_sub(self.fed).min(step);
            out.extend_from_slice(&block[(step - made) * ch..]);
            self.ahead.drain(..made * ch);
            self.fed += step - made;
            left -= made;
            if made > 0 {
                restarts = 0;
            }
        }
        Ok(())
    }

    pub fn process(&mut self, interleaved: &mut [f32]) {
        if self.backend.is_none() || interleaved.is_empty() {
            return;
        }
        let step = self.max_block * usize::from(self.channels);
        for chunk in interleaved.chunks_mut(step) {
            let Some(backend) = self.backend.as_mut() else {
                return;
            };
            match backend {
                Backend::Remote(r) => {
                    if let Err(e) = r.process(chunk) {
                        self.fail(e);
                        return;
                    }
                }
                Backend::Local(l) => {
                    if let Err(e) = l.process(chunk) {
                        self.fail(e.to_string());
                        return;
                    }
                }
                #[cfg(any(test, feature = "test-support"))]
                Backend::Delay(q, _) => {
                    for s in chunk.iter_mut() {
                        q.push_back(*s);
                        *s = q.pop_front().unwrap_or(0.0);
                    }
                }
                #[cfg(any(test, feature = "test-support"))]
                Backend::Echo { queue, gain } => {
                    for s in chunk.iter_mut() {
                        let dry = *s;
                        queue.push_back(dry);
                        let delayed = queue.pop_front().unwrap_or(0.0);
                        *s = dry + delayed * *gain;
                    }
                }
            }
        }
    }

    pub fn open_editor(
        &mut self,
        title: &str,
        window: Arc<AtomicBool>,
    ) -> std::result::Result<(), String> {
        let Some(Backend::Remote(r)) = self.backend.as_mut() else {
            return Err("native editor requires out-of-process plugin host".into());
        };
        match r.open_editor(title, window) {
            Ok(()) => Ok(()),
            Err(e) => {
                if r.is_dead() {
                    self.fail(e.clone());
                }
                Err(e)
            }
        }
    }

    pub fn close_editor(&mut self) {
        let dead = match self.backend.as_mut() {
            Some(Backend::Remote(r)) => match r.close_editor() {
                Ok(()) => None,
                Err(e) if r.is_dead() => Some(e),
                Err(_) => None,
            },
            _ => None,
        };
        if let Some(e) = dead {
            self.fail(e);
        }
    }

    pub fn poll_editor(&mut self) -> Option<EditorPoll> {
        let Some(Backend::Remote(r)) = self.backend.as_mut() else {
            return None;
        };
        let poll = r.poll_editor();
        let poll = self.answered(poll)?;
        (self.spec.params).extend(poll.edits.iter().map(|&(id, value, _)| (id, value)));
        if poll.state.is_some() {
            self.spec.state.clone_from(&poll.state);
        }
        Some(poll)
    }

    fn fail(&mut self, why: String) {
        self.backend = None;
        self.fed = 0;
        self.faulted = Some(format!("Audio plugin '{}' was bypassed: {why}", self.name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_plugin_creates_faulted_bypassed_host() {
        let spec = AudioPlugin::new(
            PluginFormat::Vst3,
            "00000000000000000000000000000000",
            "Missing FX",
        );
        let mut host = HostedPlugin::open_with_catalog(
            &spec,
            &PluginCatalog::default(),
            &ScanConfig::default(),
            48_000,
            2,
            512,
        );
        assert!(host.is_faulted());
        let mut buf = [0.25f32, -0.5, 0.75, -0.25];
        host.process(&mut buf);
        assert_eq!(buf, [0.25, -0.5, 0.75, -0.25]);
        assert!(host.take_warning().is_some());
        assert!(host.take_warning().is_none());
    }

    #[test]
    fn disabled_plugin_bypasses_and_can_update_rules() {
        let mut spec = AudioPlugin::new(PluginFormat::Clap, "org.example.gain", "Gain");
        spec.params.insert(0, 0.5);
        let cfg = ScanConfig {
            disabled: vec!["org.example.gain".into()],
            ..ScanConfig::default()
        };
        let mut host =
            HostedPlugin::open_with_catalog(&spec, &PluginCatalog::default(), &cfg, 48_000, 2, 512);
        assert!(host.is_faulted());
        assert!(
            host.take_warning()
                .unwrap()
                .contains("is disabled in Preferences")
        );
        let mut same = spec.clone();
        same.params.insert(0, 0.8);
        assert!(host.can_update(&same));
        let other = AudioPlugin::new(PluginFormat::Clap, "org.example.other", "Other");
        assert!(!host.can_update(&other));
    }

    #[test]
    fn disabled_format_toggle_refuses_to_open_plugin() {
        let vst_spec =
            AudioPlugin::new(PluginFormat::Vst3, "00000000000000000000000000000001", "EQ");
        let au_spec = AudioPlugin::new(PluginFormat::Au, "aufx:dely:appl", "Delay");
        let clap_spec = AudioPlugin::new(PluginFormat::Clap, "org.example.comp", "Comp");
        let cfg = ScanConfig {
            vst3: false,
            au: false,
            clap: false,
            ..ScanConfig::default()
        };
        for spec in [vst_spec, au_spec, clap_spec] {
            let mut host = HostedPlugin::open_with_catalog(
                &spec,
                &PluginCatalog::default(),
                &cfg,
                48_000,
                2,
                512,
            );
            assert!(host.is_faulted());
            assert!(
                host.take_warning()
                    .unwrap()
                    .contains("is disabled in Preferences")
            );
        }
    }

    #[test]
    fn hosted_plugin_read_compensates_lookahead_latency_to_exact_sample() {
        let mut host = HostedPlugin::test_delay(64, 2);
        let mut src_pos = 0usize;
        let mut pull = |frames: usize, dst: &mut Vec<f32>| -> vidcut_base::error::Result<()> {
            for i in 0..frames {
                let f = src_pos + i;
                let s = if f == 10 || f == 300 { 1.0f32 } else { 0.0f32 };
                dst.push(s);
                dst.push(s);
            }
            src_pos += frames;
            Ok(())
        };
        let mut out = Vec::new();
        host.read(256, &mut out, &mut pull).unwrap();
        host.read(256, &mut out, &mut pull).unwrap();
        assert_eq!(out.len(), 512 * 2);
        assert_eq!(out[10 * 2], 1.0);
        assert_eq!(out[300 * 2], 1.0);
        let non_zero: usize = out.iter().filter(|&&x| x != 0.0).count();
        assert_eq!(non_zero, 4);
    }
}
