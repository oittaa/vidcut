use std::path::{Path, PathBuf};
use vidcut_commands::RegisterSummary;
use vidcut_project::model::SheetId;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ops;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{ClipAttribute, PasteKeyTiming, RegisterScope};
use vidcut_project::model::{ClipId, Project, TrackClip, TrackSlot};
use vidcut_project::time::Rational;

pub const SLOTS: usize = 5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Register {
    pub name: String,
    pub clips: Vec<TrackClip>,
    pub fps: Rational,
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

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Slot {
    #[default]
    Empty,
    Filled(Register),
    Unreadable(String),
}

pub type Slots = [Slot; SLOTS];

impl Slot {
    pub fn parse(data: &str) -> Self {
        match serde_json::from_str(data) {
            Ok(reg) => Self::Filled(reg),
            Err(e) => Self::Unreadable(e.to_string()),
        }
    }

    fn from_value(raw: &Value) -> Self {
        match raw {
            Value::Null => Self::Empty,
            v => match Register::deserialize(v) {
                Ok(reg) => Self::Filled(reg),
                Err(e) => Self::Unreadable(e.to_string()),
            },
        }
    }

    pub fn register(&self) -> Option<&Register> {
        match self {
            Self::Filled(reg) => Some(reg),
            _ => None,
        }
    }

    pub fn need(&self, slot: u8) -> Result<&Register> {
        match self {
            Self::Filled(reg) => Ok(reg),
            Self::Empty => Err(Error::not_found(format!("register {slot} is empty"))),
            Self::Unreadable(e) => Err(Error::invalid(format!(
                "register {slot} is unreadable ({e}); save or clear it to replace it"
            ))),
        }
    }
}

pub fn empty_slots() -> Slots {
    Default::default()
}

pub fn unreadable_slots(why: &str) -> Slots {
    std::array::from_fn(|_| Slot::Unreadable(why.to_string()))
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

pub fn parse_raw(text: &str) -> std::result::Result<[Value; SLOTS], String> {
    let parsed: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return Err(format!("invalid registers file ({e})")),
    };
    let Some(list) = parsed.get("slots").and_then(Value::as_array) else {
        return Err("invalid registers file (no `slots` list)".into());
    };
    Ok(std::array::from_fn(|i| {
        list.get(i).cloned().unwrap_or_default()
    }))
}

pub fn slots_from_raw(raw: [Value; SLOTS]) -> Slots {
    raw.each_ref().map(Slot::from_value)
}

pub fn encode_raw(raw: &[Value; SLOTS]) -> Result<Vec<u8>> {
    serde_json::to_vec_pretty(&json!({ "slots": raw })).map_err(|e| Error::internal(e.to_string()))
}

#[allow(clippy::too_many_arguments)]
pub fn capture(
    p: &Project,
    sheet_id: &SheetId,
    clip_id: ClipId,
    name: Option<String>,
    attributes: Option<Vec<ClipAttribute>>,
    keyframes: PasteKeyTiming,
    ripple: bool,
    scope: RegisterScope,
    saved_at: Option<i64>,
) -> Result<Register> {
    let (ti, ci) = p
        .find_clip(sheet_id, clip_id)
        .ok_or_else(|| Error::not_found(format!("no clip {clip_id}")))?;
    let mut clips = Vec::new();
    let push_one =
        |clips: &mut Vec<TrackClip>, track: TrackSlot, clip: vidcut_project::model::Timed| {
            clips.push(TrackClip {
                track,
                clip,
                automation: vidcut_project::automation::Automation::default(),
            });
        };
    push_one(
        &mut clips,
        TrackSlot::of(p.tracks(sheet_id).at(ti)),
        p.tracks(sheet_id).at(ti).clips.at(ci).cloned(),
    );
    for tied in p.tied(sheet_id, clip_id) {
        if let Some((tti, tci)) = p.find_clip(sheet_id, tied) {
            push_one(
                &mut clips,
                TrackSlot::of(p.tracks(sheet_id).at(tti)),
                p.tracks(sheet_id).at(tti).clips.at(tci).cloned(),
            );
        }
    }
    let color = p.clip_color(&clips[0].clip).map(str::to_owned);
    clips[0].clip.color = color;
    let flags = clips
        .iter()
        .find_map(|tc| p.clip_media(&tc.clip).map(|m| m.flags.clone()))
        .unwrap_or_default();
    let label = name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            p.clip_name(&clips[0].clip)
                .unwrap_or_else(|| clip_id.to_string())
        });
    let raw_clips: Vec<vidcut_project::model::Timed> =
        clips.iter().map(|tc| tc.clip.clone()).collect();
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
        let rates = vidcut_project::pace::FileClock::of(p, &tc.clip).rates;
        if let Some(pic) = tc.clip.picture.as_mut() {
            if let Some(g) = &mut pic.grade {
                g.unshared();
                if scope == RegisterScope::Global {
                    g.visit_nodes_mut(&mut |d| {
                        if let vidcut_project::model::GradeTool::Matte(m) = &mut d.tool {
                            m.media = None;
                            d.label.clear();
                        }
                    });
                }
            }
            pic.rate = rates.map(|[_, file]| file);
        }
        if tc.clip.media().is_some() {
            tc.clip.source = vidcut_project::model::ClipSource::Offline;
        }
    }
    Ok(Register {
        name: label,
        clips,
        fps: p.fps(),
        attributes: chosen,
        keyframes,
        ripple,
        flags,
        saved_at,
    })
}

pub fn summaries(scope: RegisterScope, slots: &Slots) -> Vec<RegisterSummary> {
    slots
        .iter()
        .enumerate()
        .map(|(i, slot)| {
            let blank = RegisterSummary {
                slot: (i + 1) as u8,
                scope,
                keyframes: PasteKeyTiming::Maintain,
                ..RegisterSummary::default()
            };
            match slot {
                Slot::Filled(r) => RegisterSummary {
                    filled: true,
                    name: r.name.clone(),
                    attributes: r.attributes.clone(),
                    keyframes: r.keyframes,
                    ripple: r.ripple,
                    saved_at: r.saved_at,
                    ..blank
                },
                Slot::Empty => blank,
                Slot::Unreadable(why) => RegisterSummary {
                    error: Some(why.clone()),
                    ..blank
                },
            }
        })
        .collect()
}

pub fn list_json(scope: RegisterScope, slots: &Slots) -> Value {
    let entries: Vec<Value> = summaries(scope, slots)
        .into_iter()
        .zip(slots.iter())
        .map(|(s, raw)| {
            let mut entry = json!({
                "slot": s.slot,
                "scope": s.scope,
                "filled": s.filled,
                "name": s.name,
                "attributes": s.attributes,
                "keyframes": s.keyframes,
                "ripple": s.ripple,
                "flags": raw.register().map(|r| &r.flags).unwrap_or(&Vec::new()),
                "saved_at": s.saved_at,
            });
            if let Some(why) = &s.error {
                entry["error"] = json!(why);
            }
            entry
        })
        .collect();
    Value::Array(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_slot_validates_bounds() {
        assert!(check_slot(0).is_err());
        assert!(check_slot(6).is_err());
        assert_eq!(check_slot(1).unwrap(), 0);
        assert_eq!(check_slot(5).unwrap(), 4);
    }

    #[test]
    fn summary_reports_unreadable_slot_as_unfilled_with_error() {
        let mut slots = empty_slots();
        slots[0] = Slot::Unreadable("bad".into());
        let s = &summaries(RegisterScope::Global, &slots)[0];
        assert!(!s.filled);
        assert_eq!(s.error.as_deref(), Some("bad"));
        assert_eq!(
            list_json(RegisterScope::Global, &slots)[0]["error"],
            json!("bad")
        );
    }
}
