use std::io::Write;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::model::{Project, TrackClip};
use crate::ops;
use crate::request::{ClipAttribute, PasteKeyTiming};

pub const SLOTS: usize = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RegisterScope {
    #[default]
    Project,
    Global,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Register {
    pub name: String,
    pub clips: Vec<TrackClip>,
    pub attributes: Vec<ClipAttribute>,
    #[serde(default)]
    pub keyframes: PasteKeyTiming,
    #[serde(default)]
    pub ripple: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterSummary {
    pub slot: u8,
    pub scope: RegisterScope,
    pub filled: bool,
    pub name: String,
    pub attributes: Vec<ClipAttribute>,
    pub keyframes: PasteKeyTiming,
    pub ripple: bool,
    pub saved_at: Option<i64>,
}

#[derive(Default, Serialize, Deserialize)]
struct StoredGlobals {
    slots: [Option<Register>; SLOTS],
}

pub fn empty_slots() -> [Option<Register>; SLOTS] {
    [None, None, None, None, None]
}

pub fn check_slot(slot: u8) -> Result<usize> {
    if !(1..=SLOTS as u8).contains(&slot) {
        return Err(Error::usage(format!(
            "register slot {slot} must be between 1 and {SLOTS}"
        )));
    }
    Ok(usize::from(slot - 1))
}

pub fn global_path(config_dir: &Path) -> PathBuf {
    config_dir.join("registers.json")
}

pub fn load_global(config_dir: &Path) -> Result<[Option<Register>; SLOTS]> {
    let path = global_path(config_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty_slots()),
        Err(e) => return Err(Error::internal(format!("{}: {e}", path.display()))),
    };
    let parsed: StoredGlobals = serde_json::from_str(&text)
        .map_err(|e| Error::invalid(format!("{}: invalid registers ({e})", path.display())))?;
    Ok(parsed.slots)
}

pub fn save_global(
    config_dir: &Path,
    slot: u8,
    reg: Option<&Register>,
) -> Result<[Option<Register>; SLOTS]> {
    let idx = check_slot(slot)?;
    let mut slots = load_global(config_dir)?;
    slots[idx] = reg.cloned();
    let path = global_path(config_dir);
    let parent = path.parent().unwrap_or(config_dir);
    std::fs::create_dir_all(parent)
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    let stored = StoredGlobals {
        slots: slots.clone(),
    };
    let json = serde_json::to_vec_pretty(&stored).map_err(|e| Error::internal(e.to_string()))?;
    let (temp, mut file) = crate::temp::file(&path)
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    file.write_all(&json)
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    file.sync_all()
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    drop(file);
    temp.keep(&path)
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    Ok(slots)
}

#[allow(clippy::too_many_arguments)]
pub fn capture(
    p: &Project,
    clip_id: &str,
    name: Option<String>,
    attributes: Option<Vec<ClipAttribute>>,
    keyframes: PasteKeyTiming,
    ripple: bool,
    scope: RegisterScope,
    saved_at: Option<i64>,
) -> Result<Register> {
    let (ti, ci) = p
        .find_clip(clip_id)
        .ok_or_else(|| Error::not_found(format!("no clip {clip_id}")))?;
    let mut clips = Vec::new();
    let push_one = |clips: &mut Vec<TrackClip>, track: String, clip: crate::model::Clip| {
        clips.push(TrackClip {
            track,
            clip,
            automation: crate::automation::Automation::default(),
        });
    };
    push_one(
        &mut clips,
        p.tracks[ti].id.clone(),
        p.tracks[ti].clips[ci].clone(),
    );
    for tied in p.tied(clip_id) {
        if let Some((tti, tci)) = p.find_clip(&tied) {
            push_one(
                &mut clips,
                p.tracks[tti].id.clone(),
                p.tracks[tti].clips[tci].clone(),
            );
        }
    }
    let color = p.clip_color(&clips[0].clip).map(str::to_owned);
    clips[0].clip.color = color;
    let flags = clips
        .iter()
        .find_map(|tc| p.media(&tc.clip.media).map(|m| m.flags.clone()))
        .unwrap_or_default();
    let label = name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            p.clip_name(&clips[0].clip)
                .unwrap_or_else(|| clip_id.to_string())
        });
    let raw_clips: Vec<crate::model::Clip> = clips.iter().map(|tc| tc.clip.clone()).collect();
    let chosen = match attributes {
        Some(list) => list,
        None => {
            let mut list = ops::attributes::picked_at_open(p, &raw_clips);
            if raw_clips
                .first()
                .is_some_and(|c| c.takes_speed() && c.constant_speed() != Some(1.0))
                && !list.contains(&ClipAttribute::Speed)
            {
                list.push(ClipAttribute::Speed);
            }
            list
        }
    };
    if chosen.is_empty() {
        return Err(Error::usage("no attributes selected to save in register"));
    }
    if chosen.iter().any(|a| {
        matches!(
            a,
            ClipAttribute::VoiceIsolation | ClipAttribute::DialogueLeveler
        )
    }) {
        return Err(Error::usage(
            "voice_isolation and dialogue_leveler go only to clip.remove_attributes",
        ));
    }
    for tc in &mut clips {
        let raw_open = tc.clip.content_at(tc.clip.start);
        let file_open = crate::render::FileClock::of(p, &tc.clip).frame(raw_open);
        let plain_open = crate::render::FileClock::plain(&tc.clip).frame(raw_open);
        if let Some(pic) = tc.clip.picture.as_mut() {
            if let Some(g) = &mut pic.grade {
                g.unshared();
                if scope == RegisterScope::Global {
                    g.visit_nodes_mut(&mut |d| {
                        if let crate::model::GradeTool::Matte(m) = &mut d.tool {
                            m.media.clear();
                            d.label.clear();
                        }
                    });
                }
            }
            if let Some(c) = &mut pic.composition {
                c.start += plain_open - file_open;
            }
        }
        tc.clip.media.clear();
    }
    Ok(Register {
        name: label,
        clips,
        attributes: chosen,
        keyframes,
        ripple,
        flags,
        saved_at,
    })
}

pub fn summaries(scope: RegisterScope, slots: &[Option<Register>; SLOTS]) -> Vec<RegisterSummary> {
    slots
        .iter()
        .enumerate()
        .map(|(i, slot)| match slot {
            Some(r) => RegisterSummary {
                slot: (i + 1) as u8,
                scope,
                filled: true,
                name: r.name.clone(),
                attributes: r.attributes.clone(),
                keyframes: r.keyframes,
                ripple: r.ripple,
                saved_at: r.saved_at,
            },
            None => RegisterSummary {
                slot: (i + 1) as u8,
                scope,
                filled: false,
                name: String::new(),
                attributes: Vec::new(),
                keyframes: PasteKeyTiming::Maintain,
                ripple: false,
                saved_at: None,
            },
        })
        .collect()
}

pub fn list_json(scope: RegisterScope, slots: &[Option<Register>; SLOTS]) -> Value {
    let entries: Vec<Value> = summaries(scope, slots)
        .into_iter()
        .zip(slots.iter())
        .map(|(s, raw)| {
            json!({
                "slot": s.slot,
                "scope": s.scope,
                "filled": s.filled,
                "name": s.name,
                "attributes": s.attributes,
                "keyframes": s.keyframes,
                "ripple": s.ripple,
                "flags": raw.as_ref().map(|r| &r.flags).unwrap_or(&Vec::new()),
                "saved_at": s.saved_at,
            })
        })
        .collect();
    Value::Array(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Fixture;

    #[test]
    fn check_slot_validates_bounds() {
        assert!(check_slot(0).is_err());
        assert!(check_slot(6).is_err());
        assert_eq!(check_slot(1).unwrap(), 0);
        assert_eq!(check_slot(5).unwrap(), 4);
    }

    #[test]
    fn capture_bakes_media_color_and_flags_and_roundtrips_global() {
        let mut f = Fixture::new(&[(5.0, true)]);
        let a = f.append("m1", 0, 50);
        f.ok(json!({
            "method": "media.set",
            "params": { "media": "m1", "color": "teal" }
        }));
        f.ok(json!({
            "method": "media.flags.add",
            "params": { "media": ["m1"], "color": "blue" }
        }));
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [a], "param": "opacity", "at": "0f", "value": 0.6 }
        }));
        let p = f.editor.project();
        let reg = capture(
            p,
            &a,
            Some("Grade Look".into()),
            Some(vec![
                ClipAttribute::Opacity,
                ClipAttribute::ClipColor,
                ClipAttribute::Flags,
            ]),
            PasteKeyTiming::None,
            false,
            RegisterScope::Global,
            Some(1234),
        )
        .unwrap();
        assert_eq!(reg.name, "Grade Look");
        assert_eq!(reg.clips[0].clip.color.as_deref(), Some("teal"));
        assert!(reg.clips[0].clip.media.is_empty());
        assert_eq!(reg.flags, vec!["blue"]);
        assert_eq!(reg.keyframes, PasteKeyTiming::None);

        let dir = tempfile::tempdir().unwrap();
        let saved = save_global(dir.path(), 2, Some(&reg)).unwrap();
        assert_eq!(saved[1].as_ref().unwrap().name, "Grade Look");
        let reloaded = load_global(dir.path()).unwrap();
        assert_eq!(reloaded[1].as_ref(), Some(&reg));
        let cleared = save_global(dir.path(), 2, None).unwrap();
        assert!(cleared[1].is_none());
    }

    #[test]
    fn capture_includes_speed_when_retimed_and_rejects_remove_only_attributes() {
        let mut f = Fixture::new(&[(8.0, false), (5.0, false)]);
        let a = f.append("m1", 0, 50);
        let b = f.append("m2", 0, 50);
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [b], "param": "opacity", "at": "0f", "value": 0.5 }
        }));
        let normal = capture(
            f.editor.project(),
            &b,
            None,
            None,
            PasteKeyTiming::Maintain,
            false,
            RegisterScope::Project,
            Some(1),
        )
        .unwrap();
        assert!(!normal.attributes.contains(&ClipAttribute::Speed));

        f.ok(json!({
            "method": "speed.set",
            "params": { "clips": [a], "at": "0f", "speed": 2.0, "ripple": false }
        }));
        let retimed = capture(
            f.editor.project(),
            &a,
            None,
            None,
            PasteKeyTiming::Maintain,
            true,
            RegisterScope::Project,
            Some(2),
        )
        .unwrap();
        assert!(retimed.attributes.contains(&ClipAttribute::Speed));

        for bad in [
            ClipAttribute::VoiceIsolation,
            ClipAttribute::DialogueLeveler,
        ] {
            let err = capture(
                f.editor.project(),
                &b,
                None,
                Some(vec![bad]),
                PasteKeyTiming::Maintain,
                false,
                RegisterScope::Global,
                Some(3),
            )
            .unwrap_err();
            assert_eq!(err.code, crate::error::ErrorCode::Usage);
        }
    }
}
