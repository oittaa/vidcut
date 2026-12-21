mod leveler;
pub(crate) use crate::controls::looks;
mod noise;
mod path_settings;
mod reverb;
mod stabilize;
pub(crate) mod text_plus_text;
pub(crate) use crate::controls::title_text;
pub(crate) mod titles;
pub(crate) mod upscale;

pub(crate) mod actions;
mod controls;
mod effects;
pub(crate) mod fields;
pub(crate) mod node_panel;
mod nodes;
pub(crate) mod sections;
mod tests;
mod text_modifiers;

pub(crate) use controls::Inspector;
use controls::{KeyClick, key_buttons, link_toggle, mark};
pub(crate) use controls::{label, next_key, reset, switched_group};
pub(crate) use effects::{NodeEffectAct, node_effect_controls};
