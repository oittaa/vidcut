use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render_cache::{FILE, Key, name_of, write_keys};
use vidcut_project::disk_cache::{KEYS, MADE};
use vidcut_project::preferences::CacheCodec;

use crate::proxy::{Failed, Origins, ProxyEncoder, encode_plan};
use vidcut_draw::screen::{Cached, Making};
use vidcut_media::decode::Input;
use vidcut_media::error::{Error, Result};
use vidcut_media::ffmpeg;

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
    std::fs::create_dir_all(dir)
        .map_err(|e| Error::Invalid(format!("creating {}: {e}", dir.display())))?;
    let dest = dir.join(format!("{}.{FILE}", name_of(keys)));
    let (part, file) = vidcut_project::temp::file(&dest)
        .map_err(|e| Error::Invalid(format!("creating {}: {e}", dest.display())))?;
    drop(file);
    let mut errors = Vec::new();
    for (enc, grade) in encoders {
        match encode_plan(
            (plan, start, layer, alpha),
            (enc, *grade),
            part.path(),
            (decoder, kept),
            cancel,
        ) {
            Ok((frames, made)) => {
                part.keep(&dest)
                    .map_err(|e| Error::Invalid(format!("replacing {}: {e}", dest.display())))?;
                write_keys(&dest, keys)
                    .and_then(|()| write_made(&dest, made))
                    .map_err(|e| {
                        let _ = std::fs::remove_file(&dest);
                        let _ = std::fs::remove_file(dest.with_extension(KEYS));
                        Error::Invalid(format!("writing the names of {}: {e}", dest.display()))
                    })?;
                if !vidcut_project::disk_cache::added(&dest) {
                    let _ = std::fs::remove_file(dest.with_extension(KEYS));
                    let _ = std::fs::remove_file(dest.with_extension(MADE));
                    return Err(Error::Invalid(
                        "the disk cache has no room for the render cache".into(),
                    ));
                }
                return Ok(Written {
                    path: dest,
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

#[derive(Serialize, Deserialize)]
struct Record {
    written: u64,
    frames: Vec<Vec<Option<Making>>>,
}

fn write_made(file: &Path, made: Vec<Origins>) -> std::io::Result<()> {
    let record = Record {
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
    };
    let bytes = serde_json::to_vec(&record).map_err(std::io::Error::other)?;
    vidcut_project::temp::write(&file.with_extension(MADE), &bytes)
}

pub(crate) fn kept(input: &Input) -> Option<Arc<[Arc<Cached>]>> {
    let Input::File { path, .. } = input else {
        return None;
    };
    if path.extension().is_none_or(|e| e != FILE) {
        return None;
    }
    let bytes = std::fs::read(path.with_extension(MADE)).ok()?;
    let Record { written, frames } = serde_json::from_slice(&bytes).ok()?;
    Some(
        frames
            .into_iter()
            .map(|layers| Arc::new(Cached { written, layers }))
            .collect(),
    )
}
