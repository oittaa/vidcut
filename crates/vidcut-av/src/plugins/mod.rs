use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use vidcut_core::lru::Lru;
use vidcut_core::model::{AudioPlugin, PluginFormat};
use vidcut_core::plugins::{
    FailedPlugin, PluginCatalog, PluginInfo, PluginParamInfo, ScannedFile, decode_base64,
    default_paths, file_stamp,
};

mod au;
mod clap;
mod native_ui;
mod vst3;
pub mod worker;

pub use worker::{HOST_FLAG, SCAN_FLAG, run_host_worker, run_scan_command};

#[derive(Debug, Clone)]
pub struct ScanConfig {
    pub vst3: bool,
    pub au: bool,
    pub clap: bool,
    pub paths: Vec<PathBuf>,
    pub disabled: Vec<String>,
}

impl ScanConfig {
    pub fn format_enabled(&self, format: PluginFormat) -> bool {
        match format {
            PluginFormat::Vst3 => self.vst3,
            PluginFormat::Au => self.au,
            PluginFormat::Clap => self.clap,
        }
    }

    pub fn disabled_reason(&self, spec: &AudioPlugin) -> Option<String> {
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

static CATALOG: Mutex<Lru<(), PluginCatalog, CATALOGS_KEPT>> = Mutex::new(Lru::new());
static PREFS: Mutex<ScanConfig> = Mutex::new(ScanConfig {
    vst3: true,
    au: true,
    clap: true,
    paths: Vec::new(),
    disabled: Vec::new(),
});

#[cfg(test)]
thread_local! {
    static TEST_CATALOG: std::cell::RefCell<Option<PluginCatalog>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_test_catalog<R>(cat: PluginCatalog, f: impl FnOnce() -> R) -> R {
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

pub fn set_config(config: ScanConfig) {
    if let Ok(mut guard) = PREFS.lock() {
        *guard = config;
    }
}

pub fn current_config() -> ScanConfig {
    PREFS.lock().map(|g| g.clone()).unwrap_or_default()
}

pub fn catalog() -> PluginCatalog {
    #[cfg(test)]
    if let Some(cat) = TEST_CATALOG.with(|cell| cell.borrow().clone()) {
        return cat;
    }
    let mut guard = CATALOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cat) = guard.get(&()) {
        return cat.clone();
    }
    let loaded = PluginCatalog::load();
    if !loaded.plugins.is_empty() || !loaded.failed.is_empty() {
        guard.insert((), loaded.clone());
        return loaded;
    }
    drop(guard);
    let cfg = current_config();
    scan_catalog(&cfg, false)
}

pub fn refresh_catalog(config: &ScanConfig, force_rescan: bool) -> PluginCatalog {
    set_config(config.clone());
    scan_catalog(config, force_rescan)
}

pub fn discover_modules(config: &ScanConfig) -> Vec<(PluginFormat, PathBuf)> {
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
    let Ok(real) = vidcut_core::dirs::canonical(dir) else {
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

pub fn scan_catalog(config: &ScanConfig, force_rescan: bool) -> PluginCatalog {
    let previous = if force_rescan {
        PluginCatalog::default()
    } else {
        PluginCatalog::load()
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
    let _ = cat.save();
    if let Ok(mut guard) = CATALOG.lock() {
        guard.insert((), cat.clone());
    }
    cat
}

enum Backend {
    Remote(Box<worker::RemotePlugin>),
    Local(worker::LocalPlugin),
    #[cfg(test)]
    Delay(std::collections::VecDeque<f32>),
    #[cfg(test)]
    Echo {
        queue: std::collections::VecDeque<f32>,
        delay_samples: usize,
        gain: f32,
    },
}

#[derive(Debug, Clone)]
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
    params: Vec<PluginParamInfo>,
    latency_samples: u32,
    pending_skip: usize,
    adc: bool,
    tail_samples: u32,
    has_editor: bool,
    faulted: Option<String>,
    warned: bool,
}

impl HostedPlugin {
    pub fn open(spec: &AudioPlugin, sample_rate: u32, channels: u16, max_block: usize) -> Self {
        let cfg = current_config();
        if let Some(reason) = cfg.disabled_reason(spec) {
            return Self::bypassed(
                spec.display_name().to_string(),
                spec.clone(),
                channels,
                max_block,
                reason,
            );
        }
        let cat = catalog();
        Self::open_with_catalog(spec, &cat, &cfg, sample_rate, channels, max_block)
    }

    pub fn open_with_catalog(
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
        let opened = if worker::worker_exe().is_some() {
            worker::RemotePlugin::open(
                info.format,
                &info.path,
                &info.id,
                f64::from(sample_rate),
                channels,
                max_block,
            )
            .map(|r| {
                let meta = (
                    r.info().params.clone(),
                    r.info().latency_samples,
                    r.info().tail_samples,
                    r.info().has_editor,
                );
                (Backend::Remote(Box::new(r)), meta)
            })
        } else {
            worker::LocalPlugin::open(
                info.format,
                &info.path,
                &info.id,
                f64::from(sample_rate),
                channels,
                max_block,
            )
            .map(|l| {
                let opened = l.opened_info();
                let meta = (
                    opened.params,
                    opened.latency_samples,
                    opened.tail_samples,
                    opened.has_editor,
                );
                (Backend::Local(l), meta)
            })
            .map_err(|e| e.to_string())
        };
        let (backend, (params, latency_samples, tail_samples, has_editor)) = match opened {
            Ok(ok) => ok,
            Err(why) => {
                return Self::bypassed(
                    name.clone(),
                    spec.clone(),
                    channels,
                    max_block,
                    format!("Audio plugin '{name}' failed to load: {why}"),
                );
            }
        };
        let mut host = Self {
            name,
            spec: spec.clone(),
            channels: channels.max(1),
            max_block,
            backend: Some(backend),
            params,
            latency_samples,
            pending_skip: latency_samples as usize,
            adc: true,
            tail_samples,
            has_editor,
            faulted: None,
            warned: false,
        };
        host.apply_spec(spec);
        host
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
            params: Vec::new(),
            latency_samples: 0,
            pending_skip: 0,
            adc: true,
            tail_samples: 0,
            has_editor: false,
            faulted: Some(reason),
            warned: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_delay(latency_samples: u32, channels: u16) -> Self {
        let ch = channels.max(1);
        let queue =
            std::iter::repeat_n(0.0f32, latency_samples as usize * usize::from(ch)).collect();
        Self {
            name: "Delay".into(),
            spec: AudioPlugin::new(PluginFormat::Clap, "test.delay", "Delay"),
            channels: ch,
            max_block: 512,
            backend: Some(Backend::Delay(queue)),
            params: Vec::new(),
            latency_samples,
            pending_skip: latency_samples as usize,
            adc: true,
            tail_samples: 0,
            has_editor: false,
            faulted: None,
            warned: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_echo(delay_samples: usize, gain: f32, channels: u16) -> Self {
        let ch = channels.max(1);
        let queue = std::iter::repeat_n(0.0f32, delay_samples * usize::from(ch)).collect();
        Self {
            name: "Echo".into(),
            spec: AudioPlugin::new(PluginFormat::Clap, "test.echo", "Echo"),
            channels: ch,
            max_block: 512,
            backend: Some(Backend::Echo {
                queue,
                delay_samples,
                gain,
            }),
            params: Vec::new(),
            latency_samples: 0,
            pending_skip: 0,
            adc: true,
            tail_samples: delay_samples as u32,
            has_editor: false,
            faulted: None,
            warned: false,
        }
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
        if self.backend.is_some() {
            if next.state != self.spec.state
                && let Some(state_b64) = &next.state
                && let Some(bytes) = decode_base64(state_b64)
            {
                self.set_state(&bytes);
            }
            let changed: Vec<(u32, f64)> = next
                .params
                .iter()
                .filter(|(k, v)| self.spec.params.get(k) != Some(*v))
                .map(|(&k, &v)| (k, v))
                .collect();
            if !changed.is_empty() {
                let _ = self.set_params(&changed);
            }
        }
        self.spec = next.clone();
        true
    }

    pub fn apply_spec(&mut self, spec: &AudioPlugin) {
        if let Some(state_b64) = &spec.state
            && let Some(bytes) = decode_base64(state_b64)
        {
            self.set_state(&bytes);
        }
        if !spec.params.is_empty() {
            let pairs: Vec<(u32, f64)> = spec.params.iter().map(|(&k, &v)| (k, v)).collect();
            let _ = self.set_params(&pairs);
        }
    }

    pub fn parameters(&self) -> &[PluginParamInfo] {
        &self.params
    }

    pub fn latency_samples(&self) -> u32 {
        self.latency_samples
    }

    pub fn set_adc(&mut self, on: bool) {
        self.adc = on;
        self.pending_skip = if on && self.backend.is_some() {
            self.latency_samples as usize
        } else {
            0
        };
    }

    pub fn tail_samples(&self) -> u32 {
        self.tail_samples
    }

    pub fn has_editor(&self) -> bool {
        self.has_editor && matches!(self.backend, Some(Backend::Remote(_)))
    }

    pub fn take_warning(&mut self) -> Option<String> {
        if self.warned {
            return None;
        }
        let msg = self.faulted.clone()?;
        self.warned = true;
        Some(msg)
    }

    pub fn is_faulted(&self) -> bool {
        self.faulted.is_some()
    }

    pub fn set_params(&mut self, pairs: &[(u32, f64)]) -> Vec<(u32, f64, String)> {
        let Some(backend) = self.backend.as_mut() else {
            return Vec::new();
        };
        match backend {
            Backend::Remote(r) => match r.set_params(pairs) {
                Ok(v) => v,
                Err(e) => {
                    self.fail(e);
                    Vec::new()
                }
            },
            Backend::Local(l) => pairs
                .iter()
                .map(|&(id, v)| {
                    let disp = l.set_param(id, v);
                    (id, v, disp)
                })
                .collect(),
            #[cfg(test)]
            Backend::Delay(_) | Backend::Echo { .. } => Vec::new(),
        }
    }

    pub fn get_params(&mut self) -> Vec<(u32, f64, String)> {
        let Some(backend) = self.backend.as_mut() else {
            return Vec::new();
        };
        match backend {
            Backend::Remote(r) => match r.get_params() {
                Ok(v) => v,
                Err(e) => {
                    self.fail(e);
                    Vec::new()
                }
            },
            Backend::Local(l) => l.param_values(),
            #[cfg(test)]
            Backend::Delay(_) | Backend::Echo { .. } => Vec::new(),
        }
    }

    pub fn set_state(&mut self, bytes: &[u8]) {
        let Some(backend) = self.backend.as_mut() else {
            return;
        };
        match backend {
            Backend::Remote(r) => {
                if let Err(e) = r.set_state(bytes) {
                    self.fail(e);
                }
            }
            Backend::Local(l) => l.set_state(bytes),
            #[cfg(test)]
            Backend::Delay(_) | Backend::Echo { .. } => {}
        }
    }

    pub fn get_state(&mut self) -> Vec<u8> {
        let Some(backend) = self.backend.as_mut() else {
            return Vec::new();
        };
        match backend {
            Backend::Remote(r) => match r.get_state() {
                Ok(b) => b,
                Err(e) => {
                    self.fail(e);
                    Vec::new()
                }
            },
            Backend::Local(l) => l.get_state(),
            #[cfg(test)]
            Backend::Delay(_) | Backend::Echo { .. } => Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.pending_skip = if self.adc && self.backend.is_some() {
            self.latency_samples as usize
        } else {
            0
        };
        let Some(backend) = self.backend.as_mut() else {
            return;
        };
        match backend {
            Backend::Remote(r) => {
                if let Err(e) = r.reset() {
                    self.fail(e);
                }
            }
            Backend::Local(l) => l.reset(),
            #[cfg(test)]
            Backend::Delay(q) => {
                q.clear();
                q.extend(std::iter::repeat_n(
                    0.0f32,
                    self.latency_samples as usize * usize::from(self.channels.max(1)),
                ));
            }
            #[cfg(test)]
            Backend::Echo {
                queue,
                delay_samples,
                ..
            } => {
                queue.clear();
                queue.extend(std::iter::repeat_n(
                    0.0f32,
                    *delay_samples * usize::from(self.channels.max(1)),
                ));
            }
        }
    }

    pub fn read(
        &mut self,
        n: usize,
        out: &mut Vec<f32>,
        mut pull: impl FnMut(usize, &mut Vec<f32>) -> crate::error::Result<()>,
    ) -> crate::error::Result<()> {
        if n == 0 {
            return Ok(());
        }
        let ch = usize::from(self.channels.max(1));
        let skip = if self.backend.is_some() {
            self.pending_skip
        } else {
            0
        };
        let total = n + skip;
        let mut buf = Vec::with_capacity(total * ch);
        pull(total, &mut buf)?;
        buf.resize(total * ch, 0.0);
        if self.backend.is_some() {
            self.process(&mut buf);
        }
        self.pending_skip = 0;
        if self.backend.is_some() {
            out.extend_from_slice(&buf[skip * ch..]);
        } else {
            out.extend_from_slice(&buf[..n * ch]);
        }
        Ok(())
    }

    pub fn process(&mut self, interleaved: &mut [f32]) {
        if self.backend.is_none() || interleaved.is_empty() {
            return;
        }
        let step = self.max_block.max(1) * usize::from(self.channels.max(1));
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
                Backend::Local(l) => l.process(chunk),
                #[cfg(test)]
                Backend::Delay(q) => {
                    for s in chunk.iter_mut() {
                        q.push_back(*s);
                        *s = q.pop_front().unwrap_or(0.0);
                    }
                }
                #[cfg(test)]
                Backend::Echo { queue, gain, .. } => {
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

    pub fn open_editor(&mut self, title: &str) -> std::result::Result<(), String> {
        let Some(Backend::Remote(r)) = self.backend.as_mut() else {
            return Err("native editor requires out-of-process plugin host".into());
        };
        match r.open_editor(title) {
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
        match r.poll_editor() {
            Ok(p) => Some(EditorPoll {
                open: p.open,
                edits: p.edits,
                state: p.state,
            }),
            Err(e) => {
                self.fail(e);
                None
            }
        }
    }

    fn fail(&mut self, why: String) {
        self.backend = None;
        self.pending_skip = 0;
        self.faulted = Some(format!(
            "Audio plugin '{}' crashed and was bypassed: {why}",
            self.name
        ));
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
        let mut pull = |frames: usize, dst: &mut Vec<f32>| -> crate::error::Result<()> {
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
