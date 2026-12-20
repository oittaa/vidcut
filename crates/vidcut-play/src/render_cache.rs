use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use vidcut_plan::render::RenderPlan;
use vidcut_plan::render_cache::{FILE, Key, name_of};
use vidcut_project::render_cache::{CacheCodec, MadeRecord};

use crate::proxy::{Failed, Origins, ProxyEncoder, encode_plan};
use vidcut_draw::screen::Cached;
use vidcut_media::decode::Input;
use vidcut_media::error::{Error, Result};
use vidcut_media::ffmpeg;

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
    fn get_made(&self, name: &str) -> Option<MadeRecord>;
}

static META_STORE: OnceLock<&'static dyn VideoMetaStore> = OnceLock::new();

pub fn set_meta_store(store: &'static dyn VideoMetaStore) {
    let _ = META_STORE.set(store);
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
    !vidcut_media::decode::gpu_takes(id, gpu, || vidcut_media::decode::h264_open_gop(&input))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub path: PathBuf,
    pub frames: u64,
    pub encoder: String,
}

pub fn write(
    (plan, start, layer, alpha): (&RenderPlan, i64, Option<usize>, bool),
    keys: &[Key],
    encoders: &[(ProxyEncoder, Option<CacheCodec>)],
    (decoder, kept): (
        Option<&vidcut_media::hw::GpuDecoder>,
        Option<&crate::player::Kept>,
    ),
    dir: &Path,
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

pub(crate) fn kept(input: &Input) -> Option<Arc<[Arc<Cached>]>> {
    let Input::File { path, .. } = input else {
        return None;
    };
    if !vidcut_plan::render_cache::is_cache_video(path) {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let MadeRecord { written, frames } = META_STORE.get()?.get_made(name)?;
    Some(
        frames
            .into_iter()
            .map(|layers| Arc::new(Cached { written, layers }))
            .collect(),
    )
}
