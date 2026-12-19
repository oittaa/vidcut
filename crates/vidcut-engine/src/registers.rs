use std::io::Write;
use std::path::Path;
use vidcut_project::model::SheetId;

use vidcut_base::{Error, Result};
use vidcut_commands::registers::{
    Register, SLOTS, Slots, check_slot, encode_raw, global_path, parse_raw, slots_from_raw,
    summaries, unreadable_slots,
};
use vidcut_commands::{
    ClipAttribute, ClipRef, EditCommand, Envelope, OneOrMany, PasteKeyTiming, RegisterEntry,
    RegisterScope, RegisterSummary, RegistersClearAnswer, RegistersListAnswer,
    RegistersPasteAnswer, RegistersSaveAnswer, Request,
};
use vidcut_project::Project;
use vidcut_project::model::ClipId;
use vidcut_storage::Store;

fn read_raw(path: &Path) -> Result<std::result::Result<[serde_json::Value; SLOTS], String>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Ok(Default::default())),
        Err(e) => return Err(Error::internal(format!("{}: {e}", path.display()))),
    };
    Ok(parse_raw(&text))
}

fn load_global(config_dir: &Path) -> Result<Slots> {
    Ok(match read_raw(&global_path(config_dir))? {
        Ok(raw) => slots_from_raw(raw),
        Err(why) => unreadable_slots(&why),
    })
}

fn save_global(config_dir: &Path, slot: u8, reg: Option<&Register>) -> Result<Slots> {
    let idx = check_slot(slot)?;
    let path = global_path(config_dir);
    let failed = |e: &dyn std::fmt::Display| Error::internal(format!("{}: {e}", path.display()));
    let _held = vidcut_system::temp::lock(&path).map_err(|e| failed(&e))?;
    let mut raw = read_raw(&path)?.unwrap_or_default();
    raw[idx] = match reg {
        Some(r) => serde_json::to_value(r).map_err(|e| Error::internal(e.to_string()))?,
        None => serde_json::Value::Null,
    };
    let json = encode_raw(&raw)?;
    let (temp, mut file) = vidcut_system::temp::file(&path).map_err(|e| failed(&e))?;
    file.write_all(&json).map_err(|e| failed(&e))?;
    file.sync_all().map_err(|e| failed(&e))?;
    drop(file);
    temp.keep(&path).map_err(|e| failed(&e))?;
    Ok(slots_from_raw(raw))
}

fn load_slots(store: Option<&Store>, scope: RegisterScope, config_dir: &Path) -> Result<Slots> {
    match scope {
        RegisterScope::Project => {
            let store =
                store.ok_or_else(|| Error::usage("no project open for project register"))?;
            store.registers()
        }
        RegisterScope::Global => load_global(config_dir),
    }
}

pub(crate) fn load_summaries(
    store: Option<&Store>,
    config_dir: &Path,
) -> (Vec<RegisterSummary>, Vec<RegisterSummary>) {
    let or_unreadable = |r: Result<Slots>| r.unwrap_or_else(|e| unreadable_slots(&e.message));
    let proj = store.map_or_else(Slots::default, |s| or_unreadable(s.registers()));
    let glob = or_unreadable(load_global(config_dir));
    (
        summaries(RegisterScope::Project, &proj),
        summaries(RegisterScope::Global, &glob),
    )
}

fn register_entries(scope: RegisterScope, slots: &Slots) -> Vec<RegisterEntry> {
    summaries(scope, slots)
        .into_iter()
        .zip(slots.iter())
        .map(|(s, raw)| RegisterEntry {
            slot: s.slot,
            scope: s.scope,
            filled: s.filled,
            name: s.name,
            attributes: s.attributes,
            keyframes: s.keyframes,
            ripple: s.ripple,
            flags: raw.register().map(|r| r.flags.clone()).unwrap_or_default(),
            saved_at: s.saved_at,
            error: s.error,
        })
        .collect()
}

pub(crate) fn list(
    store: Option<&Store>,
    scope: Option<RegisterScope>,
    config_dir: &Path,
) -> Result<RegistersListAnswer> {
    let mut out = RegistersListAnswer::default();
    match scope {
        Some(RegisterScope::Project) => {
            let proj = load_slots(store, RegisterScope::Project, config_dir)?;
            out.project = Some(register_entries(RegisterScope::Project, &proj));
        }
        Some(RegisterScope::Global) => {
            let glob = load_slots(None, RegisterScope::Global, config_dir)?;
            out.global = Some(register_entries(RegisterScope::Global, &glob));
        }
        None => {
            if let Some(s) = store {
                let proj = s.registers()?;
                out.project = Some(register_entries(RegisterScope::Project, &proj));
            }
            let glob = load_slots(None, RegisterScope::Global, config_dir)?;
            out.global = Some(register_entries(RegisterScope::Global, &glob));
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn save(
    store: Option<&Store>,
    project: &Project,
    sheet_id: &SheetId,
    config_dir: &Path,
    slot: u8,
    scope: RegisterScope,
    clip_id: ClipId,
    name: Option<String>,
    attributes: Option<Vec<ClipAttribute>>,
    keyframes: PasteKeyTiming,
    ripple: bool,
    dry_run: bool,
) -> Result<(RegistersSaveAnswer, Option<Vec<RegisterSummary>>)> {
    check_slot(slot)?;
    let reg = vidcut_edit::registers::capture(
        project,
        sheet_id,
        clip_id,
        name,
        attributes,
        keyframes,
        ripple,
        scope,
        Some(vidcut_system::time::now_ms() as i64),
    )?;
    let updated = if dry_run {
        None
    } else {
        let slots = match scope {
            RegisterScope::Project => {
                let store =
                    store.ok_or_else(|| Error::usage("no project open for project register"))?;
                store.set_register(slot, Some(&reg))?
            }
            RegisterScope::Global => save_global(config_dir, slot, Some(&reg))?,
        };
        Some(summaries(scope, &slots))
    };
    let reply = RegistersSaveAnswer {
        slot,
        scope,
        name: reg.name,
        attributes: reg.attributes,
        keyframes: reg.keyframes,
        ripple: reg.ripple,
        saved: !dry_run,
    };
    Ok((reply, updated))
}

pub(crate) fn clear(
    store: Option<&Store>,
    config_dir: &Path,
    slot: u8,
    scope: RegisterScope,
    dry_run: bool,
) -> Result<(RegistersClearAnswer, Option<Vec<RegisterSummary>>)> {
    check_slot(slot)?;
    let updated = if dry_run {
        None
    } else {
        let slots = match scope {
            RegisterScope::Project => {
                let store =
                    store.ok_or_else(|| Error::usage("no project open for project register"))?;
                store.set_register(slot, None)?
            }
            RegisterScope::Global => save_global(config_dir, slot, None)?,
        };
        Some(summaries(scope, &slots))
    };
    Ok((
        RegistersClearAnswer {
            slot,
            scope,
            cleared: !dry_run,
        },
        updated,
    ))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paste_envelope(
    store: Option<&Store>,
    config_dir: &Path,
    (if_rev, dry_run, client): (Option<u64>, bool, Option<vidcut_commands::Client>),
    slot: u8,
    scope: RegisterScope,
    clips: OneOrMany<ClipRef>,
    attributes: Option<&[ClipAttribute]>,
    keyframes: Option<PasteKeyTiming>,
    ripple: Option<bool>,
) -> Result<(Envelope, RegistersPasteAnswer)> {
    let idx = check_slot(slot)?;
    let slots = load_slots(store, scope, config_dir)?;
    let reg = slots[idx].need(slot)?;
    let attrs = attributes
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| reg.attributes.clone());
    if attrs.is_empty() {
        return Err(Error::usage("register has no attributes selected"));
    }
    let kf = keyframes.unwrap_or(reg.keyframes);
    let rip = ripple.unwrap_or(reg.ripple);
    let next = Envelope {
        request: Request::Edit(EditCommand::ClipPasteAttributes(
            vidcut_commands::ClipPasteAttributes {
                copied: Some(reg.clips.clone()),
                fps: Some(reg.fps),
                flags: attrs
                    .contains(&ClipAttribute::Flags)
                    .then(|| reg.flags.clone()),
                keyframes: kf,
                ripple: rip,
                ..vidcut_commands::ClipPasteAttributes::new(clips, attrs.clone())
            },
        )),
        if_rev,
        dry_run,
        client,
    };
    let meta = RegistersPasteAnswer {
        slot,
        scope,
        name: reg.name.clone(),
        attributes: attrs,
        keyframes: kf,
        ripple: rip,
    };
    Ok((next, meta))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_commands::registers::Slot;
    use vidcut_project::time::Rational;

    fn plain(name: &str) -> Register {
        Register {
            name: name.into(),
            clips: Vec::new(),
            fps: Rational::new(24, 1).unwrap(),
            attributes: Vec::new(),
            keyframes: PasteKeyTiming::None,
            ripple: false,
            flags: Vec::new(),
            saved_at: None,
        }
    }

    #[test]
    fn unreadable_global_slot_stays_reported_until_replaced() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            global_path(dir.path()),
            r#"{"slots": [null, {"name": 7}, null, null, null]}"#,
        )
        .unwrap();
        assert!(matches!(
            load_global(dir.path()).unwrap()[1],
            Slot::Unreadable(_)
        ));

        let saved = save_global(dir.path(), 1, Some(&plain("A"))).unwrap();
        assert_eq!(saved[0], Slot::Filled(plain("A")));
        assert!(matches!(saved[1], Slot::Unreadable(_)));

        let cleared = save_global(dir.path(), 2, None).unwrap();
        assert_eq!(cleared[1], Slot::Empty);
        assert_eq!(
            load_global(dir.path()).unwrap()[0],
            Slot::Filled(plain("A"))
        );
    }

    #[test]
    fn invalid_global_file_reads_unreadable_and_save_replaces_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(global_path(dir.path()), "not json").unwrap();
        let loaded = load_global(dir.path()).unwrap();
        assert!(loaded.iter().all(|s| matches!(s, Slot::Unreadable(_))));

        let saved = save_global(dir.path(), 3, Some(&plain("B"))).unwrap();
        assert_eq!(saved[0], Slot::Empty);
        assert_eq!(saved[2], Slot::Filled(plain("B")));
    }
}
