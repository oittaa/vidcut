use crate::model::SheetId;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use crate::compressor;
use crate::error::{Error, Result};
use crate::model::{
    Bus, BusOrTrack, ClipCompressor, Compressor, DynamicsPreset, DynamicsUserPreset, Expander,
    Limiter, Project, Sidechain, TrackDynamics, TrackId, Tracks,
};
use crate::sound_sets::{ExpanderSet, LimiterSet, SidechainSet, TrackDynamicsSet};

pub const EXPANDER_THRESHOLD_DB: RangeInclusive<f64> = -50.0..=0.0;
pub const RANGE_DB: RangeInclusive<f64> = 0.0..=60.0;
pub const EXPANDER_RATIO: RangeInclusive<f64> = 1.1..=3.0;
pub const EXPANDER_ATTACK_MS: RangeInclusive<f64> = 0.5..=100.0;
pub const LIMITER_THRESHOLD_DB: RangeInclusive<f64> = -30.0..=0.0;
pub const LIMITER_ATTACK_MS: RangeInclusive<f64> = 0.7..=30.0;
pub const MAKEUP_DB: RangeInclusive<f64> = 0.0..=20.0;
const LIMITER_RATIO: f64 = 20.0;
const GATE_SLOPE: f64 = 4.0;

const TICK: u32 = 3;
const FLOOR_DB: f64 = -100.0;
const KNEE_TOP: f64 = 0.1;
const KNEE_REACH: f64 = 0.13;
const KNEE_BEND: f64 = 0.153451;
const KNEE_POWER: f64 = 1.4;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DynamicsPresetInfo {
    pub name: String,
    pub built_in: bool,
    pub preset: Option<DynamicsPreset>,
    pub settings: DynamicsUserPreset,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DynamicsMeter {
    pub gr_db: [f32; 3],
    pub key_peak: f32,
}

pub fn presets_dir() -> PathBuf {
    crate::dirs::config().join("dynamics_presets")
}

pub fn first<S>() -> TrackDynamics<S> {
    TrackDynamics {
        on: true,
        expander: Expander {
            on: false,
            gate: false,
            threshold_db: -35.0,
            range_db: 18.0,
            ratio: 1.1,
            attack_ms: 1.4,
            hold_ms: 0.0,
            release_ms: 93.0,
        },
        compressor: compressor::module(),
        limiter: Limiter {
            on: false,
            threshold_db: -21.0,
            attack_ms: 0.71,
            hold_ms: 0.0,
            release_ms: 93.0,
        },
        makeup_db: 0.0,
        sidechain: Sidechain::default(),
    }
}

pub const PRESETS: [DynamicsPreset; 6] = [
    DynamicsPreset::DialogBasic,
    DynamicsPreset::DialogCompression,
    DynamicsPreset::DialogLevelerExpander,
    DynamicsPreset::DialogLevelerFullExpander,
    DynamicsPreset::DialogLevelerSoftKnee,
    DynamicsPreset::MusicPumper,
];

pub fn preset_name(p: DynamicsPreset) -> &'static str {
    match p {
        DynamicsPreset::DialogBasic => "Dialog - Basic",
        DynamicsPreset::DialogCompression => "Dialog - Compression",
        DynamicsPreset::DialogLevelerExpander => "Dialog leveler - Expander",
        DynamicsPreset::DialogLevelerFullExpander => "Dialog leveler - Full expander",
        DynamicsPreset::DialogLevelerSoftKnee => "Dialog leveler - Soft knee",
        DynamicsPreset::MusicPumper => "Music pumper",
    }
}

fn expander_of(on: bool, [threshold_db, range_db, ratio, hold_ms]: [f64; 4]) -> Expander {
    Expander {
        on,
        threshold_db,
        range_db,
        ratio,
        hold_ms,
        ..first::<String>().expander
    }
}

fn compressor_of(
    [threshold_db, ratio, knee, attack_ms, hold_ms, release_ms]: [f64; 6],
) -> Compressor {
    Compressor {
        on: true,
        threshold_db,
        ratio,
        knee,
        mix: 0.0,
        attack_ms,
        hold_ms,
        release_ms,
    }
}

pub(crate) fn preset<S>(p: DynamicsPreset, sidechain: Sidechain<S>) -> TrackDynamics<S> {
    let base = first::<S>();
    let leveler = compressor_of([-29.0, 2.7, 64.0, 24.0, 0.0, 50.0]);
    let (expander, compressor, limiter, makeup_db) = match p {
        DynamicsPreset::DialogBasic => (
            base.expander,
            compressor_of([-22.7, 3.3, 0.0, 4.7, 32.0, 220.0]),
            base.limiter,
            4.8,
        ),
        DynamicsPreset::DialogCompression => (
            base.expander,
            compressor_of([-23.1, 2.5, 20.0, 6.9, 0.0, 84.0]),
            base.limiter,
            1.6,
        ),
        DynamicsPreset::DialogLevelerExpander => (
            expander_of(true, [-35.8, 9.6, 1.3, 1.5]),
            leveler,
            base.limiter,
            3.9,
        ),
        DynamicsPreset::DialogLevelerFullExpander => (
            expander_of(true, [-18.7, 19.2, 1.4, 1.5]),
            Compressor {
                threshold_db: -34.4,
                ..leveler
            },
            base.limiter,
            9.7,
        ),
        DynamicsPreset::DialogLevelerSoftKnee => (base.expander, leveler, base.limiter, 3.9),
        DynamicsPreset::MusicPumper => (
            base.expander,
            compressor_of([-12.3, 3.0, 0.0, 10.0, 32.0, 50.0]),
            Limiter {
                threshold_db: -11.1,
                release_ms: 147.0,
                ..base.limiter
            },
            1.7,
        ),
    };
    TrackDynamics {
        on: true,
        expander,
        compressor,
        limiter,
        makeup_db,
        sidechain,
    }
}

pub fn preset_for<S>(p: DynamicsPreset, sidechain: Sidechain<S>, bus: bool) -> TrackDynamics<S> {
    let mut d = preset(p, sidechain);
    if bus {
        d.expander.on = false;
    }
    d
}

pub fn preset_of_kind<S: Clone + PartialEq>(
    d: &TrackDynamics<S>,
    bus: bool,
) -> Option<DynamicsPreset> {
    PRESETS
        .into_iter()
        .find(|&p| preset_for(p, d.sidechain.clone(), bus) == *d)
}

fn preset_to_user<S>(name: String, d: &TrackDynamics<S>) -> DynamicsUserPreset {
    DynamicsUserPreset {
        name,
        on: d.on,
        expander: d.expander,
        compressor: d.compressor,
        limiter: d.limiter,
        makeup_db: d.makeup_db,
    }
}

pub fn user_to_dynamics<S>(
    p: &DynamicsUserPreset,
    sidechain: Sidechain<S>,
    bus: bool,
) -> TrackDynamics<S> {
    let mut expander = p.expander;
    if bus {
        expander.on = false;
    }
    TrackDynamics {
        on: p.on,
        expander,
        compressor: p.compressor,
        limiter: p.limiter,
        makeup_db: p.makeup_db,
        sidechain,
    }
}

fn is_builtin_name(name: &str) -> bool {
    let low = name.trim().to_lowercase();
    PRESETS
        .iter()
        .any(|&p| preset_name(p).to_lowercase() == low)
}

fn preset_file(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.toml"))
}

fn read_user_preset_file(path: &Path) -> Result<DynamicsUserPreset> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    let p: DynamicsUserPreset =
        toml::from_str(&text).map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    checked(&user_to_dynamics::<BusOrTrack>(
        &p,
        Sidechain::default(),
        false,
    ))?;
    Ok(p)
}

pub fn list_user_presets(dir: &Path) -> Vec<DynamicsUserPreset> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    let mut out = Vec::new();
    for path in files {
        if let Ok(p) = read_user_preset_file(&path)
            && !is_builtin_name(&p.name)
        {
            out.push(p);
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

pub fn list_all_presets(dir: &Path) -> Vec<DynamicsPresetInfo> {
    let mut out: Vec<DynamicsPresetInfo> = PRESETS
        .into_iter()
        .map(|p| {
            let name = preset_name(p).to_string();
            let d = preset::<BusOrTrack>(p, Sidechain::default());
            DynamicsPresetInfo {
                name: name.clone(),
                built_in: true,
                preset: Some(p),
                settings: preset_to_user(name, &d),
            }
        })
        .collect();
    for u in list_user_presets(dir) {
        out.push(DynamicsPresetInfo {
            name: u.name.clone(),
            built_in: false,
            preset: None,
            settings: u,
        });
    }
    out
}

fn find_user_file(dir: &Path, name: &str) -> Option<(PathBuf, DynamicsUserPreset)> {
    let want = name.trim().to_lowercase();
    let entries = std::fs::read_dir(dir).ok()?;
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    for path in files {
        if let Ok(p) = read_user_preset_file(&path)
            && p.name.to_lowercase() == want
        {
            return Some((path, p));
        }
    }
    None
}

fn load_user_preset(dir: &Path, name: &str) -> Result<DynamicsUserPreset> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(Error::usage("a preset needs a name"));
    }
    find_user_file(dir, trimmed)
        .map(|(_, p)| p)
        .ok_or_else(|| Error::not_found(format!("no dynamics preset {trimmed:?}")))
}

pub fn user_preset_of<'a, S: Clone + PartialEq>(
    users: &'a [DynamicsUserPreset],
    d: &TrackDynamics<S>,
    bus: bool,
) -> Option<&'a str> {
    users
        .iter()
        .find(|u| user_to_dynamics(u, d.sidechain.clone(), bus) == *d)
        .map(|u| u.name.as_str())
}

pub fn user_preset_exists(dir: &Path, name: &str) -> bool {
    let Ok(clean) = crate::looks::checked_name("preset", name) else {
        return false;
    };
    !is_builtin_name(&clean)
        && (find_user_file(dir, &clean).is_some() || preset_file(dir, &clean).exists())
}

pub fn save_user_preset<S>(
    dir: &Path,
    name: &str,
    d: &TrackDynamics<S>,
    overwrite: bool,
    dry_run: bool,
) -> Result<(DynamicsUserPreset, PathBuf)> {
    let clean = crate::looks::checked_name("preset", name)?;
    if is_builtin_name(&clean) {
        return Err(Error::invalid(format!(
            "preset {clean:?} is built in and can't be replaced"
        )));
    }
    checked(d)?;
    let existing = find_user_file(dir, &clean).map(|(p, _)| p);
    let path = existing.clone().unwrap_or_else(|| preset_file(dir, &clean));
    if (existing.is_some() || path.exists()) && !overwrite {
        return Err(Error::invalid(format!(
            "preset {clean:?} exists; pass overwrite to replace it"
        )));
    }
    let saved = preset_to_user(clean, d);
    if !dry_run {
        let text = toml::to_string(&saved).map_err(|e| Error::internal(e.to_string()))?;
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
        crate::temp::write(&path, text.as_bytes())
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok((saved, path))
}

pub fn delete_user_preset(dir: &Path, name: &str, dry_run: bool) -> Result<PathBuf> {
    let trimmed = name.trim();
    if is_builtin_name(trimmed) {
        return Err(Error::invalid(format!(
            "{trimmed:?} is built in and can't be deleted"
        )));
    }
    let Some((path, _)) = find_user_file(dir, trimmed) else {
        return Err(Error::not_found(format!(
            "no user dynamics preset {trimmed:?}"
        )));
    };
    if !dry_run {
        std::fs::remove_file(&path)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok(path)
}

pub(crate) fn in_range(of: &str, name: &str, v: f64, range: &RangeInclusive<f64>) -> Result<()> {
    if range.contains(&v) {
        return Ok(());
    }
    Err(Error::invalid(format!(
        "{of} {name} {v} is outside {}..{}",
        range.start(),
        range.end()
    )))
}

fn checked<S>(d: &TrackDynamics<S>) -> Result<()> {
    let e = &d.expander;
    in_range(
        "expander",
        "threshold",
        e.threshold_db,
        &EXPANDER_THRESHOLD_DB,
    )?;
    in_range("expander", "range", e.range_db, &RANGE_DB)?;
    in_range("expander", "ratio", e.ratio, &EXPANDER_RATIO)?;
    in_range("expander", "attack", e.attack_ms, &EXPANDER_ATTACK_MS)?;
    in_range("expander", "hold", e.hold_ms, &compressor::HOLD_MS)?;
    in_range("expander", "release", e.release_ms, &compressor::RELEASE_MS)?;
    compressor::checked(&d.compressor)?;
    let l = &d.limiter;
    in_range(
        "limiter",
        "threshold",
        l.threshold_db,
        &LIMITER_THRESHOLD_DB,
    )?;
    in_range("limiter", "attack", l.attack_ms, &LIMITER_ATTACK_MS)?;
    in_range("limiter", "hold", l.hold_ms, &compressor::HOLD_MS)?;
    in_range("limiter", "release", l.release_ms, &compressor::RELEASE_MS)?;
    in_range("dynamics", "make up", d.makeup_db, &MAKEUP_DB)?;
    if d.sidechain.on && d.sidechain.source.is_none() {
        return Err(Error::invalid("the sidechain needs a source to be on"));
    }
    Ok(())
}

fn sidechained<S>(
    mut c: Sidechain<S>,
    set: &SidechainSet,
    source: Option<Option<S>>,
) -> Sidechain<S> {
    if let Some(source) = source {
        c.source = source;
        c.on &= c.source.is_some();
    }
    c.on = set.on.unwrap_or(c.on);
    c
}

fn expanded(mut e: Expander, set: &ExpanderSet) -> Expander {
    e.on = set.on.unwrap_or(e.on);
    e.gate = set.gate.unwrap_or(e.gate);
    e.threshold_db = set.threshold_db.unwrap_or(e.threshold_db);
    e.range_db = set.range_db.unwrap_or(e.range_db);
    e.ratio = set.ratio.unwrap_or(e.ratio);
    e.attack_ms = set.attack_ms.unwrap_or(e.attack_ms);
    e.hold_ms = set.hold_ms.unwrap_or(e.hold_ms);
    e.release_ms = set.release_ms.unwrap_or(e.release_ms);
    e
}

fn limited(mut l: Limiter, set: &LimiterSet) -> Limiter {
    l.on = set.on.unwrap_or(l.on);
    l.threshold_db = set.threshold_db.unwrap_or(l.threshold_db);
    l.attack_ms = set.attack_ms.unwrap_or(l.attack_ms);
    l.hold_ms = set.hold_ms.unwrap_or(l.hold_ms);
    l.release_ms = set.release_ms.unwrap_or(l.release_ms);
    l
}

fn apply<S>(
    mut d: TrackDynamics<S>,
    set: &TrackDynamicsSet,
    source: Option<Option<S>>,
    bus: bool,
    dir: &Path,
) -> Result<TrackDynamics<S>> {
    if set.preset.is_some() && set.user_preset.is_some() {
        return Err(Error::usage("give only one of preset and user_preset"));
    }
    if set
        .compressor
        .as_ref()
        .is_some_and(|c| c.makeup_db.is_some())
    {
        return Err(Error::invalid(
            "a track's compressor takes no makeup_db: the Dynamics have makeup_db",
        ));
    }
    if bus && set.expander.as_ref().is_some_and(|e| e.on == Some(true)) {
        return Err(Error::invalid("a bus has no Expander/Gate"));
    }
    if let Some(p) = set.preset {
        d = preset_for(p, d.sidechain, bus);
    } else if let Some(name) = &set.user_preset {
        let u = load_user_preset(dir, name)?;
        d = user_to_dynamics(&u, d.sidechain, bus);
    }
    d.on = set.on.unwrap_or(d.on);
    if let Some(c) = &set.sidechain {
        d.sidechain = sidechained(d.sidechain, c, source);
    }
    if let Some(e) = &set.expander {
        d.expander = expanded(d.expander, e);
    }
    if bus {
        d.expander.on = false;
    }
    if let Some(c) = &set.compressor {
        d.compressor = compressor::apply(d.compressor, c);
    }
    if let Some(l) = &set.limiter {
        d.limiter = limited(d.limiter, l);
    }
    d.makeup_db = set.makeup_db.unwrap_or(d.makeup_db);
    Ok(d)
}

fn named_source(set: &TrackDynamicsSet) -> Option<Option<String>> {
    set.sidechain.as_ref().and_then(|c| c.source.clone())
}

pub fn check(old: Option<&TrackDynamics<String>>, set: &TrackDynamicsSet) -> Result<()> {
    patched_with(old, set, named_source(set), false, &presets_dir()).map(|_| ())
}

pub fn check_bus(old: Option<&TrackDynamics<String>>, set: &TrackDynamicsSet) -> Result<()> {
    patched_with(old, set, named_source(set), true, &presets_dir()).map(|_| ())
}

pub fn patched_named(set: &TrackDynamicsSet) -> Result<TrackDynamics<String>> {
    patched_with(None, set, named_source(set), false, &presets_dir())
}

pub fn patched(
    old: Option<&TrackDynamics>,
    set: &TrackDynamicsSet,
    source: Option<Option<BusOrTrack>>,
) -> Result<TrackDynamics> {
    patched_with(old, set, source, false, &presets_dir())
}

pub fn patched_bus(
    old: Option<&TrackDynamics>,
    set: &TrackDynamicsSet,
    source: Option<Option<BusOrTrack>>,
) -> Result<TrackDynamics> {
    patched_with(old, set, source, true, &presets_dir())
}

fn patched_with<S: Clone>(
    old: Option<&TrackDynamics<S>>,
    set: &TrackDynamicsSet,
    source: Option<Option<S>>,
    bus: bool,
    dir: &Path,
) -> Result<TrackDynamics<S>> {
    let d = apply(old.cloned().unwrap_or_else(first), set, source, bus, dir)?;
    checked(&d)?;
    if bus && d.expander.on {
        return Err(Error::invalid("a bus has no Expander/Gate"));
    }
    Ok(d)
}

pub fn checked_source(
    p: &Project,
    sheet_id: &SheetId,
    target: &str,
    source: Option<&str>,
) -> Result<Option<BusOrTrack>> {
    let Some(source) = source else {
        return Ok(None);
    };
    if source == target {
        return Err(Error::invalid(format!(
            "{target} can't be the sidechain source of itself"
        )));
    }
    match p.track(sheet_id, source) {
        None => Err(Error::not_found(format!(
            "no track {source} for the sidechain of {target}"
        ))),
        Some(t) if !t.has_sound() => Err(Error::invalid(format!(
            "{source} is not an audio track: it can't be the sidechain source of {target}"
        ))),
        Some(t) => Ok(Some(BusOrTrack::Track(t.id))),
    }
}

pub fn checked_bus_source(
    p: &Project,
    sheet_id: &SheetId,
    buses: &[Bus],
    target: &str,
    source: Option<&str>,
) -> Result<Option<BusOrTrack>> {
    let Some(source) = source else {
        return Ok(None);
    };
    if source == target {
        return Err(Error::invalid(format!(
            "{target} can't be the sidechain source of itself"
        )));
    }
    if Bus::position(buses, source).is_some() {
        return Ok(Some(BusOrTrack::Bus(source.to_string())));
    }
    match p.track(sheet_id, source) {
        Some(t) if t.has_sound() => Ok(Some(BusOrTrack::Track(t.id))),
        Some(_) => Err(Error::invalid(format!(
            "{source} is not an audio track: it can't be the sidechain source of {target}"
        ))),
        None => Err(Error::not_found(format!(
            "no track or bus {source} for the sidechain of {target}"
        ))),
    }
}

fn track_source_problem(tracks: &Tracks, target: &str, source: TrackId) -> Result<()> {
    match tracks.by_id(source) {
        None => Err(Error::not_found(format!(
            "the sidechain of {target} reads a track that is gone"
        ))),
        Some(t) if !t.has_sound() => Err(Error::invalid(format!(
            "{} is not an audio track: it can't be the sidechain source of {target}",
            t.place()
        ))),
        Some(_) => Ok(()),
    }
}

pub fn checked_track_source(
    tracks: &Tracks,
    target: TrackId,
    source: Option<&BusOrTrack>,
) -> Result<()> {
    let name = tracks.place_of(target).unwrap_or_default();
    match source {
        None => Ok(()),
        Some(BusOrTrack::Track(s)) if *s == target => Err(Error::invalid(format!(
            "{name} can't be the sidechain source of itself"
        ))),
        Some(BusOrTrack::Track(s)) => track_source_problem(tracks, &name, *s),
        Some(BusOrTrack::Bus(b)) => Err(Error::not_found(format!(
            "no track {b} for the sidechain of {name}"
        ))),
    }
}

pub fn checked_bus_strip(
    tracks: &Tracks,
    buses: &[Bus],
    target: &str,
    source: Option<&BusOrTrack>,
) -> Result<()> {
    match source {
        None => Ok(()),
        Some(BusOrTrack::Bus(b)) if b == target => Err(Error::invalid(format!(
            "{target} can't be the sidechain source of itself"
        ))),
        Some(BusOrTrack::Bus(b)) if Bus::position(buses, b).is_some() => Ok(()),
        Some(BusOrTrack::Bus(b)) => Err(Error::not_found(format!(
            "no track or bus {b} for the sidechain of {target}"
        ))),
        Some(BusOrTrack::Track(s)) => track_source_problem(tracks, target, *s),
    }
}

fn dropped(c: &mut Sidechain) {
    c.source = None;
    c.on = false;
}

pub fn tidy(p: &mut Project, sheet_id: &SheetId) {
    let sounds: Vec<TrackId> = p
        .tracks(sheet_id)
        .iter()
        .filter(|t| t.has_sound())
        .map(|t| t.id)
        .collect();
    for t in p.tracks_mut(sheet_id).heads_mut() {
        let id = BusOrTrack::Track(t.id);
        if let Some(c) = t.dynamics.as_mut().map(|d| &mut d.sidechain)
            && c.source
                .as_ref()
                .is_some_and(|s| *s == id || !s.track().is_some_and(|s| sounds.contains(&s)))
        {
            dropped(c);
        }
    }
    if let Some(buses) = p.timeline_of_mut(sheet_id).and_then(|t| t.buses.as_mut()) {
        let bus_ids: Vec<String> = buses.iter().map(Bus::id).collect();
        for b in buses.iter_mut() {
            let id = b.id();
            let kept = |s: &BusOrTrack| match s {
                BusOrTrack::Bus(s) => *s != id && bus_ids.contains(s),
                BusOrTrack::Track(s) => sounds.contains(s),
            };
            if let Some(c) = b.dynamics.as_mut().map(|d| &mut d.sidechain)
                && c.source.as_ref().is_some_and(|s| !kept(s))
            {
                dropped(c);
            }
        }
    }
}

pub fn problem<S>(d: &TrackDynamics<S>) -> Option<String> {
    checked(d).err().map(|e| e.message)
}

pub fn bus_problem<S>(d: &TrackDynamics<S>) -> Option<String> {
    if d.expander.on {
        return Some("a bus has no Expander/Gate".into());
    }
    problem(d)
}

impl<S> TrackDynamics<S> {
    pub fn heard(&self) -> bool {
        self.on
            && (self.expander.on || self.compressor.on || self.limiter.on || self.makeup_db != 0.0)
    }

    pub fn bus_heard(&self) -> bool {
        self.on && (self.compressor.on || self.limiter.on || self.makeup_db != 0.0)
    }
}

pub(crate) fn over_db(above: f64, knee: f64) -> f64 {
    let top = KNEE_TOP * knee;
    if above >= top {
        above
    } else if above <= -KNEE_REACH * knee {
        0.0
    } else {
        (above + KNEE_BEND * (top - above).powf(KNEE_POWER)).max(0.0)
    }
}

pub(crate) fn compressed_db(c: &Compressor, level_db: f64) -> f64 {
    -(1.0 - c.ratio.recip()) * over_db(level_db - c.threshold_db, c.knee)
}

fn limited_db(l: &Limiter, level_db: f64) -> f64 {
    -(1.0 - LIMITER_RATIO.recip()) * (level_db - l.threshold_db).max(0.0)
}

fn expanded_db(e: &Expander, level_db: f64) -> f64 {
    (expansion(e) * (level_db - e.threshold_db)).clamp(-e.range_db, 0.0)
}

pub fn steady_db_kind<S>(d: &TrackDynamics<S>, level_db: f64, bus: bool) -> f64 {
    let mut level = level_db;
    if !bus && d.expander.on {
        level += expanded_db(&d.expander, level);
    }
    if d.compressor.on {
        let (wet, dry) = mixed(d.compressor.mix);
        let gain = 10f64.powf(compressed_db(&d.compressor, level) / 20.0);
        level += 20.0 * (wet * gain + dry).log10();
    }
    if d.limiter.on {
        level += limited_db(&d.limiter, level);
    }
    level + d.makeup_db
}

fn mixed(mix: f64) -> (f64, f64) {
    let dry = mix / 100.0;
    (1.0 - dry, dry)
}

fn expansion(e: &Expander) -> f64 {
    match e.gate {
        true => GATE_SLOPE,
        false => e.ratio - 1.0,
    }
}

fn pole(ms: f64, rate: f64) -> f64 {
    let ticks = ms * rate / (1000.0 * f64::from(TICK));
    match ticks > 0.0 {
        true => (-ticks.recip()).exp(),
        false => 0.0,
    }
}

fn decibels(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Law {
    Expand {
        threshold: f64,
        slope: f64,
    },
    Compress {
        threshold: f64,
        amount: f64,
        knee: f64,
    },
}

impl Law {
    fn gain_db(self, level: f64) -> f64 {
        match self {
            Law::Expand { threshold, slope } => slope * (level - threshold),
            Law::Compress {
                threshold,
                amount,
                knee,
            } => -amount * over_db(level - threshold, knee),
        }
    }
}

struct Times {
    attack_ms: f64,
    hold_ms: f64,
    release_ms: f64,
}

#[derive(Debug, Clone)]
struct Stage {
    law: Law,
    low: f64,
    high: f64,
    attack: f64,
    release: f64,
    hold: u64,
    held: u64,
    level: f64,
    peak: f32,
    count: u32,
    gain: f32,
    wet: f32,
    dry: f32,
    min_gain_db: f32,
    key_peak: f32,
}

impl Stage {
    fn new(law: Law, (low, high): (f64, f64), t: Times, (wet, dry): (f64, f64), rate: f64) -> Self {
        let level = low.max(FLOOR_DB).min(high);
        Self {
            law,
            low,
            high,
            attack: pole(t.attack_ms, rate),
            release: pole(t.release_ms, rate),
            hold: (t.hold_ms * rate / (1000.0 * f64::from(TICK))).round() as u64,
            held: 0,
            level,
            peak: 0.0,
            count: 0,
            gain: decibels(law.gain_db(level)),
            wet: wet as f32,
            dry: dry as f32,
            min_gain_db: 0.0,
            key_peak: 0.0,
        }
    }

    fn expander(e: &Expander, rate: f64) -> Self {
        let slope = expansion(e);
        let law = Law::Expand {
            threshold: e.threshold_db,
            slope,
        };
        let low = e.threshold_db - e.range_db / slope;
        let t = Times {
            attack_ms: e.attack_ms,
            hold_ms: e.hold_ms,
            release_ms: e.release_ms,
        };
        Self::new(law, (low, e.threshold_db), t, (1.0, 0.0), rate)
    }

    fn compressor(c: &Compressor, rate: f64, makeup_db: f64) -> Self {
        let law = Law::Compress {
            threshold: c.threshold_db,
            amount: 1.0 - c.ratio.recip(),
            knee: c.knee,
        };
        let low = c.threshold_db - KNEE_REACH * c.knee;
        let t = Times {
            attack_ms: c.attack_ms,
            hold_ms: c.hold_ms,
            release_ms: c.release_ms,
        };
        let (wet, dry) = mixed(c.mix);
        let wet = wet * 10f64.powf(makeup_db / 20.0);
        Self::new(law, (low, f64::INFINITY), t, (wet, dry), rate)
    }

    fn limiter(l: &Limiter, rate: f64) -> Self {
        let law = Law::Compress {
            threshold: l.threshold_db,
            amount: 1.0 - LIMITER_RATIO.recip(),
            knee: 0.0,
        };
        let t = Times {
            attack_ms: l.attack_ms,
            hold_ms: l.hold_ms,
            release_ms: l.release_ms,
        };
        Self::new(law, (l.threshold_db, f64::INFINITY), t, (1.0, 0.0), rate)
    }

    fn update(&mut self) {
        let input = match self.peak > 0.0 {
            true => 20.0 * f64::from(self.peak).log10(),
            false => FLOOR_DB,
        }
        .max(FLOOR_DB);
        if input > self.level {
            self.level = input + (self.level - input) * self.attack;
            self.held = self.hold;
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            self.level = input + (self.level - input) * self.release;
        }
        self.level = self.level.clamp(self.low, self.high);
        self.gain = decibels(self.law.gain_db(self.level));
        self.peak = 0.0;
    }

    fn run(&mut self, samples: &mut [f32], channels: usize, key: Option<(&[f32], usize, bool)>) {
        for (i, frame) in samples.chunks_exact_mut(channels).enumerate() {
            let detected = match key {
                Some((k, kch, true)) => {
                    let kch = kch.max(1);
                    k.get(i * kch..i * kch + 1).unwrap_or(&[])
                }
                Some((k, kch, false)) => {
                    let kch = kch.max(1);
                    k.get(i * kch..(i + 1) * kch).unwrap_or(&[])
                }
                None => &*frame,
            };
            let p = detected.iter().fold(0.0f32, |a, v| a.max(v.abs()));
            self.peak = self.peak.max(p);
            if key.is_some() {
                self.key_peak = self.key_peak.max(p);
            }
            self.count += 1;
            if self.count == TICK {
                self.count = 0;
                self.update();
            }
            let gain = self.gain * self.wet + self.dry;
            let gr = if gain < 1.0 {
                20.0 * gain.max(1e-5).log10()
            } else {
                0.0
            };
            self.min_gain_db = self.min_gain_db.min(gr);
            for sample in frame {
                *sample *= gain;
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Dynamics {
    stages: [Option<Stage>; 3],
    makeup: f32,
    channels: usize,
    key_peak: f32,
}

impl Dynamics {
    pub fn track<S>(d: &TrackDynamics<S>, rate: u32, channels: u16) -> Self {
        Self::built(d, rate, channels, false)
    }

    pub fn bus<S>(d: &TrackDynamics<S>, rate: u32, channels: u16) -> Self {
        Self::built(d, rate, channels, true)
    }

    fn built<S>(d: &TrackDynamics<S>, rate: u32, channels: u16, bus: bool) -> Self {
        let rate = f64::from(rate);
        let stages = [
            (!bus && d.expander.on).then(|| Stage::expander(&d.expander, rate)),
            d.compressor
                .on
                .then(|| Stage::compressor(&d.compressor, rate, 0.0)),
            d.limiter.on.then(|| Stage::limiter(&d.limiter, rate)),
        ];
        Self {
            stages,
            makeup: decibels(d.makeup_db),
            channels: usize::from(channels).max(1),
            key_peak: 0.0,
        }
    }

    pub fn clip(c: &ClipCompressor, rate: u32, channels: u16) -> Self {
        Self {
            stages: [
                None,
                Some(Stage::compressor(
                    &c.compressor,
                    f64::from(rate),
                    c.makeup_db,
                )),
                None,
            ],
            makeup: 1.0,
            channels: usize::from(channels).max(1),
            key_peak: 0.0,
        }
    }

    pub fn run(&mut self, samples: &mut [f32]) {
        self.run_keyed_with(samples, None);
    }

    pub fn run_keyed(&mut self, samples: &mut [f32], key: Option<&[f32]>) {
        self.run_keyed_with(samples, key.map(|k| (k, self.channels, false)));
    }

    pub fn run_keyed_with(&mut self, samples: &mut [f32], key: Option<(&[f32], usize, bool)>) {
        if let Some(stage) = self.stages[0].as_mut() {
            stage.run(samples, self.channels, None);
        }
        if let Some(stage) = self.stages[1].as_mut() {
            stage.run(samples, self.channels, key);
            self.key_peak = self.key_peak.max(stage.key_peak);
            stage.key_peak = 0.0;
        } else if let Some((k, kch, left_only)) = key {
            let frames = samples.len() / self.channels;
            let kch = kch.max(1);
            for i in 0..frames {
                let detected = if left_only {
                    k.get(i * kch..i * kch + 1).unwrap_or(&[])
                } else {
                    k.get(i * kch..(i + 1) * kch).unwrap_or(&[])
                };
                self.key_peak = detected.iter().fold(self.key_peak, |a, v| a.max(v.abs()));
            }
        }
        if let Some(stage) = self.stages[2].as_mut() {
            stage.run(samples, self.channels, None);
        }
        if self.makeup != 1.0 {
            for sample in samples {
                *sample *= self.makeup;
            }
        }
    }

    pub fn take_meter(&mut self) -> DynamicsMeter {
        let mut gr_db = [0.0f32; 3];
        for (slot, dst) in self.stages.iter_mut().zip(&mut gr_db) {
            if let Some(stage) = slot {
                *dst = std::mem::take(&mut stage.min_gain_db);
            }
        }
        let key_peak = std::mem::take(&mut self.key_peak);
        DynamicsMeter { gr_db, key_peak }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound_sets::CompressorSet;

    #[test]
    fn user_preset_saves_lists_loads_and_deletes_without_changing_sidechain() {
        let dir = tempfile::tempdir().unwrap();
        let mut src = first::<String>();
        src.compressor.on = true;
        src.compressor.threshold_db = -24.0;
        src.compressor.ratio = 4.0;
        src.makeup_db = 3.5;
        src.sidechain = Sidechain {
            on: true,
            source: Some("A2".into()),
        };
        let (saved, path) =
            save_user_preset(dir.path(), "Voice Punch", &src, false, false).unwrap();
        assert_eq!(saved.name, "Voice Punch");
        assert!(path.exists());
        assert_eq!(list_user_presets(dir.path()).len(), 1);
        let existing: TrackDynamics<String> = TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some("A3".into()),
            },
            ..first()
        };
        let loaded = patched_with(
            Some(&existing),
            &TrackDynamicsSet {
                user_preset: Some("Voice Punch".into()),
                ..Default::default()
            },
            None,
            false,
            dir.path(),
        )
        .unwrap();
        assert_eq!(loaded.compressor.threshold_db, -24.0);
        assert_eq!(loaded.makeup_db, 3.5);
        assert_eq!(loaded.sidechain, existing.sidechain);
        delete_user_preset(dir.path(), "Voice Punch", false).unwrap();
        assert!(list_user_presets(dir.path()).is_empty());
    }

    #[test]
    fn builtin_preset_cannot_be_overwritten_or_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let d = first::<String>();
        assert!(save_user_preset(dir.path(), "Dialog - Basic", &d, true, false).is_err());
        assert!(delete_user_preset(dir.path(), "Dialog - Basic", false).is_err());
    }

    #[test]
    fn loading_preset_on_bus_forces_expander_off_and_keeps_sidechain() {
        let dir = tempfile::tempdir().unwrap();
        let existing: TrackDynamics<String> = TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some("A1".into()),
            },
            ..first()
        };
        let d = patched_with(
            Some(&existing),
            &TrackDynamicsSet {
                preset: Some(DynamicsPreset::DialogLevelerExpander),
                ..Default::default()
            },
            None,
            true,
            dir.path(),
        )
        .unwrap();
        assert!(!d.expander.on);
        assert!(d.compressor.on);
        assert_eq!(d.sidechain, existing.sidechain);
    }

    #[test]
    fn bus_patch_refuses_enabling_expander() {
        let set = TrackDynamicsSet {
            expander: Some(ExpanderSet {
                on: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(check_bus(None, &set).is_err());
    }

    #[test]
    fn stereo_bus_sidechain_keys_off_left_channel_only() {
        let mut d: TrackDynamics = first();
        d.compressor.on = true;
        d.compressor.threshold_db = -30.0;
        d.compressor.ratio = 4.0;
        let frames = 48_000;
        let mut right_only_out = vec![0.25f32; frames * 2];
        let mut key_right = vec![0.0f32; frames * 2];
        for i in 0..frames {
            key_right[i * 2 + 1] = 0.5;
        }
        let mut proc_r = Dynamics::bus(&d, 48_000, 2);
        proc_r.run_keyed_with(&mut right_only_out, Some((&key_right, 2, true)));
        assert_eq!(right_only_out[right_only_out.len() - 1], 0.25);

        let mut left_only_out = vec![0.25f32; frames * 2];
        let mut key_left = vec![0.0f32; frames * 2];
        for i in 0..frames {
            key_left[i * 2] = 0.5;
        }
        let mut proc_l = Dynamics::bus(&d, 48_000, 2);
        proc_l.run_keyed_with(&mut left_only_out, Some((&key_left, 2, true)));
        let gain_db = 20.0 * f64::from(left_only_out[left_only_out.len() - 1] / 0.25).log10();
        assert_eq!((gain_db * 1000.0).round() / 1000.0, -17.985);
    }

    #[test]
    fn user_preset_exists_matches_saved_case_insensitively_and_excludes_builtins() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!user_preset_exists(dir.path(), "Voice Punch"));
        save_user_preset(dir.path(), "Voice Punch", &first::<String>(), false, false).unwrap();
        assert!(user_preset_exists(dir.path(), "voice punch"));
        assert!(!user_preset_exists(dir.path(), "Dialog - Basic"));
    }

    #[test]
    fn dynamics_meter_reports_gain_reduction_and_sidechain_key_peak() {
        let d = patched(
            None,
            &TrackDynamicsSet {
                compressor: Some(CompressorSet {
                    on: Some(true),
                    threshold_db: Some(-30.0),
                    ratio: Some(4.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let mut proc = Dynamics::track(&d, 48_000, 2);
        let mut samples = vec![0.25f32; 48_000 * 2];
        let key = vec![0.5f32; 48_000 * 2];
        proc.run_keyed_with(&mut samples, Some((&key, 2, false)));
        let meter = proc.take_meter();
        assert_eq!(meter.gr_db[0], 0.0);
        assert_eq!((f64::from(meter.gr_db[1]) * 10.0).round() / 10.0, -18.0);
        assert_eq!(meter.gr_db[2], 0.0);
        assert_eq!(meter.key_peak, 0.5);
    }
}
