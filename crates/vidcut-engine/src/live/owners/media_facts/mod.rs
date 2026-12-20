mod missing;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, PoisonError};

use vidcut_base::lru::Lru;
use vidcut_plan::render::ducking::{Measured, Unmeasured};
use vidcut_project::fingerprint;
use vidcut_project::model::{Media, MediaId};
use vidcut_project::waveform::Waveform;

use crate::env::MeasureKey;
use crate::live::timeline::DuckKept;
use crate::live::{DuckHeardUpdate, MASK_FAILS_KEPT, Msg, apply_duck_heard};

pub(in crate::live) struct MediaFactsSnapshot {
    pub(in crate::live) thumbs: Arc<HashSet<MediaId>>,
    pub(in crate::live) missing: Arc<HashSet<MediaId>>,
    pub(in crate::live) transcribed: Arc<HashSet<MediaId>>,
    pub(in crate::live) lost_proxies: Arc<HashMap<MediaId, PathBuf>>,
    pub(in crate::live) proxy_dir: Arc<Path>,
    pub(in crate::live) still_dir: Arc<Path>,
    pub(in crate::live) waveforms: Arc<HashMap<MediaId, Arc<Waveform>>>,
}

pub(in crate::live) struct MissingUpdate {
    pub(in crate::live) font_changed: bool,
    pub(in crate::live) proxies_changed: bool,
    pub(in crate::live) lost: Vec<MediaId>,
}

pub(in crate::live) struct MediaFactsOwner {
    thumbs: Arc<HashSet<MediaId>>,
    thumbs_wanted: HashMap<MediaId, String>,
    waveforms: Arc<HashMap<MediaId, Arc<Waveform>>>,
    waveforms_wanted: HashMap<MediaId, String>,
    missing: Arc<HashSet<MediaId>>,
    lost_proxies: Arc<HashMap<MediaId, PathBuf>>,
    missing_watch: Option<missing::MissingWatch>,
    proxy_dir: Arc<Path>,
    still_dir: Arc<Path>,
    transcribed: Arc<HashSet<MediaId>>,
    duck_measuring: HashSet<Unmeasured>,
    duck_failed: HashSet<Unmeasured>,
    duck_kept: DuckKept,
    masks_making: bool,
    masks_failed: Lru<String, (), MASK_FAILS_KEPT>,
    caches: Arc<crate::caches::EngineCaches>,
}

impl MediaFactsOwner {
    pub(in crate::live) fn new(tx: Sender<Msg>, caches: Arc<crate::caches::EngineCaches>) -> Self {
        Self {
            thumbs: Arc::new(HashSet::new()),
            thumbs_wanted: HashMap::new(),
            waveforms: Arc::new(HashMap::new()),
            waveforms_wanted: HashMap::new(),
            missing: Arc::new(HashSet::new()),
            lost_proxies: Arc::new(HashMap::new()),
            missing_watch: Some(missing::MissingWatch::start(tx)),
            proxy_dir: Arc::from(Path::new("")),
            still_dir: Arc::from(Path::new("")),
            transcribed: Arc::new(HashSet::new()),
            duck_measuring: HashSet::new(),
            duck_failed: HashSet::new(),
            duck_kept: Default::default(),
            masks_making: false,
            masks_failed: Lru::new(),
            caches,
        }
    }

    pub(in crate::live) fn headless() -> Self {
        Self {
            thumbs: Arc::new(HashSet::new()),
            thumbs_wanted: HashMap::new(),
            waveforms: Arc::new(HashMap::new()),
            waveforms_wanted: HashMap::new(),
            missing: Arc::new(HashSet::new()),
            lost_proxies: Arc::new(HashMap::new()),
            missing_watch: None,
            proxy_dir: Arc::from(Path::new("")),
            still_dir: Arc::from(Path::new("")),
            transcribed: Arc::new(HashSet::new()),
            duck_measuring: HashSet::new(),
            duck_failed: HashSet::new(),
            duck_kept: Default::default(),
            masks_making: false,
            masks_failed: Lru::new(),
            caches: Arc::default(),
        }
    }

    pub(in crate::live) fn caches(&self) -> Arc<crate::caches::EngineCaches> {
        self.caches.clone()
    }

    pub(in crate::live) fn reset_for_project(&mut self) {
        self.clear_thumbs();
        self.waveforms = Arc::new(HashMap::new());
        self.waveforms_wanted.clear();
        self.duck_kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.duck_failed.clear();
    }

    pub(in crate::live) fn clear_thumbs(&mut self) {
        self.thumbs = Arc::new(HashSet::new());
        self.thumbs_wanted.clear();
    }

    pub(in crate::live) fn clear_watch(&self) {
        if let Some(watch) = &self.missing_watch {
            watch.watch(Vec::new(), Vec::new());
        }
    }

    pub(in crate::live) fn watch_files(
        &self,
        media: Vec<(MediaId, PathBuf)>,
        proxies: Vec<(MediaId, PathBuf)>,
    ) {
        if let Some(watch) = &self.missing_watch {
            watch.watch(media, proxies);
        }
    }

    pub(in crate::live) fn look_again(&self) {
        if let Some(watch) = &self.missing_watch {
            watch.look_again();
        }
    }

    pub(in crate::live) fn set_still_dir(&mut self, dir: PathBuf) {
        self.still_dir = Arc::from(dir);
    }

    pub(in crate::live) fn proxy_dir(&self) -> Arc<Path> {
        self.proxy_dir.clone()
    }

    pub(in crate::live) fn proxy_dir_path(&self) -> &Path {
        &self.proxy_dir
    }

    pub(in crate::live) fn set_proxy_dir(&mut self, dir: PathBuf) -> bool {
        let changed = *self.proxy_dir != *dir;
        self.proxy_dir = Arc::from(dir);
        changed
    }

    pub(in crate::live) fn is_proxy_lost(&self, id: &MediaId) -> bool {
        self.lost_proxies.contains_key(id)
    }

    pub(in crate::live) fn apply_missing(
        &mut self,
        media: HashSet<MediaId>,
        proxies: HashMap<MediaId, PathBuf>,
        fonts: &[MediaId],
    ) -> MissingUpdate {
        let font_changed = fonts
            .iter()
            .any(|id| self.missing.contains(id) != media.contains(id));
        let lost: Vec<MediaId> = proxies
            .iter()
            .filter(|(id, path)| self.lost_proxies.get(*id) != Some(*path))
            .map(|(id, _)| *id)
            .collect();
        let proxies_changed = *self.lost_proxies != proxies;
        self.missing = Arc::new(media);
        self.lost_proxies = Arc::new(proxies);
        MissingUpdate {
            font_changed,
            proxies_changed,
            lost,
        }
    }

    pub(in crate::live) fn set_transcribed(&mut self, now: HashSet<MediaId>, force: bool) -> bool {
        if force || *self.transcribed != now {
            self.transcribed = Arc::new(now);
            return true;
        }
        false
    }

    pub(in crate::live) fn forget_removed(&mut self, media: &[Media]) {
        let ids: HashSet<MediaId> = media.iter().map(|m| m.id).collect();
        let stays = |id: &MediaId| ids.contains(id);
        if !self.thumbs.iter().all(stays) {
            Arc::make_mut(&mut self.thumbs).retain(stays);
        }
        self.thumbs_wanted.retain(|id, _| stays(id));
        if !self.waveforms.keys().all(stays) {
            Arc::make_mut(&mut self.waveforms).retain(|id, _| stays(id));
        }
        self.waveforms_wanted.retain(|id, _| stays(id));
        self.duck_failed.retain(|u| stays(&u.media));
        let mut duck_kept = self
            .duck_kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !duck_kept.is_empty() {
            let origins: HashSet<_> = media.iter().map(fingerprint::media_origin).collect();
            let stale: Vec<_> = duck_kept
                .iter()
                .filter(|((_, origin), _)| !origins.contains(origin))
                .map(|(k, _)| k.clone())
                .collect();
            for k in stale {
                duck_kept.remove(&k);
            }
        }
    }

    pub(in crate::live) fn want_thumbs(&mut self, id: MediaId, wanted: String) -> bool {
        if self.thumbs_wanted.get(&id) == Some(&wanted) {
            return false;
        }
        self.thumbs_wanted.insert(id, wanted);
        if self.thumbs.contains(&id) {
            Arc::make_mut(&mut self.thumbs).remove(&id);
        }
        true
    }

    pub(in crate::live) fn thumb_wanted(&self, media: MediaId, wanted: &str) -> bool {
        self.thumbs_wanted.get(&media).map(String::as_str) == Some(wanted)
    }

    pub(in crate::live) fn clear_thumb_wanted(&mut self, media: MediaId, wanted: &str) -> bool {
        if self.thumb_wanted(media, wanted) {
            self.thumbs_wanted.remove(&media);
            return true;
        }
        false
    }

    pub(in crate::live) fn record_thumb(&mut self, media: MediaId) {
        Arc::make_mut(&mut self.thumbs).insert(media);
    }

    pub(in crate::live) fn want_waveform(&mut self, id: MediaId, wanted: String) -> bool {
        if self.waveforms_wanted.get(&id) == Some(&wanted) {
            return false;
        }
        self.waveforms_wanted.insert(id, wanted);
        if self.waveforms.contains_key(&id) {
            let mut map = (*self.waveforms).clone();
            map.remove(&id);
            self.waveforms = Arc::new(map);
        }
        true
    }

    pub(in crate::live) fn waveform_wanted(&self, media: MediaId, wanted: &str) -> bool {
        self.waveforms_wanted.get(&media).map(String::as_str) == Some(wanted)
    }

    pub(in crate::live) fn clear_waveform_wanted(&mut self, media: MediaId, wanted: &str) -> bool {
        if self.waveform_wanted(media, wanted) {
            self.waveforms_wanted.remove(&media);
            return true;
        }
        false
    }

    pub(in crate::live) fn record_waveform(&mut self, media: MediaId, waveform: Waveform) {
        let mut map = (*self.waveforms).clone();
        map.insert(media, Arc::new(waveform));
        self.waveforms = Arc::new(map);
    }

    pub(in crate::live) fn duck_kept(&self) -> DuckKept {
        self.duck_kept.clone()
    }

    pub(in crate::live) fn clear_duck_failed(&mut self) {
        self.duck_failed.clear();
    }

    pub(in crate::live) fn unmeasured_duck(&self, missing: Vec<Unmeasured>) -> Vec<Unmeasured> {
        missing
            .into_iter()
            .filter(|m| !self.duck_measuring.contains(m) && !self.duck_failed.contains(m))
            .filter(|m| !self.missing.contains(&m.media))
            .collect()
    }

    pub(in crate::live) fn mark_duck_measuring(&mut self, missing: &[Unmeasured]) {
        self.duck_measuring.extend(missing.iter().cloned());
    }

    pub(in crate::live) fn clear_duck_measuring(&mut self) {
        self.duck_measuring.clear();
    }

    pub(in crate::live) fn apply_duck_heard(
        &mut self,
        measured: Vec<Unmeasured>,
        kept: Vec<(MeasureKey, Measured)>,
        failed: Option<String>,
        failed_ids: Vec<Unmeasured>,
    ) -> DuckHeardUpdate {
        apply_duck_heard(
            &mut self.duck_measuring,
            &mut self.duck_failed,
            &mut self
                .duck_kept
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            measured,
            kept,
            failed,
            failed_ids,
        )
    }

    pub(in crate::live) fn masks_making(&self) -> bool {
        self.masks_making
    }

    pub(in crate::live) fn set_masks_making(&mut self, making: bool) {
        self.masks_making = making;
    }

    pub(in crate::live) fn mask_failed(&self, key: &str) -> bool {
        self.masks_failed.contains(key)
    }

    pub(in crate::live) fn finish_masks(&mut self, failed: Vec<String>) {
        self.masks_making = false;
        for name in failed {
            self.masks_failed.insert(name, ());
        }
    }

    pub(in crate::live) fn clear_masks_failed(&mut self) -> bool {
        if self.masks_failed.is_empty() {
            return false;
        }
        self.masks_failed.clear();
        true
    }

    pub(in crate::live) fn snapshot_part(&self) -> MediaFactsSnapshot {
        MediaFactsSnapshot {
            thumbs: self.thumbs.clone(),
            missing: self.missing.clone(),
            transcribed: self.transcribed.clone(),
            lost_proxies: self.lost_proxies.clone(),
            proxy_dir: self.proxy_dir.clone(),
            still_dir: self.still_dir.clone(),
            waveforms: self.waveforms.clone(),
        }
    }
}
