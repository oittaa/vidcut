use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{ClipAttribute, PasteKeyTiming, RegisterScope, RegisterSummary};
use vidcut_base::error::{Error, Result};
use vidcut_project::model::TrackClip;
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
    }
}
