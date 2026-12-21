use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use vidcut_plan::render::RenderPlan;
use vidcut_plan::render_cache::{FILE, Index, Key, name_of};
use vidcut_project::render_cache::{CacheCodec, MadeRecord};

use crate::proxy::{Failed, Origins, ProxyEncoder, encode_plan};
use vidcut_media::decode::Input;
use vidcut_media::error::{Error, Result};
use vidcut_media::ffmpeg;

pub type ListedMeta = (Vec<(String, Vec<Key>)>, Vec<Key>);

pub trait RenderTarget {
    fn dest(&self) -> &Path;
    fn part(&self) -> &Path;
    fn commit(self: Box<Self>, keys: &[Key], made: &MadeRecord) -> std::result::Result<(), String>;
}

pub trait VideoMetaStore: Send + Sync {
    fn prepare_video(
        &self,
        dir: &Path,
        file_name: &str,
    ) -> std::result::Result<Box<dyn RenderTarget>, String>;
    fn list(&self, dir: &Path, names: &[String]) -> std::result::Result<ListedMeta, String>;
    fn remove_video(&self, name: &str);
    fn add_drop(&self, dir: &Path, mark: Key);
    fn clear_dir(&self, dir: &Path, names: &[String]);
    fn touch_video(&self, file: &Path);
    fn scan_videos(&self, dir: &Path) -> Vec<(PathBuf, String)>;
    fn remove_video_file(&self, file: &Path);
    fn clear_dir_files(&self, dir: &Path) -> Vec<String>;
    fn file_bytes(&self, file: &Path) -> Option<u64>;
}

static META_STORE: OnceLock<&'static dyn VideoMetaStore> = OnceLock::new();

pub fn set_meta_store(store: &'static dyn VideoMetaStore) {
    let _ = META_STORE.set(store);
}

fn file_name(file: &Path) -> Option<&str> {
    file.file_name().and_then(|s| s.to_str())
}

pub fn scan(dir: &Path) -> Index {
    let Some(store) = META_STORE.get().copied() else {
        return Index::meta_failed(dir);
    };
    let disk = store.scan_videos(dir);
    let names: Vec<String> = disk.iter().map(|(_, n)| n.clone()).collect();
    let Ok((videos, drops)) = store.list(dir, &names) else {
        return Index::meta_failed(dir);
    };
    Index::from_listed(dir, disk, videos, drops)
}

pub fn read(dir: &Path) -> Index {
    scan(dir)
}

pub fn remove(index: &mut Index, file: &Path) {
    index.forget(file);
    if let Some(s) = META_STORE.get() {
        s.remove_video_file(file);
        if let Some(name) = file_name(file) {
            s.remove_video(name);
        }
    }
}

pub fn clear(index: &mut Index) {
    let files = index.file_paths();
    for f in files {
        remove(index, &f);
    }
    let mut cleared_names = Vec::new();
    for f in index.take_orphans() {
        if let Some(s) = META_STORE.get() {
            s.remove_video_file(&f);
        }
        if let Some(name) = file_name(&f) {
            cleared_names.push(name.to_string());
        }
    }
    if let (Some(s), Some(dir)) = (META_STORE.get(), index.folder()) {
        cleared_names.extend(s.clear_dir_files(dir));
    }
    index.clear_marks();
    if let (Some(s), Some(dir)) = (META_STORE.get(), index.folder()) {
        s.clear_dir(dir, &cleared_names);
    }
}

pub fn keep_only(index: &mut Index, keep: &HashSet<Key>) -> usize {
    let unused = index.take_unused(keep);
    for f in &unused {
        if let Some(s) = META_STORE.get() {
            s.remove_video_file(f);
            if let Some(name) = file_name(f) {
                s.remove_video(name);
            }
        }
    }
    let orphans = index.take_orphans();
    let orphan_count = orphans.len();
    for f in orphans {
        if let Some(s) = META_STORE.get() {
            s.remove_video_file(&f);
        }
    }
    unused.len() + orphan_count
}

pub fn drop_with(index: &mut Index, gone: &HashSet<Key>) -> usize {
    let hit = index.take_with(gone);
    for f in &hit {
        if let Some(s) = META_STORE.get() {
            s.remove_video_file(f);
            if let Some(name) = file_name(f) {
                s.remove_video(name);
            }
        }
    }
    hit.len()
}

pub fn flush_drops(index: &mut Index) {
    let pending = index.take_pending_marks();
    if let (Some(s), Some(dir)) = (META_STORE.get(), index.folder()) {
        for mark in pending {
            s.add_drop(dir, mark);
        }
    }
}

pub fn touch_video(file: &Path) {
    if let Some(s) = META_STORE.get() {
        s.touch_video(file);
    }
}

pub fn bytes(index: &Index) -> u64 {
    let Some(s) = META_STORE.get() else {
        return 0;
    };
    index
        .file_paths()
        .iter()
        .filter_map(|f| s.file_bytes(f))
        .sum()
}

const LONG_GOP: [&str; 8] = [
    "h264",
    "hevc",
    "av1",
    "vp9",
    "vp8",
    "mpeg2video",
    "mpeg4",
    "jpeg2000",
];

pub fn slow(gpu: Option<&vidcut_media::hw::GpuDecoder>, path: &Path, codec: &str) -> bool {
    slow_cached(gpu, path, codec, &vidcut_render::Caches::default())
}

pub fn slow_cached(
    gpu: Option<&vidcut_media::hw::GpuDecoder>,
    path: &Path,
    codec: &str,
    caches: &vidcut_render::Caches,
) -> bool {
    let Some(gpu) = gpu else {
        return false;
    };
    if !LONG_GOP.contains(&codec) {
        return false;
    }
    vidcut_media::init();
    let Some(id) = ffmpeg::codec::decoder::find_by_name(codec).map(|c| c.id()) else {
        return false;
    };
    let input = Input::file(path);
    !vidcut_media::decode::gpu_takes(id, gpu, || caches.h264_open_gop(&input))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub path: PathBuf,
    pub frames: u64,
    pub encoder: String,
}

pub trait KeptPictures {
    fn fits(&self, job: &RenderPlan, layer: Option<usize>) -> bool;
    fn at(
        &self,
        t: i64,
        layer: Option<usize>,
        size: (u32, u32),
    ) -> Option<std::sync::Arc<vidcut_render::screen::Picture>>;
}

pub fn write(
    (plan, start, layer, alpha): (&RenderPlan, i64, Option<usize>, bool),
    keys: &[Key],
    encoders: &[(ProxyEncoder, Option<CacheCodec>)],
    (decoder, kept): (
        Option<&vidcut_media::hw::GpuDecoder>,
        Option<&dyn KeptPictures>,
    ),
    dir: &Path,
    caches: &vidcut_render::Caches,
    cancel: &AtomicBool,
) -> Result<Written> {
    vidcut_media::init();
    if encoders.is_empty() {
        return Err(Error::Invalid(
            "no encoder on this computer makes the render cache".into(),
        ));
    }
    if keys.len() as i64 != plan.frames {
        return Err(Error::Invalid(format!(
            "{} names for {} frames of the render cache",
            keys.len(),
            plan.frames
        )));
    }
    let Some(store) = META_STORE.get() else {
        return Err(Error::Invalid(
            "render cache metadata store is not configured".into(),
        ));
    };
    let file_name = format!("{}.{FILE}", name_of(keys));
    let target = store
        .prepare_video(dir, &file_name)
        .map_err(Error::Invalid)?;
    let mut errors = Vec::new();
    for (enc, grade) in encoders {
        match encode_plan(
            (plan, start, layer, alpha),
            (enc, *grade),
            target.part(),
            (decoder, kept),
            caches,
            cancel,
        ) {
            Ok((frames, made)) => {
                let path = target.dest().to_path_buf();
                let record = made_record(made);
                target.commit(keys, &record).map_err(Error::Invalid)?;
                return Ok(Written {
                    path,
                    frames,
                    encoder: enc.cache_label(*grade),
                });
            }
            Err(Failed::Encoding(e)) => return Err(e),
            Err(Failed::Opening(e)) => errors.push(e),
        }
    }
    Err(errors.remove(0))
}

fn made_record(made: Vec<Origins>) -> MadeRecord {
    MadeRecord {
        written: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
        frames: made
            .into_iter()
            .map(|layers| {
                layers
                    .into_iter()
                    .map(|o| o.map(|o| (o.made, o.upscaled)))
                    .collect()
            })
            .collect(),
    }
}
