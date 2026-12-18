use std::collections::BTreeMap;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use vidcut_base::{Error, Result};
use vidcut_settings::key_sets::{self, OWN};
use vidcut_settings::preferences::{IndexColumn, IndexColumnLayout, Preferences, PreferencesPatch};
use vidcut_settings::shortcuts::{
    Action, Bindings, Combo, Custom, Keys, SHORTCUTS, Shortcut, key_name,
};
use vidcut_settings::themes;
use vidcut_system::dirs;
use vidcut_system::disk_cache::{self, Policy};

use crate::thumbcache;

#[derive(Clone, Debug, PartialEq, Eq)]
struct OwnLayoutWrite {
    toml: String,
    locked: bool,
    active: String,
}

static SETTING: Mutex<Option<OwnLayoutWrite>> = Mutex::new(None);

struct Setting {
    last: MutexGuard<'static, Option<OwnLayoutWrite>>,
    _file: Option<File>,
}

fn last_write() -> MutexGuard<'static, Option<OwnLayoutWrite>> {
    SETTING.lock().unwrap_or_else(|e| e.into_inner())
}

fn setting(dry_run: bool) -> Result<Setting> {
    let last = last_write();
    let path = vidcut_settings::preferences::path();
    let file = (!dry_run)
        .then(|| vidcut_system::temp::lock(&path))
        .transpose()
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    Ok(Setting { last, _file: file })
}

pub(crate) fn audio_plugin_scan_config(p: &Preferences) -> vidcut_play::plugins::ScanConfig {
    vidcut_play::plugins::ScanConfig {
        vst3: p.audio_plugins.vst3,
        au: p.audio_plugins.au,
        clap: p.audio_plugins.clap,
        paths: p.audio_plugins.folders.clone(),
        disabled: p.audio_plugins.disabled.clone(),
    }
}

pub(crate) fn load() -> Result<Preferences> {
    let p = read()?;
    apply_runtime(&p);
    Ok(p)
}

fn apply_runtime(p: &Preferences) {
    vidcut_media::gpus::choose(&p.gpu.device);
    vidcut_media::gpus::set_decoding(p.gpu.acceleration && p.gpu.decoding);
    vidcut_play::plugins::set_config(audio_plugin_scan_config(p));
    vidcut_media::decode::braw::set_sdk_path(&p.camera_raw.braw_sdk);
}

fn load_with_own_layout_check_in(
    path: &std::path::Path,
    last: &mut Option<OwnLayoutWrite>,
) -> Result<(Preferences, bool)> {
    let (p, _, raw) = match read_raw_from(path) {
        Ok(res) => res,
        Err(e) => {
            *last = None;
            return Err(e);
        }
    };
    let own = raw
        .as_deref()
        .is_some_and(|t| last.as_ref().is_some_and(|w| w.toml == t));
    if !own {
        *last = None;
    }
    Ok((p, own))
}

pub(crate) fn load_with_own_layout_check() -> Result<(Preferences, bool)> {
    let (p, own) = {
        let mut last = last_write();
        load_with_own_layout_check_in(&vidcut_settings::preferences::path(), &mut last)?
    };
    apply_runtime(&p);
    Ok((p, own))
}

fn filler_lists() -> BTreeMap<String, Vec<String>> {
    read().map(|p| p.transcripts.fillers).unwrap_or_default()
}

pub(crate) fn fillers(language: &str) -> Option<Vec<String>> {
    filler_lists().remove(language)
}

fn read() -> Result<Preferences> {
    read_noting().map(|(p, _)| p)
}

fn read_noting() -> Result<(Preferences, Vec<String>)> {
    let (p, ignored, _) = read_raw()?;
    Ok((p, ignored))
}

fn read_raw() -> Result<(Preferences, Vec<String>, Option<String>)> {
    read_raw_from(&vidcut_settings::preferences::path())
}

fn read_raw_from(path: &std::path::Path) -> Result<(Preferences, Vec<String>, Option<String>)> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((Preferences::default(), Vec::new(), None));
        }
        Err(e) => return Err(Error::internal(format!("{}: {e}", path.display()))),
    };
    let bad = |e: &dyn std::fmt::Display| {
        Error::usage(format!(
            "{}: {e}; fix it, or reset the preferences to the defaults (Reset Preferences in \
             File > Preferences, or vidcut preferences reset)",
            path.display()
        ))
    };
    let (p, ignored) = vidcut_settings::preferences::parse_toml(&text).map_err(|e| bad(&e))?;
    p.check()
        .map_err(|e| Error::usage(format!("{}: {}", path.display(), e.message)))?;
    Ok((p, ignored, Some(text)))
}

pub fn cache_policy() -> Policy {
    policy_of(&read().unwrap_or_default())
}

fn policy_of(p: &Preferences) -> Policy {
    let limit = match p.cache.limit {
        vidcut_settings::preferences::CacheLimit::Percent => {
            disk_cache::Limit::Percent(p.cache.percent)
        }
        vidcut_settings::preferences::CacheLimit::Gb => disk_cache::Limit::Gb(p.cache.gb),
    };
    Policy {
        limit,
        proxies: p.playback_files.proxies_in(&dirs::cache()),
        render: p.playback_files.render_cache_in(&dirs::cache()),
    }
}

pub(crate) fn gpu_acceleration() -> bool {
    load().map_or(true, |p| p.gpu.acceleration)
}

pub(crate) fn audio_device() -> Option<String> {
    load()
        .ok()
        .map(|p| p.player.audio_device)
        .filter(|d| !d.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GpuDecoding {
    pub on: bool,
    pub gpu: Option<String>,
}

pub(crate) fn gpu_decoding() -> GpuDecoding {
    let on = load().map_or(true, |p| p.gpu.acceleration && p.gpu.decoding);
    GpuDecoding {
        on,
        gpu: vidcut_media::gpus::in_use().map(|g| g.id),
    }
}

impl std::fmt::Display for GpuDecoding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.on {
            "GPU decoding on"
        } else {
            "GPU decoding off, the CPU decodes everything"
        })?;
        match &self.gpu {
            Some(id) => {
                let name = vidcut_media::gpus::find(vidcut_media::gpus::list(), id)
                    .map_or("", |g| g.name.as_str());
                write!(f, "; the GPU in use is {name} ({id})")
            }
            None => f.write_str("; no GPU is listed here"),
        }
    }
}

impl GpuDecoding {
    pub(crate) fn own_decoder(&self) -> Option<vidcut_media::hw::GpuDecoder> {
        self.on
            .then(vidcut_media::hw::GpuDecoder::best)
            .flatten()
            .and_then(|d| d.own().ok())
    }
}

pub(crate) fn player_budget() -> vidcut_play::player::Budget {
    let p = load().map(|p| p.player).unwrap_or_default();
    let mb = |n: u64| usize::try_from(n.saturating_mul(1 << 20)).unwrap_or(usize::MAX);
    vidcut_play::player::Budget {
        memory: match p.memory_mb {
            0 => vidcut_play::player::Budget::automatic().memory,
            n => mb(n),
        },
        video: (p.video_memory_mb != 0).then(|| mb(p.video_memory_mb)),
    }
}

pub(crate) fn get() -> Result<vidcut_commands::PreferencesGetAnswer> {
    let (p, ignored) = read_noting()?;
    vidcut_media::gpus::choose(&p.gpu.device);
    vidcut_media::gpus::set_decoding(p.gpu.acceleration && p.gpu.decoding);
    vidcut_play::plugins::set_config(audio_plugin_scan_config(&p));
    vidcut_media::decode::braw::set_sdk_path(&p.camera_raw.braw_sdk);
    Ok(vidcut_commands::PreferencesGetAnswer {
        inner: describe(&p),
        ignored,
    })
}

pub(crate) fn reset(dry_run: bool) -> Result<vidcut_commands::PreferencesResetAnswer> {
    let mut held = setting(dry_run)?;
    let path = vidcut_settings::preferences::path();
    let backup = path.exists().then(|| free_backup(&path));
    let p = Preferences::default();
    if !dry_run {
        if let Some(b) = &backup {
            std::fs::copy(&path, b)
                .map_err(|e| Error::internal(format!("{}: {e}", b.display())))?;
        }
        write(&p, &mut held.last)?;
        *held.last = None;
    }
    Ok(vidcut_commands::PreferencesResetAnswer {
        inner: describe(&p),
        backup,
    })
}

fn free_backup(path: &std::path::Path) -> PathBuf {
    let first = path.with_extension("toml.bak");
    std::iter::once(first.clone())
        .chain((2..).map(|n| path.with_extension(format!("toml.bak.{n}"))))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

pub(crate) fn set(
    patch: &PreferencesPatch,
    dry_run: bool,
) -> Result<vidcut_commands::PreferencesAnswer> {
    let mut held = setting(dry_run)?;
    let mut patch = patch.clone();
    if let Some(theme) = patch.appearance.as_mut().and_then(|a| a.theme.as_mut()) {
        if themes::is_file(theme) {
            *theme = themes::import(
                std::path::Path::new(theme),
                &crate::look::current(),
                dry_run,
            )?;
        } else {
            themes::load(theme, &crate::look::current())?;
        }
    }
    let p = load()?.patched(&patch)?;
    if dry_run {
        return Ok(describe(&p));
    }
    write(&p, &mut held.last)?;
    Ok(describe(&p))
}

pub(crate) fn set_guides(
    patch: &vidcut_settings::preferences::GuidesPatch,
    dry_run: bool,
) -> Result<vidcut_commands::ViewerGuidesAnswer> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    p.viewer.guides = p.viewer.guides.applied(patch);
    p.check()?;
    if !dry_run {
        write(&p, &mut held.last)?;
    }
    Ok(vidcut_commands::ViewerGuidesAnswer {
        guides: p.viewer.guides,
    })
}

pub(crate) fn set_scopes(
    patch: &vidcut_settings::preferences::ScopesPatch,
    dry_run: bool,
) -> Result<vidcut_commands::ViewerScopesAnswer> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    p.viewer.scopes = p.viewer.scopes.patched(patch);
    p.check()?;
    if !dry_run && *patch != Default::default() {
        write(&p, &mut held.last)?;
    }
    Ok(vidcut_commands::ViewerScopesAnswer {
        scopes: p.viewer.scopes,
    })
}

pub(crate) fn set_favorite_effects(
    add: Option<&str>,
    remove: Option<&str>,
    toggle: Option<&str>,
    dry_run: bool,
) -> Result<Vec<String>> {
    let count =
        usize::from(add.is_some()) + usize::from(remove.is_some()) + usize::from(toggle.is_some());
    if count > 1 {
        return Err(Error::usage(
            "effects.favorites takes at most one of `add`, `remove` or `toggle`",
        ));
    }
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let before = p.favorite_effects.clone();
    let trimmed = |raw: &str| -> Result<String> {
        let key = raw.trim().to_string();
        if key.is_empty() {
            return Err(Error::usage("favorite effect key must not be empty"));
        }
        Ok(key)
    };
    if let Some(raw) = add {
        let key = trimmed(raw)?;
        if !p.favorite_effects.contains(&key) {
            p.favorite_effects.push(key);
        }
    } else if let Some(raw) = remove {
        let key = trimmed(raw)?;
        p.favorite_effects.retain(|k| k != &key);
    } else if let Some(raw) = toggle {
        let key = trimmed(raw)?;
        if let Some(i) = p.favorite_effects.iter().position(|k| k == &key) {
            p.favorite_effects.remove(i);
        } else {
            p.favorite_effects.push(key);
        }
    }
    p.check()?;
    if !dry_run && p.favorite_effects != before {
        write(&p, &mut held.last)?;
    }
    Ok(p.favorite_effects)
}

pub(crate) fn bindings() -> Bindings {
    read()
        .ok()
        .and_then(|p| bindings_of(&p).ok())
        .unwrap_or_default()
}

fn bindings_of(p: &Preferences) -> Result<Bindings> {
    let set = match &p.key_set {
        None => Custom::new(),
        Some(name) => {
            key_sets::find(&key_sets::dir(), name).map_or_else(|_| p.keys.clone(), |s| s.keys)
        }
    };
    Bindings::in_set(p.key_set.clone(), &set, &p.keys)
}

fn key_row(b: &Bindings, s: &Shortcut) -> vidcut_commands::ShortcutRow {
    let shown = |parts: Vec<&str>| {
        parts
            .into_iter()
            .map(key_name)
            .collect::<Vec<_>>()
            .join("+")
    };
    let level = match s.keys {
        Keys::Own(a, _) | Keys::Same(a) => {
            Some(s.group.level().unwrap_or(a.panel()).name().to_string())
        }
        Keys::Hold(..) | Keys::Pointer(_) => None,
    };
    let (action, default_keys, custom, follows) = match s.keys {
        Keys::Own(a, _) => {
            let defaults: Vec<String> = b.set_keys(a).iter().map(Combo::shown).collect();
            (Some(a), defaults, b.is_custom(a), Vec::new())
        }
        Keys::Same(a) => (None, Vec::new(), false, vec![a]),
        Keys::Hold(first, then) => (None, Vec::new(), false, vec![first, then]),
        Keys::Pointer(_) => (None, Vec::new(), false, Vec::new()),
    };
    let conflicts: Vec<String> = action
        .map(|a| b.conflicting(a).iter().map(Combo::shown).collect())
        .unwrap_or_default();
    vidcut_commands::ShortcutRow {
        group: s.group,
        group_title: s.group.title().to_string(),
        level,
        title: s.title.to_string(),
        action,
        keys: b.row(s).into_iter().map(shown).collect(),
        default_keys,
        custom,
        conflicts,
        follows,
        explanation: s.explanation.map(|e| b.explain(e)),
    }
}

fn in_force(b: &Bindings) -> (String, bool) {
    (b.set_name().unwrap_or(OWN).to_string(), b.any_custom())
}

pub(crate) fn keys_list(key: Option<Combo>) -> Result<vidcut_commands::KeysListAnswer> {
    let b = bindings_of(&read()?)?;
    let shortcuts = SHORTCUTS
        .iter()
        .filter(|s| key.is_none_or(|k| b.combos(s).contains(&k)))
        .map(|s| key_row(&b, s))
        .collect();
    let (set, changed) = in_force(&b);
    Ok(vidcut_commands::KeysListAnswer {
        set,
        changed,
        shortcuts,
    })
}

fn keys_changed(
    p: &Preferences,
    before: &Bindings,
    dry_run: bool,
    last: &mut Option<OwnLayoutWrite>,
) -> Result<vidcut_commands::KeysChangedAnswer> {
    p.check()?;
    let after = bindings_of(p)?;
    if !dry_run {
        write(p, last)?;
    }
    let changed_keys = SHORTCUTS
        .iter()
        .filter(|s| matches!(s.keys, Keys::Own(a, _) if before.keys(a) != after.keys(a)))
        .map(|s| key_row(&after, s))
        .collect();
    let shortcuts = SHORTCUTS.iter().map(|s| key_row(&after, s)).collect();
    let (set, changed) = in_force(&after);
    Ok(vidcut_commands::KeysChangedAnswer {
        set,
        changed,
        changed_keys,
        shortcuts,
    })
}

pub(crate) fn keys_set(
    action: Action,
    keys: &[Combo],
    dry_run: bool,
) -> Result<vidcut_commands::KeysChangedAnswer> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let before = bindings_of(&p)?;
    p.keys = before.set(action, keys)?;
    keys_changed(&p, &before, dry_run, &mut held.last)
}

pub(crate) fn keys_reset(
    action: Option<Action>,
    dry_run: bool,
) -> Result<vidcut_commands::KeysChangedAnswer> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let before = bindings_of(&p)?;
    p.keys = before.reset(action)?;
    keys_changed(&p, &before, dry_run, &mut held.last)
}

pub(crate) fn keys_sets() -> Result<vidcut_commands::KeysSetsAnswer> {
    let b = bindings_of(&read()?)?;
    let dir = key_sets::dir();
    let listing = key_sets::all(&dir);
    let sets = listing
        .sets
        .iter()
        .map(|s| match s.built_in {
            true => vidcut_commands::KeySetInfo {
                name: s.name.clone(),
                built_in: true,
                base: None,
                path: None,
            },
            false => vidcut_commands::KeySetInfo {
                name: s.name.clone(),
                built_in: false,
                base: Some(s.base.clone()),
                path: Some(dir.join(format!("{}.toml", s.name))),
            },
        })
        .collect();
    let refused = listing
        .refused
        .iter()
        .map(|r| vidcut_commands::RefusedKeySet {
            name: r.name.clone(),
            path: r.path.clone(),
            why: r.why.clone(),
        })
        .collect();
    let (set, changed) = in_force(&b);
    Ok(vidcut_commands::KeysSetsAnswer {
        set,
        changed,
        sets,
        refused,
    })
}

fn named_set(name: &str) -> Option<String> {
    (!key_sets::same(name, OWN)).then(|| name.to_string())
}

pub(crate) fn keys_use(set: &str, dry_run: bool) -> Result<vidcut_commands::KeysChangedAnswer> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let before = bindings_of(&p)?;
    let found = key_sets::find(&key_sets::dir(), set)?;
    p.keys = found.keys;
    p.key_set = named_set(&found.name);
    keys_changed(&p, &before, dry_run, &mut held.last)
}

pub(crate) fn keys_save(
    name: &str,
    overwrite: bool,
    keys: Option<&Custom>,
    from: Option<&str>,
    dry_run: bool,
) -> Result<vidcut_commands::KeysSavedAnswer> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let keys = match keys {
        Some(keys) => Bindings::of(keys)?.changes(),
        None => bindings_of(&p)?.changes(),
    };
    let dir = key_sets::dir();
    let base = match from {
        Some(from) => key_sets::find(&dir, from)?.base,
        None => p
            .key_set
            .as_deref()
            .and_then(|set| key_sets::find(&dir, set).ok())
            .map_or_else(|| OWN.to_string(), |set| set.base),
    };
    let (set, path) = key_sets::save(&dir, name, &base, &keys, overwrite, dry_run)?;
    p.keys = keys;
    p.key_set = Some(set.name.clone());
    p.check()?;
    if !dry_run {
        write(&p, &mut held.last)?;
    }
    Ok(vidcut_commands::KeysSavedAnswer {
        saved: set.name,
        path,
    })
}

pub(crate) fn keys_delete(name: &str, dry_run: bool) -> Result<vidcut_commands::KeysDeletedAnswer> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let path = key_sets::delete(&key_sets::dir(), name, dry_run)?;
    let was_in_force = p
        .key_set
        .as_deref()
        .is_some_and(|s| key_sets::same(s, name));
    if was_in_force {
        p.key_set = None;
        p.keys = Custom::new();
        if !dry_run {
            write(&p, &mut held.last)?;
        }
    }
    Ok(vidcut_commands::KeysDeletedAnswer {
        deleted: name.trim().to_string(),
        path,
        was_in_force,
    })
}

pub(crate) fn keys_export(
    set: &str,
    path: &std::path::Path,
    dry_run: bool,
) -> Result<vidcut_commands::KeysExportedAnswer> {
    let found = key_sets::export(&key_sets::dir(), set, path, dry_run)?;
    Ok(vidcut_commands::KeysExportedAnswer {
        exported: found.name,
        path: path.to_path_buf(),
    })
}

pub(crate) fn keys_import(
    from: &std::path::Path,
    name: Option<&str>,
    overwrite: bool,
    dry_run: bool,
) -> Result<vidcut_commands::KeysImportedAnswer> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let before = bindings_of(&p)?;
    let (set, path, read) = key_sets::import(&key_sets::dir(), from, name, overwrite, dry_run)?;
    p.keys = set.keys;
    p.key_set = named_set(&set.name);
    let inner = keys_changed(&p, &before, dry_run, &mut held.last)?;
    let conflicts = read
        .conflicts
        .iter()
        .map(|c| vidcut_commands::KeyFileConflict {
            key: c.combo.shown(),
            level: c.panel.name().to_string(),
            actions: c.actions.clone(),
        })
        .collect();
    Ok(vidcut_commands::KeysImportedAnswer {
        inner,
        imported: set.name,
        path,
        unknown_commands: read.unknown,
        unusable_keys: read.unusable,
        conflicts,
    })
}

pub(crate) fn index_layout(name: &str) -> Option<IndexColumnLayout> {
    read().ok()?.index_layouts.remove(name.trim())
}

pub(crate) fn index_layouts_list() -> Result<vidcut_commands::IndexLayoutsListAnswer> {
    let p = read()?;
    Ok(vidcut_commands::IndexLayoutsListAnswer {
        active: p.index_layout,
        layouts: p.index_layouts,
    })
}

pub(crate) fn index_layouts_save(
    name: &str,
    columns: &[IndexColumn],
    widths: &[f32],
    overwrite: bool,
    dry_run: bool,
) -> Result<vidcut_commands::IndexLayoutsSaveAnswer> {
    let mut held = setting(dry_run)?;
    let name = name.trim().to_string();
    let layout = IndexColumnLayout {
        columns: columns.to_vec(),
        widths: widths.to_vec(),
    };
    layout.check(&name)?;
    let mut p = load()?;
    if !overwrite && p.index_layouts.contains_key(&name) {
        return Err(Error::invalid(format!(
            "column layout {name:?} exists; pass overwrite to replace it"
        )));
    }
    p.index_layouts.insert(name.clone(), layout.clone());
    p.index_layout = Some(name.clone());
    p.check()?;
    if !dry_run {
        write(&p, &mut held.last)?;
    }
    Ok(vidcut_commands::IndexLayoutsSaveAnswer { name, layout })
}

pub(crate) fn index_layouts_use(
    name: Option<&str>,
    dry_run: bool,
) -> Result<vidcut_commands::IndexLayoutsUseAnswer> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let active = name.map(str::trim).filter(|s| !s.is_empty());
    let layout = match active {
        Some(n) => {
            let l = p
                .index_layouts
                .get(n)
                .cloned()
                .ok_or_else(|| Error::not_found(format!("no column layout {n:?}")))?;
            p.index_layout = Some(n.to_string());
            Some(l)
        }
        None => {
            p.index_layout = None;
            None
        }
    };
    if !dry_run {
        write(&p, &mut held.last)?;
    }
    Ok(vidcut_commands::IndexLayoutsUseAnswer {
        active: p.index_layout,
        layout,
    })
}

pub(crate) fn index_layouts_delete(
    name: &str,
    dry_run: bool,
) -> Result<vidcut_commands::IndexLayoutsDeleteAnswer> {
    let mut held = setting(dry_run)?;
    let name = name.trim();
    let mut p = load()?;
    if p.index_layouts.remove(name).is_none() {
        return Err(Error::not_found(format!("no column layout {name:?}")));
    }
    let was_active = p.index_layout.as_deref() == Some(name);
    if was_active {
        p.index_layout = None;
    }
    if !dry_run {
        write(&p, &mut held.last)?;
    }
    Ok(vidcut_commands::IndexLayoutsDeleteAnswer {
        deleted: name.to_string(),
        was_active,
    })
}

fn write_toml_to(path: &std::path::Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    }
    vidcut_system::temp::write(path, text.as_bytes())
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))
}

fn set_layout_in(
    path: &std::path::Path,
    last: &mut Option<OwnLayoutWrite>,
    locked: Option<bool>,
    active: Option<String>,
) -> Result<()> {
    let (mut p, _, _) = read_raw_from(path)?;
    if let Some(v) = locked {
        p.appearance.layout_locked = v;
    }
    if let Some(v) = active {
        p.appearance.active_layout = v;
    }
    p.check()?;
    let text = vidcut_settings::preferences::format_toml(&p)?;
    write_toml_to(path, &text)?;
    *last = Some(OwnLayoutWrite {
        toml: text,
        locked: p.appearance.layout_locked,
        active: p.appearance.active_layout,
    });
    Ok(())
}

pub(crate) fn set_layout(locked: Option<bool>, active: Option<String>) -> Result<()> {
    let mut held = setting(false)?;
    set_layout_in(
        &vidcut_settings::preferences::path(),
        &mut held.last,
        locked,
        active,
    )
}

fn write_in(
    path: &std::path::Path,
    last: &mut Option<OwnLayoutWrite>,
    p: &Preferences,
) -> Result<()> {
    let text = vidcut_settings::preferences::format_toml(p)?;
    write_toml_to(path, &text)?;
    match last {
        Some(prev)
            if prev.locked == p.appearance.layout_locked
                && prev.active == p.appearance.active_layout =>
        {
            prev.toml = text;
        }
        _ => *last = None,
    }
    Ok(())
}

fn write(p: &Preferences, last: &mut Option<OwnLayoutWrite>) -> Result<()> {
    write_in(&vidcut_settings::preferences::path(), last, p)?;
    vidcut_media::gpus::choose(&p.gpu.device);
    vidcut_media::gpus::set_decoding(p.gpu.acceleration && p.gpu.decoding);
    vidcut_play::plugins::set_config(audio_plugin_scan_config(p));
    vidcut_media::decode::braw::set_sdk_path(&p.camera_raw.braw_sdk);
    if !p.thumbnails.disk_cache {
        thumbcache::clear()
            .map_err(|e| Error::internal(format!("{}: {e}", thumbcache::dir().display())))?;
    }
    disk_cache::set_policy(policy_of(p));
    Ok(())
}

fn system_look() -> vidcut_commands::SystemLookInfo {
    let look = crate::look::current();
    vidcut_commands::SystemLookInfo {
        light: look.light,
        accent: look.accent.base.to_string(),
    }
}

fn memory_auto_mb() -> u64 {
    (vidcut_play::player::Budget::automatic().memory >> 20) as u64
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn video_memory_auto_mb(p: &Preferences) -> u64 {
    match p.player.memory_mb {
        0 => memory_auto_mb(),
        mb => mb,
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn video_memory_auto_mb(p: &Preferences) -> u64 {
    let gpu = vidcut_media::gpus::in_use()
        .filter(|_| p.gpu.acceleration && p.gpu.decoding)
        .and_then(|g| g.memory_mb);
    (vidcut_play::player::Budget::gpu_video(gpu) >> 20) as u64
}

fn mb(bytes: u64) -> f64 {
    (bytes as f64 / f64::from(1 << 20) * 10.0).round() / 10.0
}

fn cache_usage(p: &Preferences) -> vidcut_commands::CacheUsageInfo {
    let usage = disk_cache::usage(
        &policy_of(p),
        vidcut_system::disk_cache::Disk::of(&dirs::cache()),
    );
    vidcut_commands::CacheUsageInfo {
        path: dirs::cache(),
        files: usage.files as u64,
        mb: mb(usage.bytes),
        keep_free_percent: disk_cache::KEEP_FREE_PERCENT,
        models: folder_usage(&dirs::models()),
        replies: folder_usage(&vidcut_ai::speech_api::replies_folder()),
        chosen_mb: usage.chosen.map(|b| b >> 20),
        limit_mb: usage.limit.map(|b| b >> 20),
        disk_mb: usage.disk.map(|d| d.size >> 20),
        free_mb: usage.disk.map(|d| d.free >> 20),
    }
}

fn folder_usage(dir: &std::path::Path) -> vidcut_commands::FolderUsageInfo {
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut walk = vec![dir.to_path_buf()];
    while let Some(d) = walk.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => walk.push(e.path()),
                Ok(m) => {
                    files += 1;
                    bytes += m.len();
                }
                Err(_) => {}
            }
        }
    }
    vidcut_commands::FolderUsageInfo {
        path: dir.to_path_buf(),
        files,
        mb: mb(bytes),
    }
}

fn gpu_info(g: &vidcut_media::gpus::Gpu) -> vidcut_commands::GpuInfo {
    vidcut_commands::GpuInfo {
        id: g.id.clone(),
        name: g.name.clone(),
        vendor: g.vendor.clone(),
        memory_mb: g.memory_mb,
    }
}

fn describe(p: &Preferences) -> vidcut_commands::PreferencesAnswer {
    use vidcut_settings::preferences::{CacheCodec, ProxyCodec};
    let decoding = p.gpu.acceleration && p.gpu.decoding;
    let played = crate::export::plays(decoding);
    let proxy_codecs = std::iter::once(ProxyCodec::Auto)
        .chain(vidcut_play::proxy::AUTOMATIC)
        .map(|c| {
            let encoders = crate::env::proxy_encoders(c, p.gpu.acceleration, decoding);
            let first = encoders.first();
            let plays_on = played.as_ref().and_then(|played| {
                let e = first?;
                played
                    .iter()
                    .find(|(codec, _)| codec == e.codec)
                    .map(|(_, decoder)| decoder.clone())
            });
            vidcut_commands::ProxyCodecInfo {
                codec: c,
                encoder: first.map(|e| e.name.clone()),
                uses: first.map(|e| e.label()),
                plays_on,
            }
        })
        .collect();
    let chosen: Vec<_> = CacheCodec::ALL.iter().map(|&c| (c, None)).collect();
    let caches = crate::env::cache_encoders(&chosen, p.gpu.acceleration, decoding);
    let cache_codecs = CacheCodec::ALL
        .iter()
        .zip(caches)
        .map(|(c, encoders)| {
            let first = encoders.first();
            vidcut_commands::CacheCodecInfo {
                codec: *c,
                name: c.name().to_string(),
                encoder: first.map(|(e, _)| e.name.clone()),
                uses: first.map(|(e, grade)| e.cache_label(*grade)),
            }
        })
        .collect();
    let gpus_list = vidcut_media::gpus::list();
    vidcut_commands::PreferencesAnswer {
        path: vidcut_settings::preferences::path(),
        preferences: p.clone(),
        themes: themes::list(&crate::look::current()),
        themes_folder: themes::dir(),
        system_look: system_look(),
        proxy_codecs,
        cache_codecs,
        services: crate::services::describe(),
        cache: cache_usage(p),
        gpus: gpus_list.iter().map(gpu_info).collect(),
        gpu_chosen: vidcut_media::gpus::find(gpus_list, &p.gpu.device).map(gpu_info),
        gpu_automatic: vidcut_media::gpus::automatic().map(|g| gpu_info(&g)),
        player_memory_auto_mb: memory_auto_mb(),
        player_video_memory_auto_mb: video_memory_auto_mb(p),
        player_video_memory_shared: vidcut_play::player::SHARED_MEMORY,
        player_video_memory_lent_mb: vidcut_media::memory::video_cap().map(|b| (b >> 20) as u64),
        player_memory_lent_mb: vidcut_play::player::memory_lent().map(|b| (b >> 20) as u64),
        system_memory_mb: vidcut_media::memory::system_memory().map(|b| (b >> 20) as u64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_layout_write_marker_tracks_writes_and_clears_on_external_changes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("preferences.toml");
        let mut last = None;

        set_layout_in(&file, &mut last, Some(true), Some("EditWide".into())).unwrap();
        let (p1, own1) = load_with_own_layout_check_in(&file, &mut last).unwrap();
        assert!(own1);
        assert!(p1.appearance.layout_locked);
        assert_eq!(p1.appearance.active_layout, "EditWide");

        let mut p_unrelated = p1.clone();
        p_unrelated.favorite_effects.push("blur".into());
        write_in(&file, &mut last, &p_unrelated).unwrap();
        let (_, own2) = load_with_own_layout_check_in(&file, &mut last).unwrap();
        assert!(own2);

        let mut p_ext = p_unrelated.clone();
        p_ext.appearance.layout_locked = false;
        std::fs::write(
            &file,
            vidcut_settings::preferences::format_toml(&p_ext).unwrap(),
        )
        .unwrap();
        let (p3, own3) = load_with_own_layout_check_in(&file, &mut last).unwrap();
        assert!(!own3);
        assert!(!p3.appearance.layout_locked);
        assert!(last.is_none());

        std::fs::write(
            &file,
            vidcut_settings::preferences::format_toml(&p_unrelated).unwrap(),
        )
        .unwrap();
        let (p4, own4) = load_with_own_layout_check_in(&file, &mut last).unwrap();
        assert!(!own4);
        assert!(p4.appearance.layout_locked);

        set_layout_in(&file, &mut last, Some(false), None).unwrap();
        std::fs::write(&file, "not valid toml = [").unwrap();
        assert!(load_with_own_layout_check_in(&file, &mut last).is_err());
        assert!(last.is_none());
    }
}
