use std::path::Path;
use vidcut_project::model::SheetId;

use serde_json::{Value, json};
use vidcut_base::{Error, Result};
use vidcut_commands::{
    ClipAttribute, ClipRef, EditCommand, Envelope, OneOrMany, PasteKeyTiming, RegisterScope,
    RegisterSummary, Request,
};
use vidcut_core::Store;
use vidcut_edit::registers::{
    Slots, check_slot, list_json, load_global, save_global, summaries, unreadable_slots,
};
use vidcut_project::Project;
use vidcut_project::model::ClipId;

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

pub(crate) fn list(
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
) -> Result<(Value, Option<Vec<RegisterSummary>>)> {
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
        Some(vidcut_project::when::now_ms() as i64),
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

pub(crate) fn clear(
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
            RegisterScope::Global => save_global(config_dir, slot, None)?,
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
) -> Result<(Envelope, Value)> {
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
