use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::ffmpeg::ffi;
use vidcut_project::model::StreamTracks;

const EXTENSIBLE: u16 = 0xFFFE;
const USE_DESCRIPTIONS: u32 = 0;
const USE_BITMAP: u32 = 1 << 16;
const MOOV_MOST: u64 = 1 << 28;

enum Named {
    None,
    All,
    Tracks(Vec<i32>),
}

pub(crate) struct Header {
    named: Named,
    iso: bool,
}

impl Header {
    pub(crate) fn of(path: Option<&Path>, format: &str, brand: Option<&str>) -> Self {
        let mov = format.starts_with("mov,");
        let quicktime = mov && brand.is_none_or(|b| b.trim_end() == "qt");
        let named = path
            .and_then(|p| File::open(p).ok())
            .and_then(|mut file| match format {
                "wav" => wav_extensible(&mut file).map(|e| match e {
                    true => Named::All,
                    false => Named::None,
                }),
                _ if quicktime => moov(&mut file).map(|m| Named::Tracks(named_traks(&m))),
                _ => None,
            })
            .unwrap_or(Named::None);
        Self {
            named,
            iso: mov && !quicktime,
        }
    }

    pub(crate) fn tracks(
        &self,
        track: i32,
        codec: &str,
        layout: &ffi::AVChannelLayout,
    ) -> StreamTracks {
        let named = match &self.named {
            Named::None => false,
            Named::All => true,
            Named::Tracks(t) => t.contains(&track),
        };
        let native = layout.order == ffi::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE;
        // SAFETY: `mask` is an integer, so each value of the union reads as one.
        let mask = native.then_some(unsafe { layout.u.mask });
        let five_one = mask
            .is_some_and(|m| m == ffi::AV_CH_LAYOUT_5POINT1 || m == ffi::AV_CH_LAYOUT_5POINT1_BACK);
        match layout.nb_channels {
            ..=2 => StreamTracks::One,
            3 | 4 if named => StreamTracks::One,
            _ if five_one && codec == "aac" => StreamTracks::FiveOne,
            _ if five_one && self.iso && matches!(codec, "ac3" | "eac3") => {
                StreamTracks::FiveOneFilm
            }
            _ => StreamTracks::Each,
        }
    }
}

fn wav_extensible(file: &mut File) -> Option<bool> {
    let mut head = [0u8; 12];
    file.read_exact(&mut head).ok()?;
    let riff = matches!(&head[..4], b"RIFF" | b"RF64" | b"BW64");
    if !riff || &head[8..] != b"WAVE" {
        return None;
    }
    loop {
        let mut chunk = [0u8; 8];
        file.read_exact(&mut chunk).ok()?;
        let size = u32::from_le_bytes(chunk[4..].try_into().ok()?);
        if &chunk[..4] == b"fmt " {
            let mut tag = [0u8; 2];
            file.read_exact(&mut tag).ok()?;
            return Some(u16::from_le_bytes(tag) == EXTENSIBLE);
        }
        file.seek(SeekFrom::Current(i64::from(size) + i64::from(size & 1)))
            .ok()?;
    }
}

pub(crate) fn moov(file: &mut File) -> Option<Vec<u8>> {
    loop {
        let mut head = [0u8; 8];
        file.read_exact(&mut head).ok()?;
        let (size, header) = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            1 => {
                let mut large = [0u8; 8];
                file.read_exact(&mut large).ok()?;
                (u64::from_be_bytes(large), 16)
            }
            0 => {
                if &head[4..] != b"moov" {
                    return None;
                }
                let pos = file.stream_position().ok()?;
                let end = file.seek(SeekFrom::End(0)).ok()?;
                file.seek(SeekFrom::Start(pos)).ok()?;
                (end.checked_sub(pos)? + 8, 8)
            }
            n => (u64::from(n), 8),
        };
        let left = size.checked_sub(header)?;
        if &head[4..] == b"moov" {
            if left > MOOV_MOST {
                return None;
            }
            let mut moov = vec![0u8; usize::try_from(left).ok()?];
            file.read_exact(&mut moov).ok()?;
            return Some(moov);
        }
        file.seek(SeekFrom::Current(i64::try_from(left).ok()?))
            .ok()?;
    }
}

pub(crate) fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = u32::from_be_bytes(data.get(..4)?.try_into().ok()?);
        let kind = data.get(4..8)?;
        let (size, header) = match size {
            1 => (
                usize::try_from(u64::from_be_bytes(data.get(8..16)?.try_into().ok()?)).ok()?,
                16,
            ),
            0 => (data.len(), 8),
            n => (usize::try_from(n).ok()?, 8),
        };
        let body = data.get(header..size)?;
        data = &data[size..];
        Some((kind, body))
    })
}

pub(crate) fn child<'a>(data: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    boxes(data).find_map(|(kind, body)| (kind == name).then_some(body))
}

pub(crate) fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn named_traks(moov: &[u8]) -> Vec<i32> {
    boxes(moov)
        .filter(|(kind, _)| *kind == b"trak")
        .filter_map(|(_, trak)| {
            let tkhd = child(trak, b"tkhd")?;
            let id = be32(tkhd, if tkhd.first()? == &1 { 20 } else { 12 })?;
            let mdia = child(trak, b"mdia")?;
            if child(mdia, b"hdlr")?.get(8..12)? != b"soun" {
                return None;
            }
            let stsd = child(child(child(mdia, b"minf")?, b"stbl")?, b"stsd")?;
            let (_, entry) = boxes(stsd.get(8..)?).next()?;
            entry_named(entry)?.then_some(i32::try_from(id).ok()?)
        })
        .collect()
}

fn entry_named(entry: &[u8]) -> Option<bool> {
    let version = u16::from_be_bytes(entry.get(8..10)?.try_into().ok()?);
    let children = match version {
        0 => 28,
        1 => 44,
        2 => 64,
        _ => return None,
    };
    Some(match chan(entry.get(children..)?) {
        Some(chan) => !matches!(be32(chan, 4)?, USE_DESCRIPTIONS | USE_BITMAP),
        None => false,
    })
}

fn chan(children: &[u8]) -> Option<&[u8]> {
    boxes(children).find_map(|(kind, body)| match kind {
        b"chan" => Some(body),
        b"wave" => chan(body),
        _ => None,
    })
}
