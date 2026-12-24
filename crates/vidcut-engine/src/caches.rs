use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use vidcut_base::lru::Lru;
use vidcut_interop::bundle::CheckedCache;
use vidcut_project::analysis::BusLoudness;
use vidcut_project::auto_color::AutoResult;
use vidcut_project::export::Copied;
use vidcut_project::transcript::Speech;
use vidcut_project::voices::Signature;

pub(crate) const HEARD_KEPT: usize = 8;
pub(crate) const LOUD_KEPT: usize = 4096;
pub(crate) const BALANCES_KEPT: usize = 16;
pub(crate) const PICKS_KEPT: usize = 64;
pub(crate) const VOICE_SIGS_KEPT: usize = 32;
pub(crate) const MADE_KEPT: usize = 256;

pub(crate) type PickKey = (String, Vec<[u64; 2]>);
pub(crate) type VoiceSigs = BTreeMap<u32, Signature>;

#[derive(Debug, Default)]
pub struct EngineCaches {
    pub(crate) heard: Mutex<Lru<String, Arc<Speech>, HEARD_KEPT>>,
    pub(crate) loud: Mutex<Lru<String, Vec<BusLoudness>, LOUD_KEPT>>,
    pub(crate) balances: Mutex<Lru<(bool, String), AutoResult, BALANCES_KEPT>>,
    pub(crate) picks: Mutex<Lru<PickKey, Vec<[f64; 3]>, PICKS_KEPT>>,
    pub(crate) voice_sigs: Mutex<Lru<String, VoiceSigs, VOICE_SIGS_KEPT>>,
    pub(crate) made_with: Mutex<Lru<PathBuf, (String, Copied), MADE_KEPT>>,
    pub(crate) bundles: CheckedCache,
    pub(crate) render: vidcut_render::Caches,
}
