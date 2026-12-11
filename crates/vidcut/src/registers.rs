use std::path::Path;
use std::sync::{LazyLock, Mutex};

use serde_json::{Value, json};
use vidcut_core::registers::{
    Register, RegisterScope, RegisterSummary, SLOTS, check_slot, empty_slots, list_json,
    load_global, save_global, summaries,
};
use vidcut_core::request::{ClipAttribute, ClipRef, OneOrMany, PasteKeyTiming};
use vidcut_core::{Envelope, Error, Project, Request, Result, Store};

static GLOBAL_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

pub fn load_slots(
    store: Option<&Store>,
    scope: RegisterScope,
    config_dir: &Path,
) -> Result<[Option<Register>; SLOTS]> {
    match scope {
        RegisterScope::Project => {
            let store =
                store.ok_or_else(|| Error::usage("no project open for project register"))?;
            store.registers()
        }
        RegisterScope::Global => {
            let _guard = GLOBAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            load_global(config_dir)
        }
    }
}

pub fn load_summaries(
    store: Option<&Store>,
    config_dir: &Path,
) -> (Vec<RegisterSummary>, Vec<RegisterSummary>) {
    let proj = store
        .and_then(|s| s.registers().ok())
        .unwrap_or_else(empty_slots);
    let glob = {
        let _guard = GLOBAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        load_global(config_dir).unwrap_or_else(|_| empty_slots())
    };
    (
        summaries(RegisterScope::Project, &proj),
        summaries(RegisterScope::Global, &glob),
    )
}

pub fn list(
    store: Option<&Store>,
    scope: Option<RegisterScope>,
    config_dir: &Path,
) -> Result<Value> {
    let mut out = serde_json::Map::new();
    match scope {
        Some(RegisterScope::Project) => {
            let proj = load_slots(store, RegisterScope::Project, config_dir)?;
            out.insert("project".into(), list_json(RegisterScope::Project, &proj));
        }
        Some(RegisterScope::Global) => {
            let glob = load_slots(None, RegisterScope::Global, config_dir)?;
            out.insert("global".into(), list_json(RegisterScope::Global, &glob));
        }
        None => {
            if let Some(s) = store {
                let proj = s.registers()?;
                out.insert("project".into(), list_json(RegisterScope::Project, &proj));
            }
            let glob = load_slots(None, RegisterScope::Global, config_dir)?;
            out.insert("global".into(), list_json(RegisterScope::Global, &glob));
        }
    }
    Ok(Value::Object(out))
}

#[allow(clippy::too_many_arguments)]
pub fn save(
    store: Option<&Store>,
    project: &Project,
    config_dir: &Path,
    slot: u8,
    scope: RegisterScope,
    clip_id: &str,
    name: Option<String>,
    attributes: Option<Vec<ClipAttribute>>,
    keyframes: PasteKeyTiming,
    ripple: bool,
    dry_run: bool,
) -> Result<(Value, Option<Vec<RegisterSummary>>)> {
    check_slot(slot)?;
    let reg = vidcut_core::registers::capture(
        project,
        clip_id,
        name,
        attributes,
        keyframes,
        ripple,
        scope,
        Some(crate::when::now_ms() as i64),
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
            RegisterScope::Global => {
                let _guard = GLOBAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                save_global(config_dir, slot, Some(&reg))?
            }
        };
        Some(summaries(scope, &slots))
    };
    let reply = json!({
        "slot": slot,
        "scope": scope,
        "name": reg.name,
        "attributes": reg.attributes,
        "keyframes": reg.keyframes,
        "ripple": reg.ripple,
        "saved": !dry_run,
    });
    Ok((reply, updated))
}

pub fn clear(
    store: Option<&Store>,
    config_dir: &Path,
    slot: u8,
    scope: RegisterScope,
    dry_run: bool,
) -> Result<(Value, Option<Vec<RegisterSummary>>)> {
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
            RegisterScope::Global => {
                let _guard = GLOBAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                save_global(config_dir, slot, None)?
            }
        };
        Some(summaries(scope, &slots))
    };
    Ok((
        json!({
            "slot": slot,
            "scope": scope,
            "cleared": !dry_run,
        }),
        updated,
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn paste_envelope(
    store: Option<&Store>,
    config_dir: &Path,
    (if_rev, dry_run, client): (Option<u64>, bool, Option<vidcut_core::request::Client>),
    slot: u8,
    scope: RegisterScope,
    clips: OneOrMany<ClipRef>,
    attributes: Option<&[ClipAttribute]>,
    keyframes: Option<PasteKeyTiming>,
    ripple: Option<bool>,
) -> Result<(Envelope, Value)> {
    let idx = check_slot(slot)?;
    let slots = load_slots(store, scope, config_dir)?;
    let reg = slots[idx]
        .as_ref()
        .ok_or_else(|| Error::not_found(format!("register {slot} is empty")))?;
    let attrs = attributes
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| reg.attributes.clone());
    if attrs.is_empty() {
        return Err(Error::usage("register has no attributes selected"));
    }
    let kf = keyframes.unwrap_or(reg.keyframes);
    let rip = ripple.unwrap_or(reg.ripple);
    let next = Envelope {
        request: Request::ClipPasteAttributes {
            clips,
            from: None,
            copied: Some(reg.clips.clone()),
            flags: attrs
                .contains(&ClipAttribute::Flags)
                .then(|| reg.flags.clone()),
            attributes: attrs.clone(),
            keyframes: kf,
            ripple: rip,
        },
        if_rev,
        dry_run,
        client,
    };
    let meta = json!({
        "slot": slot,
        "scope": scope,
        "name": reg.name,
        "attributes": attrs,
        "keyframes": kf,
        "ripple": rip,
    });
    Ok((next, meta))
}
