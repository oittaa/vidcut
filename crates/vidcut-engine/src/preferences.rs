use std::collections::BTreeMap;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use serde_json::{Value, json};
use vidcut_project::disk_cache::{self, Policy};
use vidcut_project::key_sets::{self, OWN};
use vidcut_project::preferences::{IndexColumn, IndexColumnLayout, Preferences, PreferencesPatch};
use vidcut_project::shortcuts::{
    Action, Bindings, Combo, Custom, Keys, SHORTCUTS, Shortcut, key_name,
};
use vidcut_project::{Error, Result, dirs, themes};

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
    let path = vidcut_project::preferences::path();
    let file = (!dry_run)
        .then(|| vidcut_project::temp::lock(&path))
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
        load_with_own_layout_check_in(&vidcut_project::preferences::path(), &mut last)?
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
    read_raw_from(&vidcut_project::preferences::path())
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
    let (p, ignored) = match toml::from_str::<Preferences>(&text) {
        Ok(p) => (p, Vec::new()),
        Err(strict) => {
            let mut table: toml::Table = toml::from_str(&text).map_err(|e| bad(&e))?;
            let ignored = prune(&mut table, &known(), "");
            if ignored.is_empty() {
                return Err(bad(&strict));
            }
            let p = toml::Value::Table(table)
                .try_into()
                .map_err(|e: toml::de::Error| bad(&e))?;
            (p, ignored)
        }
    };
    p.check()
        .map_err(|e| Error::usage(format!("{}: {}", path.display(), e.message)))?;
    Ok((p, ignored, Some(text)))
}

fn known() -> toml::Table {
    let mut every = Preferences::default();
    every.cache.gb = Some(1);
    every.key_set = Some(OWN.to_string());
    every.keys = Action::ALL.iter().map(|a| (*a, Vec::new())).collect();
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

pub fn cache_policy() -> Policy {
    policy_of(&read().unwrap_or_default())
}

fn policy_of(p: &Preferences) -> Policy {
    Policy {
        cache: p.cache.clone(),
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

pub(crate) fn get() -> Result<Value> {
    let (p, ignored) = read_noting()?;
    vidcut_media::gpus::choose(&p.gpu.device);
    vidcut_media::gpus::set_decoding(p.gpu.acceleration && p.gpu.decoding);
    vidcut_play::plugins::set_config(audio_plugin_scan_config(&p));
    vidcut_media::decode::braw::set_sdk_path(&p.camera_raw.braw_sdk);
    let mut v = describe(&p);
    v["ignored"] = json!(ignored);
    Ok(v)
}

pub(crate) fn reset(dry_run: bool) -> Result<Value> {
    let mut held = setting(dry_run)?;
    let path = vidcut_project::preferences::path();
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
    let mut v = describe(&p);
    v["backup"] = json!(backup);
    Ok(v)
}

fn free_backup(path: &std::path::Path) -> PathBuf {
    let first = path.with_extension("toml.bak");
    std::iter::once(first.clone())
        .chain((2..).map(|n| path.with_extension(format!("toml.bak.{n}"))))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

pub(crate) fn set(patch: &PreferencesPatch, dry_run: bool) -> Result<Value> {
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
    patch: &vidcut_project::preferences::GuidesPatch,
    dry_run: bool,
) -> Result<Value> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    p.viewer.guides = p.viewer.guides.applied(patch);
    p.check()?;
    if dry_run {
        return Ok(json!({ "guides": p.viewer.guides }));
    }
    write(&p, &mut held.last)?;
    Ok(json!({ "guides": p.viewer.guides }))
}

pub(crate) fn set_scopes(
    patch: &vidcut_project::preferences::ScopesPatch,
    dry_run: bool,
) -> Result<Value> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    p.viewer.scopes = p.viewer.scopes.patched(patch);
    p.check()?;
    if !dry_run && *patch != Default::default() {
        write(&p, &mut held.last)?;
    }
    Ok(json!({ "scopes": p.viewer.scopes }))
}

pub(crate) fn set_favorite_effects(
    add: Option<&str>,
    remove: Option<&str>,
    toggle: Option<&str>,
    dry_run: bool,
) -> Result<Value> {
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
    Ok(json!({ "favorites": p.favorite_effects }))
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

fn key_row(b: &Bindings, s: &Shortcut) -> Value {
    let shown = |parts: Vec<&str>| {
        parts
            .into_iter()
            .map(key_name)
            .collect::<Vec<_>>()
            .join("+")
    };
    let level = match s.keys {
        Keys::Own(a, _) | Keys::Same(a) => Some(s.group.level().unwrap_or(a.panel()).name()),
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
    json!({
        "group": s.group,
        "group_title": s.group.title(),
        "level": level,
        "title": s.title,
        "action": action,
        "keys": b.row(s).into_iter().map(shown).collect::<Vec<_>>(),
        "default_keys": default_keys,
        "custom": custom,
        "conflicts": conflicts,
        "follows": follows,
        "explanation": s.explanation.map(|e| b.explain(e)),
    })
}

fn in_force(b: &Bindings) -> Value {
    json!({ "set": b.set_name().unwrap_or(OWN), "changed": b.any_custom() })
}

pub(crate) fn keys_list(key: Option<Combo>) -> Result<Value> {
    let b = bindings_of(&read()?)?;
    let rows: Vec<Value> = SHORTCUTS
        .iter()
        .filter(|s| key.is_none_or(|k| b.combos(s).contains(&k)))
        .map(|s| key_row(&b, s))
        .collect();
    let mut out = in_force(&b);
    out["shortcuts"] = json!(rows);
    Ok(out)
}

fn keys_changed(
    p: &Preferences,
    before: &Bindings,
    dry_run: bool,
    last: &mut Option<OwnLayoutWrite>,
) -> Result<Value> {
    p.check()?;
    let after = bindings_of(p)?;
    if !dry_run {
        write(p, last)?;
    }
    let changed: Vec<Value> = SHORTCUTS
        .iter()
        .filter(|s| matches!(s.keys, Keys::Own(a, _) if before.keys(a) != after.keys(a)))
        .map(|s| key_row(&after, s))
        .collect();
    let rows: Vec<Value> = SHORTCUTS.iter().map(|s| key_row(&after, s)).collect();
    let mut out = in_force(&after);
    out["changed_keys"] = json!(changed);
    out["shortcuts"] = json!(rows);
    Ok(out)
}

pub(crate) fn keys_set(action: Action, keys: &[Combo], dry_run: bool) -> Result<Value> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let before = bindings_of(&p)?;
    p.keys = before.set(action, keys)?;
    keys_changed(&p, &before, dry_run, &mut held.last)
}

pub(crate) fn keys_reset(action: Option<Action>, dry_run: bool) -> Result<Value> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let before = bindings_of(&p)?;
    p.keys = before.reset(action)?;
    keys_changed(&p, &before, dry_run, &mut held.last)
}

pub(crate) fn keys_sets() -> Result<Value> {
    let b = bindings_of(&read()?)?;
    let dir = key_sets::dir();
    let listing = key_sets::all(&dir);
    let sets: Vec<Value> = listing
        .sets
        .iter()
        .map(|s| match s.built_in {
            true => json!({ "name": s.name, "built_in": true }),
            false => json!({
                "name": s.name,
                "built_in": false,
                "base": s.base,
                "path": dir.join(format!("{}.toml", s.name)),
            }),
        })
        .collect();
    let refused: Vec<Value> = listing
        .refused
        .iter()
        .map(|r| json!({ "name": r.name, "path": r.path, "why": r.why }))
        .collect();
    let mut out = in_force(&b);
    out["sets"] = json!(sets);
    out["refused"] = json!(refused);
    Ok(out)
}

fn named_set(name: &str) -> Option<String> {
    (!key_sets::same(name, OWN)).then(|| name.to_string())
}

pub(crate) fn keys_use(set: &str, dry_run: bool) -> Result<Value> {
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
) -> Result<Value> {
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
    Ok(json!({ "saved": set.name, "path": path }))
}

pub(crate) fn keys_delete(name: &str, dry_run: bool) -> Result<Value> {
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
    Ok(json!({ "deleted": name.trim(), "path": path, "was_in_force": was_in_force }))
}

pub(crate) fn keys_export(set: &str, path: &std::path::Path, dry_run: bool) -> Result<Value> {
    let found = key_sets::export(&key_sets::dir(), set, path, dry_run)?;
    Ok(json!({ "exported": found.name, "path": path }))
}

pub(crate) fn keys_import(
    from: &std::path::Path,
    name: Option<&str>,
    overwrite: bool,
    dry_run: bool,
) -> Result<Value> {
    let mut held = setting(dry_run)?;
    let mut p = load()?;
    let before = bindings_of(&p)?;
    let (set, path, read) = key_sets::import(&key_sets::dir(), from, name, overwrite, dry_run)?;
    p.keys = set.keys;
    p.key_set = named_set(&set.name);
    let mut out = keys_changed(&p, &before, dry_run, &mut held.last)?;
    out["imported"] = json!(set.name);
    out["path"] = json!(path);
    out["unknown_commands"] = json!(read.unknown);
    out["unusable_keys"] = json!(read.unusable);
    let conflicts: Vec<Value> = read
        .conflicts
        .iter()
        .map(|c| json!({ "key": c.combo.shown(), "level": c.panel.name(), "actions": c.actions }))
        .collect();
    out["conflicts"] = json!(conflicts);
    Ok(out)
}

pub(crate) fn index_layout(name: &str) -> Option<IndexColumnLayout> {
    read().ok()?.index_layouts.remove(name.trim())
}

pub(crate) fn index_layouts_list() -> Result<Value> {
    let p = read()?;
    Ok(json!({
        "active": p.index_layout,
        "layouts": p.index_layouts,
    }))
}

pub(crate) fn index_layouts_save(
    name: &str,
    columns: &[IndexColumn],
    widths: &[f32],
    overwrite: bool,
    dry_run: bool,
) -> Result<Value> {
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
    Ok(json!({ "name": name, "layout": layout }))
}

pub(crate) fn index_layouts_use(name: Option<&str>, dry_run: bool) -> Result<Value> {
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
    Ok(json!({ "active": p.index_layout, "layout": layout }))
}

pub(crate) fn index_layouts_delete(name: &str, dry_run: bool) -> Result<Value> {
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
    Ok(json!({ "deleted": name, "was_active": was_active }))
}

fn format_toml(p: &Preferences) -> Result<String> {
    Ok(format!(
        "# vidcut preferences: `vidcut preferences set --help`, or File > Preferences.\n\n{}",
        toml::to_string(p).map_err(|e| Error::internal(e.to_string()))?
    ))
}

fn write_toml_to(path: &std::path::Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    }
    vidcut_project::temp::write(path, text.as_bytes())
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
    let text = format_toml(&p)?;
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
        &vidcut_project::preferences::path(),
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
    let text = format_toml(p)?;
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
    write_in(&vidcut_project::preferences::path(), last, p)?;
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

fn system_look() -> Value {
    let look = crate::look::current();
    json!({
        "light": look.light,
        "accent": look.accent.base.to_string(),
    })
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

fn cache_usage(p: &Preferences) -> Value {
    let usage = disk_cache::usage(
        &policy_of(p),
        vidcut_project::disk_cache::Disk::of(&dirs::cache()),
    );
    let mut v = json!({
        "path": dirs::cache(),
        "files": usage.files,
        "mb": mb(usage.bytes),
        "keep_free_percent": disk_cache::KEEP_FREE_PERCENT,
        "models": folder_usage(&dirs::models()),
        "replies": folder_usage(&vidcut_ai::speech_api::replies_folder()),
    });
    for (key, bytes) in [
        ("chosen_mb", usage.chosen),
        ("limit_mb", usage.limit),
        ("disk_mb", usage.disk.map(|d| d.size)),
        ("free_mb", usage.disk.map(|d| d.free)),
    ] {
        if let Some(bytes) = bytes {
            v[key] = json!(bytes >> 20);
        }
    }
    v
}

fn folder_usage(dir: &std::path::Path) -> Value {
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
    json!({
        "path": dir,
        "files": files,
        "mb": mb(bytes),
    })
}

fn describe(p: &Preferences) -> Value {
    use vidcut_project::preferences::{CacheCodec, ProxyCodec};
    let decoding = p.gpu.acceleration && p.gpu.decoding;
    let played = crate::export::plays(decoding);
    let codecs: Vec<Value> = std::iter::once(ProxyCodec::Auto)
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
            json!({
                "codec": c,
                "encoder": first.map(|e| e.name.clone()),
                "uses": first.map(|e| e.label()),
                "plays_on": plays_on,
            })
        })
        .collect();
    let chosen: Vec<_> = CacheCodec::ALL.iter().map(|&c| (c, None)).collect();
    let caches = crate::env::cache_encoders(&chosen, p.gpu.acceleration, decoding);
    let cache_codecs: Vec<Value> = CacheCodec::ALL
        .iter()
        .zip(caches)
        .map(|(c, encoders)| {
            let first = encoders.first();
            json!({
                "codec": c,
                "name": c.name(),
                "encoder": first.map(|(e, _)| e.name.clone()),
                "uses": first.map(|(e, grade)| e.cache_label(*grade)),
            })
        })
        .collect();
    json!({
        "path": vidcut_project::preferences::path(),
        "preferences": p,
        "themes": themes::list(&crate::look::current()),
        "themes_folder": themes::dir(),
        "system_look": system_look(),
        "proxy_codecs": codecs,
        "cache_codecs": cache_codecs,
        "services": crate::services::describe(),
        "cache": cache_usage(p),
        "gpus": vidcut_media::gpus::list(),
        "gpu_chosen": vidcut_media::gpus::find(vidcut_media::gpus::list(), &p.gpu.device),
        "gpu_automatic": vidcut_media::gpus::automatic(),
        "player_memory_auto_mb": memory_auto_mb(),
        "player_video_memory_auto_mb": video_memory_auto_mb(p),
        "player_video_memory_shared": vidcut_play::player::SHARED_MEMORY,
        "player_video_memory_lent_mb": vidcut_media::memory::video_cap().map(|b| b >> 20),
        "player_memory_lent_mb": vidcut_play::player::memory_lent().map(|b| b >> 20),
        "system_memory_mb": vidcut_media::memory::system_memory().map(|b| b >> 20),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_keeps_user_named_index_layouts_when_dropping_unknown_keys() {
        let raw = r#"
bogus_key = 1
index_layout = "compact"

[index_layouts.compact]
columns = ["number", "track", "name"]
widths = [38.0, 34.0, 160.0]
"#;
        let mut table: toml::Table = toml::from_str(raw).unwrap();
        let ignored = prune(&mut table, &known(), "");
        assert_eq!(ignored, vec!["bogus_key".to_string()]);
        let parsed: Preferences = toml::Value::Table(table).try_into().unwrap();
        assert_eq!(parsed.index_layout.as_deref(), Some("compact"));
        assert_eq!(
            parsed.index_layouts["compact"].columns,
            vec![IndexColumn::Number, IndexColumn::Track, IndexColumn::Name]
        );
    }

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
        std::fs::write(&file, format_toml(&p_ext).unwrap()).unwrap();
        let (p3, own3) = load_with_own_layout_check_in(&file, &mut last).unwrap();
        assert!(!own3);
        assert!(!p3.appearance.layout_locked);
        assert!(last.is_none());

        std::fs::write(&file, format_toml(&p_unrelated).unwrap()).unwrap();
        let (p4, own4) = load_with_own_layout_check_in(&file, &mut last).unwrap();
        assert!(!own4);
        assert!(p4.appearance.layout_locked);

        set_layout_in(&file, &mut last, Some(false), None).unwrap();
        std::fs::write(&file, "not valid toml = [").unwrap();
        assert!(load_with_own_layout_check_in(&file, &mut last).is_err());
        assert!(last.is_none());
    }
}
