use std::time::Instant;
use vidcut_project::model::{ClipId, Equalizer};

#[derive(Debug, Clone)]
pub(crate) struct Draft<E = Equalizer, K = ClipId> {
    pub(crate) owners: Vec<K>,
    pub(crate) from: E,
    pub(crate) to: E,
    pub(crate) since: Option<Instant>,
}
