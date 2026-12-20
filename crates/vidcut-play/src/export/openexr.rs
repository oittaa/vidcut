use std::io::Write as _;
use std::path::Path;

use ::exr::block::chunk::{Chunk, CompressedBlock, CompressedScanLineBlock};
use ::exr::block::writer::ChunksWriter;
use ::exr::image::write::layers::{LayersWriter, WritableLayers};
use ::exr::meta::attribute::TimeCode;
use ::exr::prelude::{
    AnyChannel, AnyChannels, Blocks, Compression, Encoding, FlatSamples, Image, Layer,
    LayerAttributes, LineOrder, SmallVec, Vec2, WritableImage, f16,
};
use vidcut_project::export::{DWA_LEVEL, EXR_ZIP_LEVEL, VideoSettings, ZIP_LEVELS};
use vidcut_project::time::Rational;

use vidcut_media::decode::ffmpeg_rate;
use vidcut_media::error::{Error, Result};

pub(crate) struct Writer {
    half: bool,
    compression: Compression,
    zip_level: u32,
    size: (usize, usize),
    names: &'static [&'static str],
    fps: (i32, u32),
}

const COLORS: [&str; 3] = ["G", "B", "R"];
const COLORS_ALPHA: [&str; 4] = ["G", "B", "R", "A"];

pub(super) fn zip_level(level: Option<u32>) -> u32 {
    match level {
        None | Some(0) => EXR_ZIP_LEVEL,
        Some(n) => n.min(*ZIP_LEVELS.end()),
    }
}

pub(super) fn chosen(profile: &str, level: Option<u32>) -> (bool, Compression) {
    let (kind, compression) = profile.split_once('_').unwrap_or((profile, "none"));
    let level = level.unwrap_or(DWA_LEVEL) as f32;
    let compression = match compression {
        "rle" => Compression::RLE,
        "zip1" => Compression::ZIP1,
        "zip16" => Compression::ZIP16,
        "piz" => Compression::PIZ,
        "dwaa" => Compression::DWAA(Some(level)),
        "dwab" => Compression::DWAB(Some(level)),
        _ => Compression::Uncompressed,
    };
    (kind == "half", compression)
}

fn separate_bytes(source: &mut [u8]) {
    let mut out = vec![0u8; source.len()];
    let (first, second) = out.split_at_mut(source.len().div_ceil(2));
    let (pairs, rest) = source.as_chunks::<2>();
    for ((a, b), pair) in first.iter_mut().zip(second.iter_mut()).zip(pairs) {
        *a = pair[0];
        *b = pair[1];
    }
    if let Some(&last) = rest.first() {
        *first.last_mut().unwrap() = last;
    }
    source.copy_from_slice(&out);
}

fn samples_to_differences(buffer: &mut [u8]) {
    for i in (1..buffer.len()).rev() {
        buffer[i] = (i32::from(buffer[i]) - i32::from(buffer[i - 1]) + 128) as u8;
    }
}

fn zip_compress_block(
    uncompressed_ne: &[u8],
    half: bool,
    level: u32,
) -> std::result::Result<Vec<u8>, ::exr::error::Error> {
    let mut raw_le = uncompressed_ne.to_vec();
    if cfg!(target_endian = "big") {
        let bytes = if half { 2 } else { 4 };
        for sample in raw_le.chunks_exact_mut(bytes) {
            sample.reverse();
        }
    }
    let mut packed = raw_le.clone();
    separate_bytes(&mut packed);
    samples_to_differences(&mut packed);
    let mut encoder = flate2::write::ZlibEncoder::new(
        Vec::with_capacity(packed.len()),
        flate2::Compression::new(level),
    );
    encoder
        .write_all(&packed)
        .map_err(::exr::error::Error::Io)?;
    let compressed = encoder.finish().map_err(::exr::error::Error::Io)?;
    if compressed.len() < raw_le.len() {
        Ok(compressed)
    } else {
        Ok(raw_le)
    }
}

fn write_zip_file(
    image: &Image<Layer<AnyChannels<FlatSamples>>>,
    half: bool,
    level: u32,
    path: &Path,
) -> Result<()> {
    let headers = image.write().infer_meta_data();
    let layers = image.layer_data.create_writer(&headers);
    let file = std::fs::File::create(path)
        .map_err(|e| Error::Invalid(format!("writing {}: {e}", path.display())))?;
    let buffered = std::io::BufWriter::new(file);
    let result = ::exr::block::write(buffered, headers, true, |meta, chunk_writer| {
        let blocks = meta.collect_ordered_block_data(|block_index| {
            layers.extract_uncompressed_block(&meta.headers, block_index)
        });
        for (index, block) in blocks {
            let header = &meta.headers[block.index.layer];
            let y_coordinate = i32::try_from(block.index.pixel_position.y())
                .map_err(|_| ::exr::error::Error::Invalid("scanline y".into()))?
                + header.own_attributes.layer_position.y();
            let compressed_pixels_le = zip_compress_block(&block.data, half, level)?;
            chunk_writer.write_chunk(
                index,
                Chunk {
                    layer_index: block.index.layer,
                    compressed_block: CompressedBlock::ScanLine(CompressedScanLineBlock {
                        y_coordinate,
                        compressed_pixels_le,
                    }),
                },
            )?;
        }
        Ok(())
    });
    if let Err(e) = result {
        let _ = std::fs::remove_file(path);
        return Err(Error::Invalid(format!("writing {}: {e}", path.display())));
    }
    Ok(())
}

impl Writer {
    pub(super) fn new(v: &VideoSettings, (width, height): (u32, u32), fps: Rational) -> Self {
        let (half, compression) = chosen(v.named_profile(), v.compression_level);
        let rate = ffmpeg_rate(fps);
        Self {
            half,
            compression,
            zip_level: zip_level(v.compression_level),
            size: (width as usize, height as usize),
            names: match v.alpha {
                true => &COLORS_ALPHA,
                false => &COLORS,
            },
            fps: (rate.numerator(), rate.denominator().unsigned_abs()),
        }
    }

    pub(crate) fn still((width, height): (u32, u32), fps: Rational) -> Self {
        let rate = ffmpeg_rate(fps);
        Self {
            half: false,
            compression: Compression::PIZ,
            zip_level: EXR_ZIP_LEVEL,
            size: (width as usize, height as usize),
            names: &COLORS,
            fps: (rate.numerator(), rate.denominator().unsigned_abs()),
        }
    }

    pub(crate) fn write(&self, planes: &[u8], time: Option<u32>, path: &Path) -> Result<()> {
        let plane = self.size.0 * self.size.1 * 4;
        if planes.len() != plane * self.names.len() {
            return Err(Error::Invalid(format!(
                "an OpenEXR frame of {} bytes, not {}",
                planes.len(),
                plane * self.names.len()
            )));
        }
        let channels: SmallVec<[AnyChannel<FlatSamples>; 4]> = self
            .names
            .iter()
            .zip(planes.chunks_exact(plane))
            .map(|(&name, bytes)| {
                let values = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b));
                AnyChannel {
                    name: name.into(),
                    sample_data: match self.half {
                        true => FlatSamples::F16(values.map(f16::from_f32).collect()),
                        false => FlatSamples::F32(values.collect()),
                    },
                    quantize_linearly: false,
                    sampling: Vec2(1, 1),
                }
            })
            .collect();
        let layer = Layer::new(
            self.size,
            LayerAttributes {
                frames_per_second: Some(self.fps),
                ..LayerAttributes::default()
            },
            Encoding {
                compression: self.compression,
                blocks: Blocks::ScanLines,
                line_order: LineOrder::Increasing,
            },
            AnyChannels::sort(channels),
        );
        let mut image = Image::from_layer(layer);
        image.attributes.time_code = time.map(|t| TimeCode::from_tv60_time(t, 0));
        if matches!(self.compression, Compression::ZIP1 | Compression::ZIP16) {
            return write_zip_file(&image, self.half, self.zip_level, path);
        }
        image
            .write()
            .to_file(path)
            .map_err(|e| Error::Invalid(format!("writing {}: {e}", path.display())))
    }
}

pub(crate) fn halves(planes: &[u8], (width, height): (usize, usize)) -> Result<Vec<u8>> {
    let plane = width * height * 2;
    let names: &[&str] = match planes.len() / plane.max(1) {
        3 => &COLORS,
        _ => &COLORS_ALPHA,
    };
    if planes.len() != plane * names.len() {
        return Err(Error::Invalid(format!(
            "a frame of {} bytes, not {}",
            planes.len(),
            plane * names.len()
        )));
    }
    let channels: SmallVec<[AnyChannel<FlatSamples>; 4]> = names
        .iter()
        .zip(planes.chunks_exact(plane))
        .map(|(&name, bytes)| AnyChannel {
            name: name.into(),
            sample_data: FlatSamples::F16(
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| f16::from_bits(u16::from_le_bytes(*b)))
                    .collect(),
            ),
            quantize_linearly: false,
            sampling: Vec2(1, 1),
        })
        .collect();
    let layer = Layer::new(
        (width, height),
        LayerAttributes::default(),
        Encoding {
            compression: Compression::Uncompressed,
            blocks: Blocks::ScanLines,
            line_order: LineOrder::Increasing,
        },
        AnyChannels::sort(channels),
    );
    let mut bytes = Vec::new();
    Image::from_layer(layer)
        .write()
        .to_buffered(std::io::Cursor::new(&mut bytes))
        .map_err(|e| Error::Invalid(format!("writing an OpenEXR frame: {e}")))?;
    Ok(bytes)
}

#[cfg(feature = "dev-tools")]
pub(crate) fn round_trip_still(
    name: &str,
    size: (u32, u32),
    fps: Rational,
    planes: &[u8],
) -> Result<Vec<[f32; 4]>> {
    let temp = std::env::temp_dir().join(format!("vidcut-{name}.exr"));
    Writer::still(size, fps).write(planes, None, &temp)?;
    let readback = ::exr::prelude::read_first_rgba_layer_from_file(
        &temp,
        |s, _: &::exr::prelude::RgbaChannels| vec![[0.0_f32; 4]; s.0 * s.1],
        move |buf: &mut Vec<[f32; 4]>,
              at: ::exr::prelude::Vec2<usize>,
              (r, g, b, a): (f32, f32, f32, f32)| {
            buf[at.1 * size.0 as usize + at.0] = [r, g, b, a];
        },
    )
    .map_err(|e| Error::Invalid(format!("reading float EXR round-trip: {e}")))?;
    let _ = std::fs::remove_file(&temp);
    Ok(readback.layer_data.channel_data.pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dwab_without_a_level_takes_45() {
        assert_eq!(
            chosen("half_dwab", None),
            (true, Compression::DWAB(Some(45.0)))
        );
    }

    #[test]
    fn float_piz_is_float_with_piz() {
        assert_eq!(chosen("float_piz", None), (false, Compression::PIZ));
    }

    #[test]
    fn half_alone_has_no_compression() {
        assert_eq!(chosen("half", None), (true, Compression::Uncompressed));
    }

    #[test]
    fn the_time_code_keeps_the_second_frame_bit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frame.exr");
        let v = VideoSettings::new(
            vidcut_project::export::VideoCodec::Exr,
            vidcut_project::export::EncoderChoice::Cpu,
        );
        let writer = Writer::new(&v, (1, 1), Rational::new(60, 1).unwrap());
        writer.write(&[0; 12], Some(0x0100_8001), &path).unwrap();
        let meta = ::exr::meta::MetaData::read_from_file(&path, false).unwrap();
        let time = meta.headers[0].shared_attributes.time_code.unwrap();
        assert_eq!(time.pack_time_as_tv60_u32().unwrap(), 0x0100_8001);
    }

    fn pattern_planes(w: usize, h: usize, channels: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * channels * 4);
        for c in 0..channels {
            for y in 0..h {
                for x in 0..w {
                    let hash = ((x * 73 + y * 151 + c * 37) ^ ((x + y) * 19)) % 64;
                    let base = (x as f32 / w as f32) * 0.7 + (y as f32 / h as f32) * 0.25;
                    let val = if c == 3 {
                        0.75
                    } else {
                        base + hash as f32 * 0.002 + c as f32 * 0.03
                    };
                    out.extend_from_slice(&val.to_le_bytes());
                }
            }
        }
        out
    }

    fn first_chunk_zlib_header(path: &Path) -> [u8; 2] {
        let file = std::fs::File::open(path).unwrap();
        let reader = ::exr::block::read(std::io::BufReader::new(file), false).unwrap();
        let chunk = reader.all_chunks(false).unwrap().next().unwrap().unwrap();
        let CompressedBlock::ScanLine(block) = chunk.compressed_block else {
            panic!("expected scanline block");
        };
        [block.compressed_pixels_le[0], block.compressed_pixels_le[1]]
    }

    #[test]
    fn zip16_levels_match_zlib_headers_and_roundtrip_bit_exact() {
        let dir = tempfile::tempdir().unwrap();
        let (w, h) = (64usize, 32usize);
        let planes = pattern_planes(w, h, 3);
        let write = |name: &str, level: Option<u32>| {
            let path = dir.path().join(name);
            let mut v = VideoSettings::new(
                vidcut_project::export::VideoCodec::Exr,
                vidcut_project::export::EncoderChoice::Cpu,
            );
            v.profile = Some("half_zip16".into());
            v.compression_level = level;
            let writer = Writer::new(&v, (w as u32, h as u32), Rational::new(24, 1).unwrap());
            writer.write(&planes, Some(0x0100_0005), &path).unwrap();
            path
        };
        let p_default = write("default.exr", None);
        let p0 = write("l0.exr", Some(0));
        let p1 = write("l1.exr", Some(1));
        let p4 = write("l4.exr", Some(4));
        let p6 = write("l6.exr", Some(6));
        let p9 = write("l9.exr", Some(9));
        let b_default = std::fs::read(&p_default).unwrap();
        let b0 = std::fs::read(&p0).unwrap();
        let b1 = std::fs::read(&p1).unwrap();
        let b4 = std::fs::read(&p4).unwrap();
        let b9 = std::fs::read(&p9).unwrap();
        assert_eq!(b0, b4);
        assert_eq!(b_default, b4);
        assert_eq!(first_chunk_zlib_header(&p1), [0x78, 0x01]);
        assert_eq!(first_chunk_zlib_header(&p0), [0x78, 0x5e]);
        assert_eq!(first_chunk_zlib_header(&p4), [0x78, 0x5e]);
        assert_eq!(first_chunk_zlib_header(&p6), [0x78, 0x9c]);
        assert_eq!(first_chunk_zlib_header(&p9), [0x78, 0xda]);
        assert!(b9.len() < b1.len());
        let meta = ::exr::meta::MetaData::read_from_file(&p9, false).unwrap();
        assert_eq!(meta.headers[0].compression, Compression::ZIP16);
        assert!(!meta.headers[0].own_attributes.other.contains_key(
            &::exr::meta::attribute::Text::new_or_panic("zipCompressionLevel")
        ));
        let decoded = ::exr::prelude::read_first_rgba_layer_from_file(
            &p9,
            |size, _| vec![[0f32; 4]; size.0 * size.1],
            move |buf, pos, (r, g, b, a): (f32, f32, f32, f32)| {
                buf[pos.1 * w + pos.0] = [r, g, b, a];
            },
        )
        .unwrap();
        let plane = w * h * 4;
        for i in 0..(w * h) {
            let at = |c: usize| {
                let raw = f32::from_le_bytes(
                    planes[c * plane + i * 4..c * plane + i * 4 + 4]
                        .try_into()
                        .unwrap(),
                );
                f16::from_f32(raw).to_f32()
            };
            assert_eq!(
                decoded.layer_data.channel_data.pixels[i],
                [at(2), at(0), at(1), 1.0]
            );
        }
    }

    #[test]
    fn zip1_float_alpha_roundtrips_bit_exact_with_level_9() {
        let dir = tempfile::tempdir().unwrap();
        let (w, h) = (32usize, 16usize);
        let planes = pattern_planes(w, h, 4);
        let path = dir.path().join("float_zip1.exr");
        let mut v = VideoSettings::new(
            vidcut_project::export::VideoCodec::Exr,
            vidcut_project::export::EncoderChoice::Cpu,
        );
        v.profile = Some("float_zip1".into());
        v.alpha = true;
        v.compression_level = Some(9);
        let writer = Writer::new(&v, (w as u32, h as u32), Rational::new(24, 1).unwrap());
        writer.write(&planes, None, &path).unwrap();
        let meta = ::exr::meta::MetaData::read_from_file(&path, false).unwrap();
        assert_eq!(meta.headers[0].compression, Compression::ZIP1);
        assert_eq!(first_chunk_zlib_header(&path), [0x78, 0xda]);
        let decoded = ::exr::prelude::read_first_rgba_layer_from_file(
            &path,
            |size, _| vec![[0f32; 4]; size.0 * size.1],
            move |buf, pos, (r, g, b, a): (f32, f32, f32, f32)| {
                buf[pos.1 * w + pos.0] = [r, g, b, a];
            },
        )
        .unwrap();
        let plane = w * h * 4;
        for i in 0..(w * h) {
            let at = |c: usize| {
                f32::from_le_bytes(
                    planes[c * plane + i * 4..c * plane + i * 4 + 4]
                        .try_into()
                        .unwrap(),
                )
            };
            assert_eq!(
                decoded.layer_data.channel_data.pixels[i],
                [at(2), at(0), at(1), at(3)]
            );
        }
    }

    #[test]
    fn dwaa_higher_level_produces_smaller_file() {
        let dir = tempfile::tempdir().unwrap();
        let (w, h) = (64usize, 64usize);
        let planes = pattern_planes(w, h, 3);
        let write = |name: &str, level: u32| {
            let path = dir.path().join(name);
            let mut v = VideoSettings::new(
                vidcut_project::export::VideoCodec::Exr,
                vidcut_project::export::EncoderChoice::Cpu,
            );
            v.profile = Some("half_dwaa".into());
            v.compression_level = Some(level);
            let writer = Writer::new(&v, (w as u32, h as u32), Rational::new(24, 1).unwrap());
            writer.write(&planes, None, &path).unwrap();
            std::fs::metadata(&path).unwrap().len()
        };
        assert!(write("dwaa200.exr", 200) < write("dwaa10.exr", 10));
    }
}
