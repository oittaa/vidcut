use std::io::Write as _;
use std::path::Path;

use vidcut_project::export::{AlphaOut, TIFF_ZIP_LEVEL, VideoSettings, ZIP_LEVELS};

use vidcut_media::error::{Error, Result};

const TAG_NEW_SUBFILE_TYPE: u16 = 254;
const TAG_IMAGE_WIDTH: u16 = 256;
const TAG_IMAGE_LENGTH: u16 = 257;
const TAG_BITS_PER_SAMPLE: u16 = 258;
const TAG_COMPRESSION: u16 = 259;
const TAG_PHOTOMETRIC: u16 = 262;
const TAG_STRIP_OFFSETS: u16 = 273;
const TAG_SAMPLES_PER_PIXEL: u16 = 277;
const TAG_ROWS_PER_STRIP: u16 = 278;
const TAG_STRIP_BYTE_COUNTS: u16 = 279;
const TAG_X_RESOLUTION: u16 = 282;
const TAG_Y_RESOLUTION: u16 = 283;
const TAG_PLANAR_CONFIG: u16 = 284;
const TAG_RESOLUTION_UNIT: u16 = 296;
const TAG_EXTRA_SAMPLES: u16 = 338;

const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_RATIONAL: u16 = 5;

const COMP_NONE: u16 = 1;
const COMP_ADOBE_DEFLATE: u16 = 8;
const PHOTO_RGB: u16 = 2;
const PLANAR_CHUNKY: u16 = 1;
const UNIT_INCH: u16 = 2;
const ALPHA_ASSOCIATED: u16 = 1;
const ALPHA_UNASSOCIATED: u16 = 2;

pub(crate) struct Writer {
    width: u32,
    height: u32,
    bits: u16,
    alpha: bool,
    associated: bool,
    level: u32,
}

impl Writer {
    pub(super) fn new(v: &VideoSettings, (width, height): (u32, u32)) -> Self {
        let bits = match v.named_profile().starts_with("rgb8") {
            true => 8,
            false => 16,
        };
        let level = v
            .compression_level
            .unwrap_or(TIFF_ZIP_LEVEL)
            .min(*ZIP_LEVELS.end());
        Self {
            width,
            height,
            bits,
            alpha: v.alpha,
            associated: v.alpha_mode == AlphaOut::Premultiplied,
            level,
        }
    }

    pub(super) fn write(&self, raw_tiff: &[u8], path: &Path) -> Result<()> {
        let bytes = self.encode_from_raw_tiff(raw_tiff)?;
        std::fs::write(path, bytes)
            .map_err(|e| Error::Invalid(format!("writing {}: {e}", path.display())))
    }

    fn encode_from_raw_tiff(&self, raw_tiff: &[u8]) -> Result<Vec<u8>> {
        let strips = raw_strips(raw_tiff)?;
        let samples = if self.alpha { 4usize } else { 3usize };
        let expected = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|px| px.checked_mul(samples))
            .and_then(|s| s.checked_mul(usize::from(self.bits / 8)))
            .ok_or_else(|| Error::Invalid("TIFF frame size overflow".into()))?;
        let mut total = 0usize;
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(self.level));
        for strip in strips {
            total += strip.len();
            encoder
                .write_all(strip)
                .map_err(|e| Error::Invalid(format!("compressing a TIFF frame: {e}")))?;
        }
        if total != expected {
            return Err(Error::Invalid(format!(
                "a TIFF frame of {total} bytes, not {expected}"
            )));
        }
        let compressed = encoder
            .finish()
            .map_err(|e| Error::Invalid(format!("compressing a TIFF frame: {e}")))?;
        self.pack_deflate(&compressed)
    }

    fn pack_deflate(&self, compressed: &[u8]) -> Result<Vec<u8>> {
        let strip_len = u32::try_from(compressed.len())
            .map_err(|_| Error::Invalid("compressed TIFF frame exceeds 4 GiB".into()))?;
        let samples: u16 = if self.alpha { 4 } else { 3 };
        let mut out = Vec::with_capacity(8 + compressed.len() + 256);
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        let strip_offset = out.len() as u32;
        out.extend_from_slice(compressed);
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let bits_offset = u32::try_from(out.len())
            .map_err(|_| Error::Invalid("TIFF frame exceeds 4 GiB".into()))?;
        for _ in 0..samples {
            out.extend_from_slice(&self.bits.to_le_bytes());
        }
        let xres_offset = u32::try_from(out.len())
            .map_err(|_| Error::Invalid("TIFF frame exceeds 4 GiB".into()))?;
        out.extend_from_slice(&72u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        let yres_offset = u32::try_from(out.len())
            .map_err(|_| Error::Invalid("TIFF frame exceeds 4 GiB".into()))?;
        out.extend_from_slice(&72u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        let ifd_offset = u32::try_from(out.len())
            .map_err(|_| Error::Invalid("TIFF frame exceeds 4 GiB".into()))?;
        out[4..8].copy_from_slice(&ifd_offset.to_le_bytes());
        let mut entries: Vec<(u16, u16, u32, u32)> = vec![
            (TAG_NEW_SUBFILE_TYPE, TYPE_LONG, 1, 0),
            (TAG_IMAGE_WIDTH, TYPE_LONG, 1, self.width),
            (TAG_IMAGE_LENGTH, TYPE_LONG, 1, self.height),
            (
                TAG_BITS_PER_SAMPLE,
                TYPE_SHORT,
                u32::from(samples),
                bits_offset,
            ),
            (
                TAG_COMPRESSION,
                TYPE_SHORT,
                1,
                u32::from(COMP_ADOBE_DEFLATE),
            ),
            (TAG_PHOTOMETRIC, TYPE_SHORT, 1, u32::from(PHOTO_RGB)),
            (TAG_STRIP_OFFSETS, TYPE_LONG, 1, strip_offset),
            (TAG_SAMPLES_PER_PIXEL, TYPE_SHORT, 1, u32::from(samples)),
            (TAG_ROWS_PER_STRIP, TYPE_LONG, 1, self.height),
            (TAG_STRIP_BYTE_COUNTS, TYPE_LONG, 1, strip_len),
            (TAG_X_RESOLUTION, TYPE_RATIONAL, 1, xres_offset),
            (TAG_Y_RESOLUTION, TYPE_RATIONAL, 1, yres_offset),
            (TAG_PLANAR_CONFIG, TYPE_SHORT, 1, u32::from(PLANAR_CHUNKY)),
            (TAG_RESOLUTION_UNIT, TYPE_SHORT, 1, u32::from(UNIT_INCH)),
        ];
        if self.alpha {
            let alpha_tag = match self.associated {
                true => ALPHA_ASSOCIATED,
                false => ALPHA_UNASSOCIATED,
            };
            entries.push((TAG_EXTRA_SAMPLES, TYPE_SHORT, 1, u32::from(alpha_tag)));
        }
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in entries {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        Ok(out)
    }
}

fn u16_le(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_le(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn read_u32_array(data: &[u8], kind: u16, count: u32, field_at: usize) -> Option<Vec<usize>> {
    let n = usize::try_from(count).ok()?;
    if n == 0 {
        return None;
    }
    match kind {
        TYPE_SHORT => {
            if n <= 2 {
                (0..n)
                    .map(|i| u16_le(data, field_at + i * 2).map(usize::from))
                    .collect()
            } else {
                let base = usize::try_from(u32_le(data, field_at)?).ok()?;
                (0..n)
                    .map(|i| u16_le(data, base + i * 2).map(usize::from))
                    .collect()
            }
        }
        TYPE_LONG => {
            if n == 1 {
                Some(vec![usize::try_from(u32_le(data, field_at)?).ok()?])
            } else {
                let base = usize::try_from(u32_le(data, field_at)?).ok()?;
                (0..n)
                    .map(|i| u32_le(data, base + i * 4).and_then(|v| usize::try_from(v).ok()))
                    .collect()
            }
        }
        _ => None,
    }
}

fn raw_strips(data: &[u8]) -> Result<Vec<&[u8]>> {
    if !data.starts_with(b"II*\0") {
        return Err(Error::Invalid(
            "TIFF packet is not little-endian TIFF".into(),
        ));
    }
    let ifd = u32_le(data, 4)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| Error::Invalid("TIFF packet has no IFD".into()))?;
    let count = usize::from(
        u16_le(data, ifd).ok_or_else(|| Error::Invalid("TIFF IFD is truncated".into()))?,
    );
    let mut compression = None;
    let mut offsets = None;
    let mut counts = None;
    for i in 0..count {
        let entry = ifd + 2 + i * 12;
        let tag = u16_le(data, entry).ok_or_else(|| Error::Invalid("TIFF IFD truncated".into()))?;
        let kind =
            u16_le(data, entry + 2).ok_or_else(|| Error::Invalid("TIFF IFD truncated".into()))?;
        let n =
            u32_le(data, entry + 4).ok_or_else(|| Error::Invalid("TIFF IFD truncated".into()))?;
        match tag {
            TAG_COMPRESSION if kind == TYPE_SHORT && n == 1 => {
                compression = u16_le(data, entry + 8);
            }
            TAG_STRIP_OFFSETS => offsets = read_u32_array(data, kind, n, entry + 8),
            TAG_STRIP_BYTE_COUNTS => counts = read_u32_array(data, kind, n, entry + 8),
            _ => {}
        }
    }
    if compression != Some(COMP_NONE) {
        return Err(Error::Invalid(
            "TIFF source packet is not uncompressed".into(),
        ));
    }
    let (Some(offsets), Some(counts)) = (offsets, counts) else {
        return Err(Error::Invalid("TIFF source packet has no strips".into()));
    };
    if offsets.len() != counts.len() {
        return Err(Error::Invalid(
            "TIFF strip offsets and counts differ".into(),
        ));
    }
    offsets
        .into_iter()
        .zip(counts)
        .map(|(off, len)| {
            let end = off
                .checked_add(len)
                .ok_or_else(|| Error::Invalid("TIFF strip range overflow".into()))?;
            data.get(off..end)
                .ok_or_else(|| Error::Invalid("TIFF strip out of bounds".into()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::export::{EncoderChoice, VideoCodec};

    fn synthetic_raw_tiff(pixels: &[u8], strip_bytes: usize) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        let mut offsets = Vec::new();
        let mut counts = Vec::new();
        for chunk in pixels.chunks(strip_bytes) {
            offsets.push(out.len() as u32);
            counts.push(chunk.len() as u32);
            out.extend_from_slice(chunk);
        }
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let off_pos = out.len() as u32;
        for o in &offsets {
            out.extend_from_slice(&o.to_le_bytes());
        }
        let cnt_pos = out.len() as u32;
        for c in &counts {
            out.extend_from_slice(&c.to_le_bytes());
        }
        let ifd = out.len() as u32;
        out[4..8].copy_from_slice(&ifd.to_le_bytes());
        let entries: [(u16, u16, u32, u32); 3] = [
            (TAG_COMPRESSION, TYPE_SHORT, 1, u32::from(COMP_NONE)),
            (
                TAG_STRIP_OFFSETS,
                TYPE_LONG,
                offsets.len() as u32,
                if offsets.len() == 1 {
                    offsets[0]
                } else {
                    off_pos
                },
            ),
            (
                TAG_STRIP_BYTE_COUNTS,
                TYPE_LONG,
                counts.len() as u32,
                if counts.len() == 1 {
                    counts[0]
                } else {
                    cnt_pos
                },
            ),
        ];
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in entries {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn tag_short(data: &[u8], want: u16) -> Option<u16> {
        let ifd = usize::try_from(u32_le(data, 4)?).ok()?;
        let n = usize::from(u16_le(data, ifd)?);
        (0..n).find_map(|i| {
            let entry = ifd + 2 + i * 12;
            (u16_le(data, entry)? == want).then(|| u16_le(data, entry + 8))?
        })
    }

    fn pattern_rgb16(w: usize, h: usize) -> Vec<u8> {
        let mut pixels = Vec::with_capacity(w * h * 6);
        for y in 0..h {
            for x in 0..w {
                for c in 0..3usize {
                    let tile = ((x / 4) * 19 + (y / 4) * 37 + c * 11) % 64;
                    let fine = ((x * 7 + y * 13 + c * 5) ^ (x + y)) % 16;
                    let v = ((tile * 900 + fine * 120) & 0xffff) as u16;
                    pixels.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        pixels
    }

    #[test]
    fn deflate_levels_match_zlib_headers_and_size_order() {
        let (w, h) = (64u32, 32u32);
        let pixels = pattern_rgb16(w as usize, h as usize);
        let raw = synthetic_raw_tiff(&pixels, 1024);
        let encode = |level: Option<u32>| {
            let mut v = VideoSettings::new(VideoCodec::Tiff, EncoderChoice::Cpu);
            v.profile = Some("rgb16_deflate".into());
            v.compression_level = level;
            Writer::new(&v, (w, h)).encode_from_raw_tiff(&raw).unwrap()
        };
        let b_default = encode(None);
        let b0 = encode(Some(0));
        let b1 = encode(Some(1));
        let b5 = encode(Some(5));
        let b6 = encode(Some(6));
        let b9 = encode(Some(9));
        assert_eq!(b_default, b5);
        assert_eq!(tag_short(&b5, TAG_COMPRESSION), Some(COMP_ADOBE_DEFLATE));
        assert_eq!([b0[8], b0[9]], [0x78, 0x01]);
        assert_eq!([b1[8], b1[9]], [0x78, 0x01]);
        assert_eq!([b5[8], b5[9]], [0x78, 0x5e]);
        assert_eq!([b6[8], b6[9]], [0x78, 0x9c]);
        assert_eq!([b9[8], b9[9]], [0x78, 0xda]);
        assert!(b9.len() < b1.len());
        assert!(b1.len() < b0.len());
    }

    #[test]
    fn deflate_tiff_decodes_pixel_exact_through_ffmpeg_and_sets_alpha_tag() {
        let (w, h) = (32u32, 16u32);
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                pixels.push(((x * 7 + y * 3) & 0xff) as u8);
                pixels.push(((x * 5 + y * 11) & 0xff) as u8);
                pixels.push(((x * 13 + y * 2) & 0xff) as u8);
                pixels.push(192);
            }
        }
        let raw = synthetic_raw_tiff(&pixels, 512);
        let mut v = VideoSettings::new(VideoCodec::Tiff, EncoderChoice::Cpu);
        v.profile = Some("rgb8_deflate".into());
        v.alpha = true;
        v.alpha_mode = AlphaOut::Premultiplied;
        v.compression_level = Some(9);
        let premul = Writer::new(&v, (w, h)).encode_from_raw_tiff(&raw).unwrap();
        assert_eq!(
            tag_short(&premul, TAG_EXTRA_SAMPLES),
            Some(ALPHA_ASSOCIATED)
        );
        v.alpha_mode = AlphaOut::Straight;
        let straight = Writer::new(&v, (w, h)).encode_from_raw_tiff(&raw).unwrap();
        assert_eq!(
            tag_short(&straight, TAG_EXTRA_SAMPLES),
            Some(ALPHA_UNASSOCIATED)
        );
        vidcut_media::init();
        let codec = vidcut_media::ffmpeg::codec::decoder::find_by_name("tiff").unwrap();
        let mut dec = vidcut_media::ffmpeg::codec::context::Context::new_with_codec(codec)
            .decoder()
            .video()
            .unwrap();
        let packet = vidcut_media::ffmpeg::Packet::copy(&premul);
        dec.send_packet(&packet).unwrap();
        dec.send_eof().unwrap();
        let mut frame = vidcut_media::ffmpeg::frame::Video::empty();
        dec.receive_frame(&mut frame).unwrap();
        assert_eq!(frame.width(), w);
        assert_eq!(frame.height(), h);
        let stride = frame.stride(0);
        let data = frame.data(0);
        for y in 0..h as usize {
            let row = &data[y * stride..y * stride + w as usize * 4];
            let expected = &pixels[y * w as usize * 4..(y + 1) * w as usize * 4];
            assert_eq!(row, expected);
        }
    }
}
